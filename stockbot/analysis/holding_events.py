"""STR-9 — 보유 종목 이벤트의 **수집 축**(``holding_events``) — 원천 수집만.

"내 보유 종목에 언제 무슨 일이 예정돼 있나"의 결합(보유 × 이벤트)은 Rust 가 한다:
``stock-surface`` ``GET /api/v1/runtime/holding-events?market=KR|US``
(``ui.runtime_holding_events.v1`` · ``legacy_import::desk_projection::holdings``). 보유 = Rust Shadow
러너 ``runtime.sqlite`` 의 ``open_positions``(시장별 계좌), 러너가 가동 중이 아니면 보유는 ``null`` +
``RUNTIME_NOT_SERVING``.

2026-10-03 까지 이 축은 컷오버 뒤 아무도 갱신하지 않는 레거시 섀도북 원장
(``LEGACY_COUNTERFACTUAL_LEDGER`` · ``shared.contracts.legacy_holdings``)으로 보유를 정했고, 결합본
``holding_events.v1.json`` 을 직접 썼다. 이제 그 원장은 이 축에서 읽지 않고(폴백 없음), 결합본도 쓰지
않는다.

이 모듈이 수집하는 것 — 보유 종목에 묶여서 다른 축이 모으지 않는 원천 하나:

| 원천 | 파일(``data/state``) |
|---|---|
| KIS ``inquire-price`` 종목상태(관리종목·거래정지 지정 사유) | ``kr_holding_status.v1.json`` |

실적 예정일은 ``kr_earnings`` 축(``kr_earnings_calendar.json`` v2 — Rust ``stock-surface desk-collect``)이
분석 lake 의 재무 기간이 있는 KR 전 종목을 종목별로 계산한다. 보유 종목은 Rust 보유 이벤트 결합이 거기서 고른다.

**수집 대상 판독.** 어떤 종목을 KIS 에 물을지만 정한다: :func:`read_held_kr_symbols` = 러너 관심
판독(:func:`read_runner_interest`)의 KR 보유 부분이다. 화면에 나가는 보유 사실은 Rust 의 세대 검증 판독이며
이 목록이 아니다. 대상 판독 실패는 사유와 함께 파일에 남고, Rust 결합은 수집되지 않은 보유 종목을
"미수집"으로 드러낸다(``지정 없음``으로 둔갑하지 않는다).

**러너 관심 판독(리드 6e 2026-10-14).** Python 소비자가 "관심 종목"을 읽는 곳은 :func:`read_runner_interest`
하나다 — 러너 자신의 진술만 읽고, 2026-09-25(KR)·10-02(US)에 멈춘 구 스캔 후보 파일
(``data/observe/candidates/KR_*.json`` · ``data/us/observe/candidates/US_*.json``)은 읽지 않으며 대신할 것도
두지 않는다. 러너 ``runtime.sqlite`` 를 ``mode=ro`` + ``query_only`` 로 열어(쓰기 잠금 없음 · WAL 일관성 유지 ·
파일 생성 없음) 한 읽기 트랜잭션으로:

- 보유 = ``open_positions`` 중 그 시장의 ``qty_raw != 0`` 행(``stock-host`` ``deploy.rs`` ``held_instruments`` 와
  Rust 데스크 ``surface_http/runtime.rs`` ``interest_symbols`` 의 규칙), 가장 오래된 ``opened_at_ns`` 먼저;
- 후보 = ``candidate_record`` 중 ``state != 'CLOSED'``, ``SCENARIO_READY`` 먼저 그다음 최신 ``created_at_ns``;
- as-of = ``runtime_heartbeat.sent_at_ns`` 최댓값(러너의 마지막 진술). 러너가 멈춰 있으면 그 DB 가 가진
  마지막 진술을 쓰고, 이 시각이 그것이 언제인지 말한다. heartbeat 가 없으면 사유(실패 아님).

종목은 배포의 ``shadow_config.v1`` 로 시장·종목코드에 귀속하고 각 종목은 한 번만 나온다.

**trade-inert**: 어떤 값도 진입·사이징·청산 판정에 들어가지 않는다. 산출 실패는 사유를 남기고 no-op 이다.
"""
from __future__ import annotations

import re
import sqlite3
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.kr.gates.stock_status import StockStatus
from stockbot.shared.paths import resolve_state_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date

log = get_logger(__name__)

#: 수집 파일(Rust ``desk_projection::holdings::KR_HOLDING_STATUS_*`` 와 같은 이름·스키마).
KR_HOLDING_STATUS_FILENAME = "kr_holding_status.v1.json"
KR_HOLDING_STATUS_SCHEMA = "kr_holding_status.v1"

#: 한 번에 상태를 조회할 보유 종목 상한(KIS 1종목=1콜). 넘는 종목은 파일에 ``truncated`` 로 세고,
#: Rust 결합은 그 종목을 "미수집"으로 드러낸다.
MAX_STATUS_SYMBOLS = 40

#: 러너 DB 판독 대기(쓰기 쪽을 기다리지 않는다 — 실패는 다음 주기).
RUNTIME_READ_TIMEOUT_S = 0.25
RUNTIME_DB = "runtime.sqlite"

StatusLookup = Callable[[str], StockStatus | None]
#: ``(러너 상태 폴더, 그 배포의 shadow_config.v1 파일들)``.
Deployment = tuple[Path, Sequence[Path]]


def _kr_symbol(symbol: object) -> str | None:
    """KRX 6자 단축코드만 통과(이 수집의 소스가 KR 전용이라 미장 티커는 섞지 않는다). 영문을 섞은 코드
    (``0220W0``)도 국장 종목이다 — ``analyze_symbol_jobs`` 와 같은 규약."""
    if isinstance(symbol, str) and re.fullmatch(r"[0-9A-Z]{6}", symbol):
        return symbol
    return None


@dataclass(frozen=True)
class HeldTargets:
    """수집 대상(보유 KR 종목) 판독 결과.

    ``status``: ``OK`` · ``PARTIAL``(일부 배포·종목을 못 읽음) · ``UNREADABLE``(전부 못 읽음) ·
    ``NOT_CONFIGURED``(배포 미지정). ``symbols`` 는 보유 순서(가장 오래된 보유 먼저), 중복 없음.
    """

    status: str
    symbols: tuple[str, ...] = ()
    blank_reason: str | None = None
    sources: tuple[str, ...] = field(default_factory=tuple)

    def to_dict(self) -> dict[str, Any]:
        return {
            "status": self.status,
            "blank_reason": self.blank_reason,
            "symbols": list(self.symbols),
            "sources": list(self.sources),
        }


NOT_CONFIGURED = HeldTargets(
    "NOT_CONFIGURED",
    blank_reason="러너 배포 미지정(--runtime-state · --shadow-config) — 보유 종목상태 수집 대상 없음",
)

#: 러너 관심 판독의 배포 미지정 사유(소비자 공통).
INTEREST_NOT_CONFIGURED = "러너 배포 미지정(--runtime-state · --shadow-config) — 러너 보유·후보 종목 없음"


def _iso_ns(ns: int | None) -> str | None:
    """나노초 epoch → UTC ISO(마이크로초까지, 부동소수 없이)."""
    if ns is None:
        return None
    return (datetime(1970, 1, 1, tzinfo=UTC) + timedelta(microseconds=ns // 1000)).isoformat()


@dataclass(frozen=True)
class RunnerInterest:
    """러너 자신의 진술(``runtime.sqlite``)로 읽은 한 시장의 관심 종목 — :func:`read_runner_interest`.

    ``status``: ``OK`` · ``PARTIAL``(일부 배포·기록·종목을 못 읽음) · ``UNREADABLE``(어느 배포의 보유도 못
    읽음) · ``NOT_CONFIGURED``(배포 미지정). ``held`` = 수량 있는 ``open_positions``(가장 오래된 보유 먼저),
    ``candidates`` = 닫히지 않은 ``candidate_record``(``SCENARIO_READY`` 먼저, 그다음 최신 생성 먼저) — 각
    목록 안에서 종목은 한 번. ``as_of_ns`` = 배포들 중 가장 늦은 러너 진술 시각(``runtime_heartbeat``),
    ``deployment_as_of`` = 배포(DB)별 같은 값(없으면 ``None``). ``notes`` = 사유(한국어), ``sources`` = 읽은 DB.
    """

    market: str
    status: str
    held: tuple[str, ...] = ()
    candidates: tuple[str, ...] = ()
    as_of_ns: int | None = None
    deployment_as_of: tuple[tuple[str, int | None], ...] = ()
    notes: tuple[str, ...] = ()
    sources: tuple[str, ...] = ()

    @property
    def symbols(self) -> tuple[str, ...]:
        """보유, 그다음 후보 — 각 종목 한 번."""
        return tuple(dict.fromkeys((*self.held, *self.candidates)))

    @property
    def blank_reason(self) -> str | None:
        return " · ".join(self.notes) or None

    @property
    def as_of_utc(self) -> str | None:
        return _iso_ns(self.as_of_ns)

    def held_targets(self) -> HeldTargets:
        """보유 부분 — ``holding_events`` 의 수집 대상."""
        if self.status == "NOT_CONFIGURED":
            return NOT_CONFIGURED
        if self.status == "UNREADABLE":
            return HeldTargets("UNREADABLE", (), self.blank_reason or "러너 보유를 읽지 못함", self.sources)
        return HeldTargets(self.status, self.held, self.blank_reason, self.sources)

    def describe(self) -> str:
        """로그 한 줄 — 상태 · 수 · 진술 시각 · 사유."""
        text = (
            f"러너 {self.market} 관심 {self.status} 보유 {len(self.held)} · 후보 {len(self.candidates)}"
            f" · as-of {self.as_of_utc or '모름'}"
        )
        return text + (f" · {self.blank_reason}" if self.blank_reason else "")

    def to_dict(self) -> dict[str, Any]:
        return {
            "market": self.market,
            "status": self.status,
            "held": list(self.held),
            "candidates": list(self.candidates),
            "as_of_ns": self.as_of_ns,
            "as_of_utc": self.as_of_utc,
            "deployment_as_of": [
                {"source": source, "as_of_ns": ns, "as_of_utc": _iso_ns(ns)}
                for source, ns in self.deployment_as_of
            ],
            "blank_reason": self.blank_reason,
            "notes": list(self.notes),
            "sources": list(self.sources),
        }


@dataclass(frozen=True)
class _Statement:
    """한 배포 DB 의 진술 — 같은 읽기 트랜잭션의 세 질의."""

    held: list[tuple[str, int]]
    #: ``None`` = 후보 기록을 읽지 못함(``candidates_error`` 가 사유).
    candidates: list[tuple[str, str, int]] | None
    candidates_error: str | None
    as_of_ns: int | None
    as_of_note: str | None


def _read_statement(db: Path, market: str) -> _Statement:
    """``runtime.sqlite`` 읽기 전용 연결 한 번 · 읽기 트랜잭션 하나(세 질의가 같은 순간을 본다).

    보유를 못 읽으면 ``sqlite3.Error``(배포 전체를 못 읽음). 후보 표·heartbeat 표를 못 읽는 것은 그 부분의
    사유로 돌려준다 — 보유 판독을 막지 않는다.
    """
    if not db.is_file():
        raise FileNotFoundError(db)
    conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=RUNTIME_READ_TIMEOUT_S)
    try:
        conn.execute("PRAGMA query_only = 1")
        conn.execute("BEGIN")
        held = [
            (str(iid), int(opened or 0))
            for iid, opened in conn.execute(
                "SELECT instrument_id, min(opened_at_ns) FROM open_positions"
                " WHERE market = ? AND qty_raw != 0"
                " GROUP BY instrument_id ORDER BY min(opened_at_ns), instrument_id",
                (market,),
            )
        ]
        candidates: list[tuple[str, str, int]] | None
        try:
            candidates = [
                (str(iid), str(state), int(created or 0))
                for iid, state, created in conn.execute(
                    "SELECT instrument_id, state, created_at_ns FROM candidate_record WHERE state != 'CLOSED'"
                )
            ]
            candidates_error = None
        except sqlite3.OperationalError as exc:
            candidates, candidates_error = None, str(exc)
        as_of_ns: int | None = None
        as_of_note: str | None = None
        try:
            row = conn.execute("SELECT max(sent_at_ns) FROM runtime_heartbeat").fetchone()
            if row is None or row[0] is None:
                as_of_note = "heartbeat 행 없음 — 러너가 진술 시각을 남긴 적 없음(as-of 모름)"
            else:
                as_of_ns = int(row[0])
        except sqlite3.OperationalError as exc:
            as_of_note = f"heartbeat 를 읽지 못함 — {exc}(as-of 모름)"
        conn.execute("COMMIT")
    finally:
        conn.close()
    return _Statement(held, candidates, candidates_error, as_of_ns, as_of_note)


def _market_symbol(market: str, symbol: object) -> str | None:
    """귀속된 종목코드 — KR 은 KRX 6자 단축코드만, US 는 비지 않은 티커."""
    if market == "KR":
        return _kr_symbol(symbol)
    return symbol if isinstance(symbol, str) and symbol.strip() else None


def read_runner_interest(deployments: Iterable[Deployment], market: str) -> RunnerInterest:
    """러너의 ``market`` 관심 종목 — 보유, 그다음 열린 후보, 그리고 그 진술의 as-of. 절대 raise 하지 않는다.

    ``deployments`` = ``(러너 상태 폴더, 그 배포의 shadow_config.v1 파일들)``. 모듈 문서 "러너 관심 판독".
    """
    from stockbot.analysis.session_brief_inputs import _instrument_markets

    deployments = tuple(deployments)
    if not deployments:
        return RunnerInterest(market, "NOT_CONFIGURED", notes=(INTEREST_NOT_CONFIGURED,))
    held: list[tuple[int, str]] = []
    candidates: list[tuple[int, int, str]] = []
    notes: list[str] = []
    sources: list[str] = []
    as_of: list[tuple[str, int | None]] = []
    gaps = False
    read_any = False
    for state_dir, configs in deployments:
        db = Path(state_dir) / RUNTIME_DB
        sources.append(str(db))
        try:
            instruments, config_notes = _instrument_markets(tuple(Path(c) for c in configs))
        except Exception as exc:      # 설정 판독 사고도 사유로 남긴다(소비자 무중단)
            notes.append(f"{db}: 배포 설정을 읽지 못함 — {type(exc).__name__}")
            gaps = True
            continue
        notes.extend(config_notes)
        gaps = gaps or bool(config_notes)
        try:
            statement = _read_statement(db, market)
        except FileNotFoundError:
            notes.append(f"{db} 없음 — 러너가 이 폴더를 연 적 없음")
            gaps = True
            continue
        except sqlite3.Error as exc:
            notes.append(f"{db} 를 읽지 못함 — {exc}"[:300])
            gaps = True
            continue
        read_any = True
        as_of.append((str(db), statement.as_of_ns))
        if statement.as_of_note:
            notes.append(f"{db}: {statement.as_of_note}")
        unmapped = 0
        for instrument_id, opened in statement.held:
            attributed, symbol = instruments.get(instrument_id, (None, None))
            code = _market_symbol(market, symbol) if attributed == market else None
            if code is None:
                unmapped += 1
            else:
                held.append((opened, code))
        if unmapped:
            notes.append(f"{db}: 배포 설정이 {market} 종목코드로 귀속하지 않는 보유 {unmapped}건")
            gaps = True
        if statement.candidates is None:
            notes.append(f"{db}: 후보 기록을 읽지 못함 — {statement.candidates_error}"[:300])
            gaps = True
            continue
        for instrument_id, state, created in statement.candidates:
            attributed, symbol = instruments.get(instrument_id, (None, None))
            code = _market_symbol(market, symbol) if attributed == market else None
            if code is not None:     # 다른 시장·귀속 안 되는 후보는 이 시장의 관심이 아니다
                candidates.append((0 if state == "SCENARIO_READY" else 1, -created, code))
    if not read_any:
        return RunnerInterest(
            market, "UNREADABLE", notes=tuple(notes) or ("러너 기록을 읽지 못함",), sources=tuple(sources),
        )
    known = [ns for _source, ns in as_of if ns is not None]
    return RunnerInterest(
        market,
        "PARTIAL" if gaps else "OK",
        held=tuple(dict.fromkeys(code for _opened, code in sorted(held))),
        candidates=tuple(dict.fromkeys(code for _ready, _created, code in sorted(candidates))),
        as_of_ns=max(known) if known else None,
        deployment_as_of=tuple(as_of),
        notes=tuple(notes),
        sources=tuple(sources),
    )


def read_held_kr_symbols(deployments: Iterable[Deployment]) -> HeldTargets:
    """러너의 보유 KR 종목코드(수집 대상) = :func:`read_runner_interest` 의 KR 보유 부분. 절대 raise 하지 않는다."""
    return read_runner_interest(deployments, "KR").held_targets()


def collect_status_rows(
    symbols: Sequence[str], lookup: StatusLookup
) -> list[dict[str, Any]]:
    """종목별 KIS 상태 1콜 — 실패는 ``FAILED`` 행(조회 실패를 '지정 없음'으로 적지 않는다)."""
    rows: list[dict[str, Any]] = []
    for symbol in symbols:
        try:
            status = lookup(symbol)
        except Exception as exc:      # per-symbol fail-soft(provider 계약과 동형)
            rows.append({"symbol": symbol, "status": "FAILED", "error": type(exc).__name__})
            continue
        if status is None:
            rows.append({"symbol": symbol, "status": "FAILED", "error": "상태 응답 없음"})
            continue
        rows.append({
            "symbol": symbol,
            "status": "OBSERVED",
            "block_reasons": [str(reason) for reason in (getattr(status, "block_reasons", ()) or ())],
        })
    return rows


def refresh_holding_events(
    settings: Any,
    state_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    targets: HeldTargets | None = None,
    status_lookup: StatusLookup | None = None,
) -> dict[str, Any]:
    """보유 KR 종목의 KIS 종목상태를 ``data/state/kr_holding_status.v1.json`` 에 1건 영속.

    ``targets`` = :func:`read_held_kr_symbols` 결과(없으면 ``NOT_CONFIGURED``). 대상이 없으면 KIS
    클라이언트를 만들지 않고 ``lookup.status = NOT_ATTEMPTED`` + 사유로 남긴다. ``status_lookup``
    미주입이면 KIS 상태 provider 를 조립 시도하고, 자격증명·인증 실패는 ``UNAVAILABLE`` 이다.
    """
    root = Path(state_dir) if state_dir is not None else resolve_state_dir(settings)
    moment = now or datetime.now(UTC)
    targets = targets or NOT_CONFIGURED
    symbols = list(targets.symbols[:MAX_STATUS_SYMBOLS])
    rows: list[dict[str, Any]] = []
    if not symbols:
        lookup_block = {
            "status": "NOT_ATTEMPTED",
            "blank_reason": (
                "수집 시점에 보유 KR 종목 없음"
                if targets.status in ("OK", "PARTIAL")
                else f"수집 대상 판독 안 됨 — {targets.blank_reason}"
            ),
        }
    else:
        lookup = status_lookup if status_lookup is not None else _build_status_lookup(settings)
        if lookup is None:
            lookup_block = {
                "status": "UNAVAILABLE",
                "blank_reason": "KIS 상태 조회 클라이언트가 없어 판독하지 않음(자격증명·인증)",
            }
        else:
            rows = collect_status_rows(symbols, lookup)
            lookup_block = {"status": "OK", "blank_reason": None}
    document = {
        "schema": KR_HOLDING_STATUS_SCHEMA,
        "kst_date": market_trading_date("KR", moment),
        "fetched_at_utc": moment.astimezone(UTC).isoformat(),
        "source": "KIS inquire-price (KisStockStatusProvider)",
        "targets": {
            **targets.to_dict(),
            "truncated": max(0, len(targets.symbols) - MAX_STATUS_SYMBOLS),
        },
        "lookup": lookup_block,
        "rows": rows,
    }
    write_json(root / KR_HOLDING_STATUS_FILENAME, document)
    return {
        "status": "OK",
        "targets": targets.status,
        "lookup": lookup_block["status"],
        "row_count": len(rows),
        "failed": sum(1 for row in rows if row["status"] != "OBSERVED"),
    }


def _build_status_lookup(settings: Any) -> StatusLookup | None:
    """KIS 종목상태 provider 조립(자격증명·인증 실패 = None → ``UNAVAILABLE``)."""
    try:
        from stockbot.markets.kr.sources.desk_collectors import build_status_provider

        provider = build_status_provider(settings)
    except Exception as exc:      # 자격증명 부재·인증 실패·import 경계 사고 전부 UNAVAILABLE
        log.info("holding_events_status_provider_unavailable", extra={"error": type(exc).__name__})
        return None
    return None if provider is None else provider.get_status


__all__ = [
    "INTEREST_NOT_CONFIGURED",
    "KR_HOLDING_STATUS_FILENAME",
    "KR_HOLDING_STATUS_SCHEMA",
    "MAX_STATUS_SYMBOLS",
    "NOT_CONFIGURED",
    "HeldTargets",
    "RunnerInterest",
    "collect_status_rows",
    "read_held_kr_symbols",
    "read_runner_interest",
    "refresh_holding_events",
]
