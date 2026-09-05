"""Immutable per-symbol signal issuance and exact-session outcome settlement.

Honesty contract
----------------
* A signal belongs to **one symbol**.  ``symbol``/``market`` are part of the immutable
  payload and settlement reads that symbol's own closes only, so another symbol's close
  can never decide this signal's outcome.
* The outcome session comes from the caller supplied trading-day calendar
  (``expected_sessions``), never from "whichever closes happen to be in the map".  Without
  a calendar the store cannot tell a real h-th trading day from a shifted one, so the
  calendar is a required argument rather than an optional refinement.
* ``signed_return_gross`` is a gross price return.  Fees, tax, slippage, gaps and partial
  fills are **not** applied - it measures signal direction quality, not realised P&L.
* Unusable inputs stay unusable: a corrupt close is skipped and counted, a missing session
  keeps the signal ``PENDING`` with the missing sessions named, and an unreadable schema
  raises instead of being reinterpreted.
* A hit rate alone is not a measurement.  ``hit_rate`` is compared against a **baseline arm**
  (:meth:`SignalScorecardStore.record_session_baseline`): the up-rate of the whole price
  ledger over the *same* issued -> outcome session pair.  Without it "41.3% hit" is the
  market's own up-rate wearing the signal's name, and the independent-observation count is
  the number of session pairs (3), not the number of signals (590).
"""

from __future__ import annotations

import json
import math
import sqlite3
import statistics
from collections.abc import Iterator, Mapping, Sequence
from contextlib import closing, contextmanager
from datetime import datetime
from itertools import pairwise
from pathlib import Path
from typing import Any

SCHEMA_VERSION = 2

# ── 기준선 팔(W6-a) ────────────────────────────────────────────────────────────────────
# 기준선 계약의 revision. 정의(모집단·기준·판독 원장)가 바뀌면 이 값을 올린다 — 옛 정의로 계산된
# 코호트와 새 정의가 한 평균에 섞이면 "무엇과 비교한 스킬인지"를 사후에 복원할 수 없다.
BASELINE_REVISION = "signal_baseline.v1"
# 기준선 모집단 라벨. 발행 모집단(관심종목·후보·보유 심볼 풀)은 이 유니버스의 **부분집합**이라
# 선택 효과가 skill 에 포함된다 — 그 사실은 ``universe``/``note`` 로 항상 함께 나간다.
BASELINE_UNIVERSE_LEDGER = "LEDGER_ALL_SYMBOLS_BOTH_CLOSES"
# 독립 관측 = 세션쌍(코호트) 수. 같은 세션의 신호 수백 건은 같은 시장 하루를 공유하므로 독립이
# 아니다(부호가 코호트마다 뒤집힌 2026-08 실측이 그 증거). 12 = 기존 등급 forward 측정 계약
# (``GradeMeasurementContract.min_observations``)과 같은 하한을 쓴다 — 관측 단위만 월→세션쌍이다.
BASELINE_MIN_INDEPENDENT_SESSIONS = 12
# summarize 가 싣는 코호트 상세 상한(최신부터). 전량 수치는 ``cohort_count`` 가 말한다.
_BASELINE_MAX_COHORTS = 20

_SESSION_HINT = "session keys are compact trading days like '20260821'"

_REQUIRED_COLUMNS = frozenset(
    {
        "signal_id",
        "symbol",
        "market",
        "issued_session",
        "direction",
        "reference_price",
        "horizon_sessions",
        "policy_version",
        "payload_json",
        "outcome_session",
        "outcome_price",
        "signed_return_gross",
        "outcome_status",
    }
)


class SignalScorecardSchemaError(RuntimeError):
    """Existing database file does not match the current scorecard schema.

    Raised instead of reinterpreting old rows under new column meanings: a v1 database has
    no symbol axis, so its rows cannot be re-read as per-symbol signals without inventing
    the symbol.
    """


def wilson95(wins: int, n: int) -> tuple[float | None, float | None]:
    """Wilson 95% interval for ``wins`` out of ``n`` **decided** trials.

    ``n`` must be the same denominator as the reported hit rate (wins + losses); passing a
    denominator that includes undecided/FLAT outcomes understates the interval centre.
    """
    if n <= 0:
        return None, None
    z = 1.959963984540054
    p = wins / n
    denominator = 1 + z * z / n
    center = (p + z * z / (2 * n)) / denominator
    half = z * ((p * (1 - p) / n + z * z / (4 * n * n)) ** 0.5) / denominator
    return center - half, center + half


def _normalize_session(value: Any, *, field: str) -> str:
    text = str(value).strip()
    if len(text) != 8 or not text.isdigit():
        raise ValueError(f"{field}={value!r} is not a valid session key; {_SESSION_HINT}")
    try:
        datetime.strptime(text, "%Y%m%d")
    except ValueError as exc:
        raise ValueError(f"{field}={value!r} is not a real calendar date; {_SESSION_HINT}") from exc
    return text


def _normalize_code(value: Any, *, field: str) -> str:
    text = str(value).strip().upper()
    if not text:
        raise ValueError(f"{field} is required")
    return text


def _coerce_close(value: Any) -> float | None:
    """Return a usable close price, or ``None`` when the entry is unusable.

    A corrupt entry is isolated rather than raised: one broken quote in a close map must not
    stop every other symbol of the same settlement pass from settling.  The caller still
    learns about it through the returned ``corrupt_closes`` count.
    """
    if value is None or isinstance(value, bool):
        return None
    try:
        price = float(value)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(price) or price <= 0:
        return None
    return price


def _payload_probability(raw: Any) -> float | None:
    """발행 payload 의 ``calibrated_probability`` — 없거나 [0,1] 밖이면 None.

    Brier 를 낼 수 있는지의 **판정 근거**다: 이 값이 하나도 없으면 이 원장에는 확률이 없다는
    뜻이고(현행 정책의 calibration 은 비어 있다), aggregate_score 를 100 으로 나눠 확률인 척
    쓰지 않는다.
    """
    if not isinstance(raw, str):
        return None
    try:
        payload = json.loads(raw)
    except (TypeError, ValueError):
        return None
    if not isinstance(payload, Mapping):
        return None
    value = payload.get("calibrated_probability")
    if value is None or isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    probability = float(value)
    if not math.isfinite(probability) or not 0.0 <= probability <= 1.0:
        return None
    return probability


class SignalScorecardStore:
    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with closing(self._connect()) as connection, self._transaction(connection):
            self._ensure_schema(connection)

    def _connect(self) -> sqlite3.Connection:
        # isolation_level=None keeps sqlite3 out of implicit transaction control so writers
        # can take an explicit BEGIN IMMEDIATE lock before the read that guards the write.
        connection = sqlite3.connect(self.path, timeout=10.0, isolation_level=None)
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    @contextmanager
    def _transaction(self, connection: sqlite3.Connection) -> Iterator[sqlite3.Connection]:
        connection.execute("BEGIN IMMEDIATE")
        try:
            yield connection
        except BaseException:
            connection.rollback()
            raise
        connection.commit()

    def _ensure_schema(self, connection: sqlite3.Connection) -> None:
        version = int(connection.execute("PRAGMA user_version").fetchone()[0])
        exists = (
            connection.execute(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='signals'"
            ).fetchone()
            is not None
        )
        if not exists:
            connection.execute(
                """
                CREATE TABLE signals (
                  signal_id TEXT PRIMARY KEY,
                  symbol TEXT NOT NULL,
                  market TEXT NOT NULL,
                  issued_session TEXT NOT NULL,
                  direction TEXT NOT NULL,
                  reference_price REAL NOT NULL,
                  horizon_sessions INTEGER NOT NULL,
                  policy_version TEXT NOT NULL,
                  payload_json TEXT NOT NULL,
                  outcome_session TEXT,
                  outcome_price REAL,
                  signed_return_gross REAL,
                  outcome_status TEXT NOT NULL DEFAULT 'PENDING'
                )
                """
            )
            connection.execute(
                """
                CREATE INDEX signal_policy_horizon
                ON signals(policy_version, horizon_sessions, outcome_status)
                """
            )
            connection.execute(
                "CREATE INDEX signal_symbol_status ON signals(symbol, outcome_status)"
            )
            self._ensure_baseline_table(connection)
            connection.execute(f"PRAGMA user_version={SCHEMA_VERSION}")
            return
        columns = {str(row[1]) for row in connection.execute("PRAGMA table_info(signals)")}
        if version != SCHEMA_VERSION or not columns >= _REQUIRED_COLUMNS:
            raise SignalScorecardSchemaError(
                f"{self.path} holds scorecard schema version {version} "
                f"(columns={sorted(columns)}), expected version {SCHEMA_VERSION} with "
                f"{sorted(_REQUIRED_COLUMNS)}. Migrate or remove the file explicitly; old "
                "rows are not reinterpreted under the current schema."
            )
        self._ensure_baseline_table(connection)

    @staticmethod
    def _ensure_baseline_table(connection: sqlite3.Connection) -> None:
        """기준선 보조 테이블. ``user_version`` 은 올리지 않는다.

        ``signals`` 의 열과 **행의 의미가 그대로**이기 때문이다: 이 테이블은 세션쌍 단위의 별도
        관측이고 신호 행을 재해석하지 않는다. 버전을 올리면 지금 돌고 있는 워커의 v2 원장이
        :class:`SignalScorecardSchemaError` 로 통째로 BROKEN 이 되는데, 그것은 스키마 정직성이
        아니라 가동 중인 측정면을 끄는 일이다. 반대로 버전을 유지하면 구 코드가 이 파일을 열어도
        (모르는 테이블은 무시) 그대로 읽힌다 — 앞뒤로 호환된다.
        """
        connection.execute(
            """
            CREATE TABLE IF NOT EXISTS session_baselines (
              market TEXT NOT NULL,
              issued_session TEXT NOT NULL,
              outcome_session TEXT NOT NULL,
              revision TEXT NOT NULL,
              universe TEXT NOT NULL,
              source TEXT NOT NULL,
              up_count INTEGER NOT NULL,
              down_count INTEGER NOT NULL,
              flat_count INTEGER NOT NULL,
              price_basis TEXT NOT NULL,
              computed_at_utc TEXT NOT NULL,
              PRIMARY KEY (market, issued_session, outcome_session, revision)
            )
            """
        )

    def record_signal(
        self,
        *,
        signal_id: str,
        symbol: str,
        market: str,
        issued_session: str,
        direction: str,
        reference_price: float,
        horizon_sessions: int,
        policy_version: str,
        **extra: Any,
    ) -> None:
        """Persist one immutable signal.

        Re-recording the exact same payload is a no-op (settlement replays are safe); the
        same ``signal_id`` with any different field raises ``ValueError`` instead of
        rewriting history.
        """
        normalized_symbol = _normalize_code(symbol, field="symbol")
        normalized_market = _normalize_code(market, field="market")
        normalized_session = _normalize_session(issued_session, field="issued_session")
        normalized_direction = direction.strip().upper()
        if normalized_direction not in {"LONG", "SHORT"}:
            raise ValueError("direction must be LONG or SHORT")
        if not math.isfinite(reference_price) or reference_price <= 0:
            raise ValueError("reference_price must be positive and finite")
        if horizon_sessions <= 0:
            raise ValueError("horizon_sessions must be positive")
        payload = {
            "signal_id": signal_id,
            "symbol": normalized_symbol,
            "market": normalized_market,
            "issued_session": normalized_session,
            "direction": normalized_direction,
            "reference_price": float(reference_price),
            "horizon_sessions": int(horizon_sessions),
            "policy_version": policy_version,
            **extra,
        }
        canonical = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
        with closing(self._connect()) as connection, self._transaction(connection):
            # BEGIN IMMEDIATE holds the write lock across the read, so a concurrent writer
            # cannot slip an INSERT between this SELECT and the INSERT below and turn the
            # intended immutability ValueError into a raw IntegrityError.
            existing = connection.execute(
                "SELECT payload_json FROM signals WHERE signal_id=?", (signal_id,)
            ).fetchone()
            if existing is not None:
                if existing["payload_json"] != canonical:
                    raise ValueError(f"immutable signal conflict for {signal_id}")
                return
            connection.execute(
                """
                INSERT INTO signals (
                  signal_id, symbol, market, issued_session, direction, reference_price,
                  horizon_sessions, policy_version, payload_json
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    signal_id, normalized_symbol, normalized_market, normalized_session,
                    normalized_direction, float(reference_price), int(horizon_sessions),
                    policy_version, canonical,
                ),
            )

    def settle_due_signals(
        self,
        closes_by_symbol: Mapping[str, Mapping[str, Any]],
        *,
        expected_sessions: Sequence[str],
    ) -> dict[str, Any]:
        """Settle pending signals on their exact h-th trading day.

        ``closes_by_symbol`` maps ``symbol -> {session: close}``; only the signal's own
        symbol is consulted.  ``expected_sessions`` is the caller's trading-day calendar in
        chronological order - the outcome session is ``calendar[issued_index + horizon]``,
        so a hole in the close map can no longer promote a later session into the horizon
        slot.  Every session of the horizon window must carry a usable close; otherwise the
        signal stays ``PENDING`` and the missing sessions are reported, because a gap means
        the exact-session claim cannot be verified against the data actually supplied.

        Returns a report: ``settled``, ``pending`` (still unsettled rows), ``corrupt_closes``
        with ``corrupt_close_refs`` (``SYMBOL:session`` of skipped entries) and ``unsettled``
        rows carrying ``reason`` (``ISSUED_SESSION_NOT_IN_CALENDAR``, ``HORIZON_NOT_REACHED``,
        ``SYMBOL_NOT_PROVIDED``, ``CLOSE_MISSING``) and ``missing_sessions``.
        """
        calendar = self._normalize_calendar(expected_sessions)
        calendar_index = {session: index for index, session in enumerate(calendar)}
        closes, corrupt_refs = self._normalize_closes(closes_by_symbol)
        settled = 0
        unsettled: list[dict[str, Any]] = []
        with closing(self._connect()) as connection, self._transaction(connection):
            pending = connection.execute(
                """
                SELECT signal_id, symbol, issued_session, direction, reference_price,
                       horizon_sessions
                FROM signals WHERE outcome_status='PENDING'
                ORDER BY issued_session, signal_id
                """
            ).fetchall()
            for row in pending:
                symbol = str(row["symbol"])
                issued = str(row["issued_session"])
                horizon = int(row["horizon_sessions"])
                start = calendar_index.get(issued)
                if start is None:
                    unsettled.append(
                        self._unsettled(row, "ISSUED_SESSION_NOT_IN_CALENDAR", [])
                    )
                    continue
                window = list(calendar[start + 1: start + 1 + horizon])
                if len(window) < horizon:
                    unsettled.append(self._unsettled(row, "HORIZON_NOT_REACHED", []))
                    continue
                symbol_closes = closes.get(symbol)
                if symbol_closes is None:
                    unsettled.append(self._unsettled(row, "SYMBOL_NOT_PROVIDED", window))
                    continue
                missing = [session for session in window if session not in symbol_closes]
                if missing:
                    unsettled.append(self._unsettled(row, "CLOSE_MISSING", missing))
                    continue
                outcome_session = window[-1]
                outcome_price = symbol_closes[outcome_session]
                raw_return = outcome_price / float(row["reference_price"]) - 1.0
                signed_return = raw_return if row["direction"] == "LONG" else -raw_return
                status = "WIN" if signed_return > 0 else ("LOSS" if signed_return < 0 else "FLAT")
                cursor = connection.execute(
                    """
                    UPDATE signals
                    SET outcome_session=?, outcome_price=?, signed_return_gross=?,
                        outcome_status=?
                    WHERE signal_id=? AND outcome_status='PENDING'
                    """,
                    (
                        outcome_session, outcome_price, signed_return, status,
                        row["signal_id"],
                    ),
                )
                settled += cursor.rowcount
        return {
            "settled": settled,
            "pending": len(pending) - settled,
            "corrupt_closes": len(corrupt_refs),
            "corrupt_close_refs": corrupt_refs,
            "unsettled": unsettled,
        }

    @staticmethod
    def _unsettled(row: sqlite3.Row, reason: str, missing: Sequence[str]) -> dict[str, Any]:
        return {
            "signal_id": str(row["signal_id"]),
            "symbol": str(row["symbol"]),
            "issued_session": str(row["issued_session"]),
            "horizon_sessions": int(row["horizon_sessions"]),
            "reason": reason,
            "missing_sessions": list(missing),
        }

    @staticmethod
    def _normalize_calendar(expected_sessions: Sequence[str]) -> list[str]:
        if isinstance(expected_sessions, str):
            raise TypeError("expected_sessions must be a sequence of session keys, not a string")
        sessions = [
            _normalize_session(value, field="expected_sessions entry")
            for value in expected_sessions
        ]
        if not sessions:
            raise ValueError("expected_sessions must list the trading-day calendar")
        for previous, current in pairwise(sessions):
            if current <= previous:
                raise ValueError(
                    "expected_sessions must be strictly ascending unique session keys "
                    f"(got {previous} then {current})"
                )
        return sessions

    @staticmethod
    def _normalize_closes(
        closes_by_symbol: Mapping[str, Mapping[str, Any]],
    ) -> tuple[dict[str, dict[str, float]], list[str]]:
        normalized: dict[str, dict[str, float]] = {}
        corrupt: list[str] = []
        for raw_symbol, sessions in closes_by_symbol.items():
            symbol = _normalize_code(raw_symbol, field="closes_by_symbol key")
            if symbol in normalized:
                raise ValueError(f"closes_by_symbol has duplicate symbol {symbol}")
            if not isinstance(sessions, Mapping):
                raise TypeError(f"closes_by_symbol[{symbol}] must map session -> close")
            per_symbol: dict[str, float] = {}
            seen: set[str] = set()
            for raw_session, raw_price in sessions.items():
                session = _normalize_session(
                    raw_session, field=f"closes_by_symbol[{symbol}] session"
                )
                if session in seen:
                    raise ValueError(f"closes_by_symbol[{symbol}] has duplicate session {session}")
                seen.add(session)
                price = _coerce_close(raw_price)
                if price is None:
                    corrupt.append(f"{symbol}:{session}")
                    continue
                per_symbol[session] = price
            normalized[symbol] = per_symbol
        return normalized, sorted(corrupt)

    # ── 기준선 팔 ─────────────────────────────────────────────────────────────────────
    def record_session_baseline(
        self,
        *,
        market: str,
        issued_session: str,
        outcome_session: str,
        up_count: int,
        down_count: int,
        flat_count: int,
        universe: str,
        source: str,
        price_basis: str,
        computed_at_utc: str,
        revision: str = BASELINE_REVISION,
    ) -> str:
        """한 세션쌍의 **무정보 기준선**(원장 유니버스 상승/하락/보합 수)을 기록한다.

        호출자는 정산기다: 결과 세션이 **완료된 뒤에** 같은 원장으로 계산하므로 look-ahead 가
        구조적으로 0 이다(이 함수는 종가를 직접 읽지 않는다 — 판독은 각 시장 store 소유).

        반환 = ``RECORDED`` / ``UNCHANGED``(같은 값 재기록 = 정산 재실행 안전) /
        ``CONFLICT``(같은 세션쌍에 다른 수치 — 덮지 않고 사실만 알린다. 원장 보충으로 유니버스가
        늘어난 경우가 여기 걸린다: 이미 확정된 스킬의 분모를 조용히 바꾸지 않는다).
        """
        normalized_market = _normalize_code(market, field="market")
        issued = _normalize_session(issued_session, field="issued_session")
        outcome = _normalize_session(outcome_session, field="outcome_session")
        if outcome <= issued:
            raise ValueError(
                f"outcome_session {outcome} must be after issued_session {issued}"
            )
        counts = {"up_count": up_count, "down_count": down_count, "flat_count": flat_count}
        for field, value in counts.items():
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise ValueError(f"{field} must be a non-negative int, got {value!r}")
        if up_count + down_count <= 0:
            # 상승·하락이 하나도 없으면 비율의 분모가 없다 — 0/0 을 0.0 으로 위장하지 않는다.
            raise ValueError("baseline needs at least one up or down member")
        if not universe.strip() or not source.strip() or not price_basis.strip():
            raise ValueError("universe/source/price_basis are required provenance")
        with closing(self._connect()) as connection, self._transaction(connection):
            existing = connection.execute(
                """
                SELECT up_count, down_count, flat_count, universe, source, price_basis
                FROM session_baselines
                WHERE market=? AND issued_session=? AND outcome_session=? AND revision=?
                """,
                (normalized_market, issued, outcome, revision),
            ).fetchone()
            if existing is not None:
                same = (
                    int(existing["up_count"]) == up_count
                    and int(existing["down_count"]) == down_count
                    and int(existing["flat_count"]) == flat_count
                    and str(existing["universe"]) == universe
                    and str(existing["source"]) == source
                    and str(existing["price_basis"]) == price_basis
                )
                return "UNCHANGED" if same else "CONFLICT"
            connection.execute(
                """
                INSERT INTO session_baselines (
                  market, issued_session, outcome_session, revision, universe, source,
                  up_count, down_count, flat_count, price_basis, computed_at_utc
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    normalized_market, issued, outcome, revision, universe, source,
                    up_count, down_count, flat_count, price_basis, computed_at_utc,
                ),
            )
        return "RECORDED"

    def unbaselined_cohorts(
        self, *, market: str | None = None, revision: str = BASELINE_REVISION,
    ) -> list[dict[str, Any]]:
        """기준선이 아직 없는 **정산 완료 코호트**(market, issued_session, outcome_session).

        정산기가 이 목록만 계산하면 되므로 이미 기록된 세션쌍의 원장을 다시 읽지 않는다.
        정산 이력이 있는 옛 코호트도 그대로 나오므로 첫 실행에서 소급 계산된다(기준선 없는
        코호트는 스킬 계산에서 빠지고 그 사실이 ``cohorts_missing_baseline`` 로 보인다).
        """
        query = """
            SELECT s.market AS market, s.issued_session AS issued_session,
                   s.outcome_session AS outcome_session, COUNT(*) AS decided_n
            FROM signals AS s
            LEFT JOIN session_baselines AS b
              ON b.market = s.market
             AND b.issued_session = s.issued_session
             AND b.outcome_session = s.outcome_session
             AND b.revision = ?
            WHERE s.outcome_status IN ('WIN', 'LOSS')
              AND s.outcome_session IS NOT NULL
              AND b.market IS NULL
        """
        parameters: list[Any] = [revision]
        if market is not None:
            query += " AND s.market = ?"
            parameters.append(_normalize_code(market, field="market"))
        query += """
            GROUP BY s.market, s.issued_session, s.outcome_session
            ORDER BY s.issued_session, s.outcome_session, s.market
        """
        with closing(self._connect()) as connection:
            rows = connection.execute(query, tuple(parameters)).fetchall()
        return [dict(row) for row in rows]

    def session_baselines(
        self, *, revision: str = BASELINE_REVISION,
    ) -> dict[tuple[str, str, str], dict[str, Any]]:
        """(market, issued_session, outcome_session) → 기록된 기준선 행."""
        with closing(self._connect()) as connection:
            rows = connection.execute(
                "SELECT * FROM session_baselines WHERE revision=?", (revision,)
            ).fetchall()
        return {
            (str(row["market"]), str(row["issued_session"]), str(row["outcome_session"])):
                dict(row)
            for row in rows
        }

    def get(self, signal_id: str) -> dict[str, Any] | None:
        with closing(self._connect()) as connection:
            row = connection.execute(
                "SELECT * FROM signals WHERE signal_id=?", (signal_id,)
            ).fetchone()
        return dict(row) if row is not None else None

    def summarize(
        self,
        policy_version: str,
        horizon: int,
        *,
        symbol: str | None = None,
        baseline_revision: str = BASELINE_REVISION,
    ) -> dict[str, Any]:
        """Summarize settled signals of one policy/horizon (optionally one symbol).

        ``hit_rate`` and the Wilson interval use the **decided** denominator
        (``wins + losses``).  FLAT outcomes carry no direction information, so counting them
        in the denominator only - as a non-win - biased the hit rate downwards; they are
        reported separately as ``flat_n`` and ``n`` keeps the completed total.

        Returns are gross (``mean_signed_return_gross`` / ``median_signed_return_gross``):
        no fees, tax or slippage are deducted.

        ``baseline`` is the **only** field that makes ``hit_rate`` readable: it holds the
        no-information arm (same session pair, whole ledger up-rate), the per-cohort skill in
        percentage points and ``independent_sessions`` - the session-pair count that is the
        real observation unit.  ``hit_rate`` without it is the market's own up-rate under the
        signal's name (2026-08 실측: 세션쌍 3 개에서 시장 상승비율이 36~72% 로 흔들렸고 스킬
        부호가 코호트마다 뒤집혔다).
        """
        normalized_symbol = _normalize_code(symbol, field="symbol") if symbol is not None else None
        query = """
            SELECT outcome_status, signed_return_gross, market, issued_session,
                   outcome_session, direction, payload_json
            FROM signals WHERE policy_version=? AND horizon_sessions=?
        """
        parameters: list[Any] = [policy_version, horizon]
        if normalized_symbol is not None:
            query += " AND symbol=?"
            parameters.append(normalized_symbol)
        with closing(self._connect()) as connection:
            rows = connection.execute(query, tuple(parameters)).fetchall()
        completed = [row for row in rows if row["outcome_status"] != "PENDING"]
        returns = [
            float(row["signed_return_gross"])
            for row in completed
            if row["signed_return_gross"] is not None
        ]
        wins = sum(row["outcome_status"] == "WIN" for row in completed)
        losses = sum(row["outcome_status"] == "LOSS" for row in completed)
        flat_n = sum(row["outcome_status"] == "FLAT" for row in completed)
        decided_n = wins + losses
        low, high = wilson95(wins, decided_n)
        return {
            "policy_version": policy_version,
            "horizon_sessions": horizon,
            "symbol": normalized_symbol,
            "n": len(completed),
            "pending_n": len(rows) - len(completed),
            "wins": wins,
            "losses": losses,
            "flat_n": flat_n,
            "decided_n": decided_n,
            "hit_rate": wins / decided_n if decided_n else None,
            "wilson95_low": low,
            "wilson95_high": high,
            # ⚠️ 위 세 값의 분모는 **신호 건수**다. 같은 세션의 신호 수백 건은 같은 시장 하루를
            # 공유하므로 독립 시행이 아니고, 그래서 이 구간은 실제보다 좁다. 독립 관측 축은
            # ``baseline.independent_sessions`` 이며 두 축을 절대 섞어 읽지 않는다.
            "hit_rate_basis": "PER_SIGNAL_CLUSTERED_BY_SESSION",
            "wilson95_basis": "PER_SIGNAL_CLUSTERED_BY_SESSION",
            "mean_signed_return_gross": statistics.fmean(returns) if returns else None,
            "median_signed_return_gross": statistics.median(returns) if returns else None,
            "baseline": self._baseline_arm(completed, revision=baseline_revision),
        }

    def _baseline_arm(
        self, completed: Sequence[sqlite3.Row], *, revision: str,
    ) -> dict[str, Any]:
        """정산 완료 행 → 기준선 대조 팔(세션쌍 = 독립 관측 1건).

        코호트(= market × issued_session × outcome_session)마다 ①그 코호트의 적중률 ②같은
        세션쌍의 원장 유니버스 상승비율에서 **그 코호트의 방향 구성**으로 만든 기대 적중률을
        나란히 두고 그 차이를 ``skill_pp`` 로 낸다. LONG 신호의 무정보 기대치는 상승비율,
        SHORT 는 하락비율이므로 방향 구성을 반영하지 않으면 SHORT 가 많은 코호트에서 스킬이
        통째로 뒤집힌다.

        기준선이 없는 코호트는 **스킬 계산에서 빠지고** 그 수가 ``cohorts_missing_baseline``
        으로 보인다(없는 기준선을 0.5 로 채우지 않는다).
        """
        baselines = self.session_baselines(revision=revision)
        grouped: dict[tuple[str, str, str], dict[str, Any]] = {}
        probability_rows = 0
        for row in completed:
            outcome_session = row["outcome_session"]
            if not outcome_session:
                continue
            key = (
                str(row["market"]), str(row["issued_session"]), str(outcome_session),
            )
            cohort = grouped.setdefault(
                key,
                {"decided_n": 0, "wins": 0, "flat_n": 0, "long_decided": 0, "short_decided": 0},
            )
            status = str(row["outcome_status"])
            if status == "FLAT":
                cohort["flat_n"] += 1
                continue
            cohort["decided_n"] += 1
            if status == "WIN":
                cohort["wins"] += 1
            if str(row["direction"]) == "LONG":
                cohort["long_decided"] += 1
            else:
                cohort["short_decided"] += 1
            if _payload_probability(row["payload_json"]) is not None:
                probability_rows += 1

        cohorts: list[dict[str, Any]] = []
        missing = 0
        universes: set[str] = set()
        sources: set[str] = set()
        bases: set[str] = set()
        # 날짜 우선 정렬 — 아래 ``cohorts`` 꼬리 자르기가 "최신 N 개"를 뜻하게 한다(시장 우선으로
        # 정렬하면 시장이 둘일 때 한쪽 시장의 옛 코호트만 남는다).
        ordered = sorted(grouped.items(), key=lambda item: (item[0][1], item[0][2], item[0][0]))
        for (market, issued, outcome), cohort in ordered:
            decided = int(cohort["decided_n"])
            entry: dict[str, Any] = {
                "market": market,
                "issued_session": issued,
                "outcome_session": outcome,
                "decided_n": decided,
                "wins": int(cohort["wins"]),
                "flat_n": int(cohort["flat_n"]),
                "long_decided": int(cohort["long_decided"]),
                "short_decided": int(cohort["short_decided"]),
                "hit_rate": cohort["wins"] / decided if decided else None,
            }
            baseline = baselines.get((market, issued, outcome))
            if baseline is None or decided <= 0:
                missing += 1
                entry.update({
                    "baseline_status": "MISSING",
                    "baseline_up_rate": None,
                    "expected_hit_rate": None,
                    "skill_pp": None,
                })
                cohorts.append(entry)
                continue
            up = int(baseline["up_count"])
            down = int(baseline["down_count"])
            flat = int(baseline["flat_count"])
            up_rate = up / (up + down)
            expected = (
                entry["long_decided"] * up_rate + entry["short_decided"] * (1.0 - up_rate)
            ) / decided
            universes.add(str(baseline["universe"]))
            sources.add(str(baseline["source"]))
            bases.add(str(baseline["price_basis"]))
            entry.update({
                "baseline_status": "OK",
                "baseline_universe": str(baseline["universe"]),
                "baseline_source": str(baseline["source"]),
                "baseline_price_basis": str(baseline["price_basis"]),
                "baseline_up": up,
                "baseline_down": down,
                "baseline_flat": flat,
                "baseline_universe_n": up + down + flat,
                # 분모는 적중률과 같은 **결정된 것만**(상승+하락) 이다 — 원장 보합을 분모에
                # 넣으면 기준선만 낮아져 스킬이 공짜로 생긴다.
                "baseline_up_rate": up_rate,
                "expected_hit_rate": expected,
                "skill_pp": (entry["hit_rate"] - expected) * 100.0,
            })
            cohorts.append(entry)

        scored = [row for row in cohorts if row["baseline_status"] == "OK"]
        independent = len(scored)
        decided_total = sum(int(row["decided_n"]) for row in scored)
        wins_total = sum(int(row["wins"]) for row in scored)
        expected_total = sum(
            float(row["expected_hit_rate"]) * int(row["decided_n"]) for row in scored
        )
        positive = sum(1 for row in scored if float(row["skill_pp"]) > 0)
        signs = {
            (1 if float(row["skill_pp"]) > 0 else (-1 if float(row["skill_pp"]) < 0 else 0))
            for row in scored
        }
        low, high = wilson95(positive, independent)
        pooled_hit = wins_total / decided_total if decided_total else None
        pooled_expected = expected_total / decided_total if decided_total else None
        if independent == 0:
            status = "NOT_COMPUTED"
        elif independent < BASELINE_MIN_INDEPENDENT_SESSIONS:
            status = "INSUFFICIENT_SAMPLE"
        else:
            status = "OBSERVED"
        return {
            "revision": revision,
            "status": status,
            "universe": sorted(universes),
            "source": sorted(sources),
            "price_basis": sorted(bases),
            "observation_unit": "SESSION_PAIR",
            "independent_sessions": independent,
            "min_independent_sessions": BASELINE_MIN_INDEPENDENT_SESSIONS,
            "cohort_count": len(cohorts),
            "cohorts_missing_baseline": missing,
            "baselined_decided_n": decided_total,
            "baselined_hit_rate": pooled_hit,
            "baseline_up_rate": (
                statistics.fmean([float(row["baseline_up_rate"]) for row in scored])
                if scored else None
            ),
            "expected_hit_rate": pooled_expected,
            "skill_pp": (
                (pooled_hit - pooled_expected) * 100.0
                if pooled_hit is not None and pooled_expected is not None else None
            ),
            "skill_pp_mean_cohort": (
                statistics.fmean([float(row["skill_pp"]) for row in scored]) if scored else None
            ),
            "cohorts_with_positive_skill": positive,
            "skill_sign_mixed": len(signs - {0}) > 1,
            "skill_wilson95_low": low,
            "skill_wilson95_high": high,
            "skill_wilson95_basis": "SESSION_PAIR_SIGN_TEST",
            "brier": None,
            "brier_status": (
                "NOT_A_PROBABILITY" if probability_rows == 0
                else "CALIBRATION_TARGET_UNDECLARED"
            ),
            "brier_reason": (
                "aggregate_score 는 정책 가중 합성을 0~100 으로 재척도한 값(50=중립)이지 확률이 "
                "아니다(trade/application/decision_feature_bundle.py 의 aggregate 산식). 정책의 "
                "calibration 블록이 비어 있어 발행 payload 에 calibrated_probability 도 없다 — "
                "확률이 없으면 Brier 는 산출하지 않고 적중률만 낸다."
                if probability_rows == 0 else
                "발행 payload 에 calibrated_probability 가 있으나 정책이 그 확률의 대상 사건을 "
                "선언하지 않는다 — 무엇에 대한 확률인지 모르는 값으로 Brier 를 계산하지 않는다."
            ),
            "rows_with_calibrated_probability": probability_rows,
            "cohorts": cohorts[-_BASELINE_MAX_COHORTS:],
            "note": (
                "기준선 = 같은 발행→정산 세션쌍의 원장 유니버스 상승비율(종가 대비 종가). 발행 "
                "모집단(관심종목·후보·보유 심볼 풀)은 이 유니버스의 부분집합이라 종목 선택 효과가 "
                "skill_pp 에 포함된다. 적중률만으로는 그 날 시장이 오른 것과 신호가 맞은 것을 "
                "구분할 수 없다."
            ),
        }


__all__ = [
    "BASELINE_MIN_INDEPENDENT_SESSIONS",
    "BASELINE_REVISION",
    "BASELINE_UNIVERSE_LEDGER",
    "SCHEMA_VERSION",
    "SignalScorecardSchemaError",
    "SignalScorecardStore",
    "wilson95",
]
