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

**수집 대상 판독.** 어떤 종목을 KIS 에 물을지만 정한다: 러너 ``runtime.sqlite`` 를 ``mode=ro`` +
``query_only`` 로 열어(쓰기 잠금 없음 · WAL 일관성 유지 · 파일 생성 없음) ``open_positions`` 의 KR 종목
id 만 읽고, 배포의 ``shadow_config.v1`` 로 종목코드에 귀속한다. 화면에 나가는 보유 사실은 Rust 의 세대
검증 판독이며 이 목록이 아니다. 대상 판독 실패는 사유와 함께 파일에 남고, Rust 결합은 수집되지 않은 보유
종목을 "미수집"으로 드러낸다(``지정 없음``으로 둔갑하지 않는다).

**trade-inert**: 어떤 값도 진입·사이징·청산 판정에 들어가지 않는다. 산출 실패는 사유를 남기고 no-op 이다.
"""
from __future__ import annotations

import re
import sqlite3
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime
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


def _held_instruments(db: Path) -> list[str]:
    """``open_positions`` 의 KR 종목 id(가장 오래된 보유 먼저) — 읽기 전용 연결 한 번."""
    if not db.is_file():
        raise FileNotFoundError(db)
    conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=RUNTIME_READ_TIMEOUT_S)
    try:
        conn.execute("PRAGMA query_only = 1")
        rows = conn.execute(
            "SELECT instrument_id, min(opened_at_ns) FROM open_positions WHERE market = 'KR' "
            "GROUP BY instrument_id ORDER BY min(opened_at_ns), instrument_id"
        ).fetchall()
    finally:
        conn.close()
    return [str(row[0]) for row in rows]


def read_held_kr_symbols(deployments: Iterable[Deployment]) -> HeldTargets:
    """러너의 보유 KR 종목코드(수집 대상) — 절대 raise 하지 않는다."""
    from stockbot.analysis.session_brief_inputs import _instrument_markets

    deployments = tuple(deployments)
    if not deployments:
        return NOT_CONFIGURED
    symbols: list[str] = []
    notes: list[str] = []
    sources: list[str] = []
    read_any = False
    for state_dir, configs in deployments:
        db = Path(state_dir) / RUNTIME_DB
        sources.append(str(db))
        try:
            instruments, config_notes = _instrument_markets(tuple(Path(c) for c in configs))
        except Exception as exc:      # 설정 판독 사고도 사유로 남긴다(수집 축 무중단)
            notes.append(f"{db}: 배포 설정을 읽지 못함 — {type(exc).__name__}")
            continue
        notes.extend(config_notes)
        try:
            held = _held_instruments(db)
        except FileNotFoundError:
            notes.append(f"{db} 없음 — 러너가 이 폴더를 연 적 없음")
            continue
        except sqlite3.Error as exc:
            notes.append(f"{db} 를 읽지 못함 — {exc}"[:300])
            continue
        read_any = True
        unmapped = 0
        for instrument_id in held:
            market, symbol = instruments.get(instrument_id, (None, None))
            code = _kr_symbol(symbol) if market == "KR" else None
            if code is None:
                unmapped += 1
            elif code not in symbols:
                symbols.append(code)
        if unmapped:
            notes.append(f"{db}: 배포 설정이 KR 종목코드로 귀속하지 않는 보유 {unmapped}건")
    reason = " · ".join(notes) or None
    if not read_any:
        return HeldTargets("UNREADABLE", (), reason or "러너 보유를 읽지 못함", tuple(sources))
    return HeldTargets("PARTIAL" if notes else "OK", tuple(symbols), reason, tuple(sources))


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
    "KR_HOLDING_STATUS_FILENAME",
    "KR_HOLDING_STATUS_SCHEMA",
    "MAX_STATUS_SYMBOLS",
    "NOT_CONFIGURED",
    "HeldTargets",
    "collect_status_rows",
    "read_held_kr_symbols",
    "refresh_holding_events",
]
