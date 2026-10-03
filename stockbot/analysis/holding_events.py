"""STR-9/STR-10 — 보유 종목 이벤트 캘린더 producer(일 1회 · 표시·회고 입력 전용).

`STRATEGY.md` §7-2·§12·§13 이 요구하는 것은 "보유 종목에 **언제 무슨 일이 예정돼 있나**"를 매일
같은 자리에 적어두는 것이다. 주간 회고(§13 "다음 주 계획 — 이벤트 캘린더")와 ACCUMULATE 재평가
강제 의제(§7-2)가 이 파일을 읽는다.

축과 소스(있는 것만 적고 없는 것은 ``absent`` 로 남긴다 — 원칙 A):

| 축 | 소스 | 상태 |
|---|---|---|
| 관리종목 지정 | KIS ``inquire-price`` 상태 필드(``KisStockStatusProvider``) | LIVE |
| 거래정지 | 〃 (같은 1콜에서 같이 나온다) | LIVE |
| 실적 발표일 | ``kr_earnings_calendar.json``(DART 패턴 역산 L3 · 법정기한 L4) | LIVE(추정 라벨 보존) |
| ACCUMULATE 재평가 | 포트폴리오 목표 원장 + ``accumulate_review_schedule``(§7-2 90일/12개월) | LIVE |
| **배당락** | **없음** — 이 저장소에 KR 배당 기준일·배당락일 provider 가 0 건이다 | **ABSENT** |

배당락 축을 "0건"이나 "이벤트 없음"으로 적지 않는다: 그렇게 적으면 소비자가 "배당락이 없다"로
읽는다. ``absent`` + 사유로 남기고 소스 배선은 `PLAN.md` DAT 후보로 보고한다.

**trade-inert**: 이 파일의 어떤 값도 진입·사이징·청산 판정에 들어가지 않는다. 산출 실패는 사유를
남기고 no-op 이다(표면 export·매매 틱 무차단).
"""
from __future__ import annotations

import json
from collections.abc import Callable, Iterable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.markets.kr.gates.stock_status import StockStatus
from stockbot.shared.contracts.legacy_holdings import (
    accumulate_review_schedule,
    held_and_target_symbols,
    ledger_files_as_of,
)
from stockbot.shared.paths import (
    DATA_LEDGER_DIR,
    holding_events_path,
    resolve_state_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

log = get_logger(__name__)

HOLDING_EVENTS_SCHEMA = "holding_events.v1"

#: 축 이름 = 소비자(주간 회고·표면)가 쓰는 키. 새 축을 넣으면 여기에 먼저 등록한다.
AXIS_EX_DIVIDEND = "ex_dividend"
AXIS_MANAGEMENT = "management_designation"
AXIS_TRADING_HALT = "trading_halt"
AXIS_EARNINGS = "earnings"
AXIS_ACCUMULATE_REVIEW = "accumulate_review"
HOLDING_EVENT_AXES = (
    AXIS_EX_DIVIDEND,
    AXIS_MANAGEMENT,
    AXIS_TRADING_HALT,
    AXIS_EARNINGS,
    AXIS_ACCUMULATE_REVIEW,
)

#: 배당락 축의 부재 사유. 문구를 바꾸려면 provider 를 먼저 배선한다.
EX_DIVIDEND_ABSENT_REASON = (
    "KR 배당 기준일·배당락일 provider 가 배선돼 있지 않습니다(DAT 후보). "
    "'이벤트 없음'이 아니라 '소스 없음'입니다."
)
#: 한 번에 상태를 조회할 보유 종목 상한(KIS 1종목=1콜). 보유·목표 집합이 이보다 커지면 앞에서
#: 자른다 — 우선순위는 호출자가 준 순서(보유 → 목표)다.
MAX_STATUS_SYMBOLS = 40

StatusLookup = Callable[[str], StockStatus | None]


def _kr_symbol(symbol: object) -> str | None:
    """KR 6자리 코드만 통과(미장 티커는 이 캘린더의 소스가 전부 KR 전용이라 섞지 않는다)."""
    if isinstance(symbol, str) and len(symbol) == 6 and symbol.isdigit():
        return symbol
    return None


def _earnings_rows(state_dir: str | Path, symbols: Iterable[str]) -> tuple[list[dict], str, str | None]:
    """실적 캘린더 캐시에서 보유 종목 행만 투영(재계산 0 · 추정 라벨 그대로)."""
    from stockbot.markets.kr.sources.kr_earnings_calendar import (
        KR_EARNINGS_CALENDAR_FILENAME,
    )

    wanted = set(symbols)
    cached = read_json_or_none(Path(state_dir) / KR_EARNINGS_CALENDAR_FILENAME)
    if not isinstance(cached, dict):
        return [], "MISSING", "실적 캘린더 캐시가 아직 없습니다(장전 갱신 전 첫 기동)."
    rows = [
        {
            "symbol": row.get("symbol"),
            "date": row.get("date"),
            "basis": row.get("basis"),
            "estimated": row.get("estimated"),
            "n_samples": row.get("n_samples"),
            "deadline": row.get("deadline"),
        }
        for row in (cached.get("rows") or [])
        if isinstance(row, dict) and row.get("symbol") in wanted
    ]
    rows.sort(key=lambda row: (str(row.get("date") or ""), str(row.get("symbol") or "")))
    return rows, "LIVE", None


#: 상태 조회 실패율이 이 값 이상이면 축을 ``DEGRADED`` 로 내린다. 절반이 안 읽힌 판독을 LIVE 로
#: 적으면 "관리종목 0건"이 조회 실패인지 진짜 0건인지 구분되지 않는다(원칙 D).
STATUS_DEGRADED_FAILURE_RATE = 0.5


def _status_rows(
    symbols: Iterable[str], lookup: StatusLookup | None
) -> tuple[list[dict], list[dict], str, str | None, dict[str, int]]:
    """(관리종목 행, 거래정지 행, 상태, 사유, 조회 집계). lookup 부재 = 두 축 ``UNAVAILABLE``.

    상태 축(4단): ``UNAVAILABLE``(lookup 없음·전수 실패) · ``DEGRADED``(실패율 >=
    :data:`STATUS_DEGRADED_FAILURE_RATE`) · ``EMPTY``(조회 대상 0종목) · ``LIVE``.
    집계(``attempted``/``failed``)는 payload 에 그대로 실린다 — 소비자가 "0건"의 근거를 본다.
    """
    if lookup is None:
        return (
            [], [], "UNAVAILABLE",
            "KIS 상태 조회 클라이언트가 없어 판독하지 않았습니다.",
            {"attempted": 0, "failed": 0},
        )
    management: list[dict] = []
    halted: list[dict] = []
    attempted = 0
    failed = 0
    for symbol in symbols:
        attempted += 1
        try:
            status = lookup(symbol)
        except Exception:      # per-symbol fail-soft(provider 계약과 동형)
            status = None
        if status is None:
            failed += 1
            continue
        reasons = list(getattr(status, "block_reasons", ()) or ())
        for reason in reasons:
            if "관리종목" in reason:
                management.append({"symbol": symbol, "reason": reason})
            elif "거래정지" in reason:
                halted.append({"symbol": symbol, "reason": reason})
    counts = {"attempted": attempted, "failed": failed}
    if not attempted:
        return [], [], "EMPTY", "상태를 조회할 보유·목표 KR 종목이 없습니다.", counts
    if failed == attempted:
        # 전수 실패를 "이벤트 0"으로 적으면 필터가 죽은 것을 정상으로 위장한다.
        return (
            [], [], "UNAVAILABLE",
            f"상태 조회가 전수 실패했습니다({failed}/{attempted}).",
            counts,
        )
    if failed / attempted >= STATUS_DEGRADED_FAILURE_RATE:
        return (
            management, halted, "DEGRADED",
            f"상태 조회 {attempted}종목 중 {failed}종목이 실패해 아래 목록은 부분 판독입니다.",
            counts,
        )
    return management, halted, "LIVE", None, counts


def build_holding_events(
    *,
    symbols: Iterable[str],
    status_lookup: StatusLookup | None,
    state_dir: str | Path,
    targets: Iterable[Any] = (),
    trading_date: str,
    now_utc: str | None = None,
    holdings_source: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """보유 종목 이벤트 캘린더 1건(순수 조립 — 파일 쓰기는 호출자).

    ``symbols`` 순서 = 우선순위(보유 → 목표). 상태 조회는 :data:`MAX_STATUS_SYMBOLS` 까지만 건다.
    """
    kr_symbols = [s for s in (_kr_symbol(x) for x in symbols) if s is not None]
    deduped: list[str] = []
    for symbol in kr_symbols:
        if symbol not in deduped:
            deduped.append(symbol)
    status_targets = deduped[:MAX_STATUS_SYMBOLS]
    management, halted, status_state, status_reason, status_counts = _status_rows(
        status_targets, status_lookup
    )
    earnings, earnings_state, earnings_reason = _earnings_rows(state_dir, deduped)
    reviews = accumulate_review_schedule(targets, today=trading_date)
    return {
        "schema_version": HOLDING_EVENTS_SCHEMA,
        "trading_date": trading_date,
        "generated_at_utc": now_utc or utc_now_iso(),
        "symbols": deduped,
        # Where the held/target set came from and how old it is (``None`` = not stated).
        "holdings_source": holdings_source,
        "status_symbol_count": len(status_targets),
        "axes": {
            AXIS_EX_DIVIDEND: {
                "status": "ABSENT",
                "blank_reason": EX_DIVIDEND_ABSENT_REASON,
                "rows": [],
            },
            AXIS_MANAGEMENT: {
                "status": status_state,
                "blank_reason": status_reason,
                "rows": management,
                **status_counts,
            },
            AXIS_TRADING_HALT: {
                "status": status_state,
                "blank_reason": status_reason,
                "rows": halted,
                **status_counts,
            },
            AXIS_EARNINGS: {
                "status": earnings_state,
                "blank_reason": earnings_reason,
                "rows": earnings,
            },
            AXIS_ACCUMULATE_REVIEW: {
                "status": "LIVE" if reviews else "EMPTY",
                "blank_reason": (
                    None if reviews else "ACCUMULATE 편입 목표가 없습니다(원장 부재 또는 0건)."
                ),
                "rows": [row.to_dict() for row in reviews],
            },
        },
    }


def earnings_today(events: dict[str, Any], *, trading_date: str) -> list[str]:
    """오늘이 실적 발표(추정) 당일인 보유 종목(STR-10 강제 재평가 대상).

    ``basis == "pattern"`` 만 발화한다 — 법정기한(``statutory``)은 45/90일 폭의 마감일이라
    "오늘 발표"가 아니다(``load_kr_earnings_soon`` 과 같은 규율).
    """
    axis = ((events.get("axes") or {}).get(AXIS_EARNINGS) or {})
    return sorted({
        str(row.get("symbol"))
        for row in (axis.get("rows") or [])
        if isinstance(row, dict)
        and row.get("date") == trading_date
        and row.get("basis") == "pattern"
        and isinstance(row.get("symbol"), str)
    })


def _record_earnings_agenda(
    events: dict[str, Any], *, trading_date: str, ledger_partition_dir: str | Path
) -> int:
    """실적 당일 보유 종목을 회고 의제 원장에 ``earnings_review`` 로 각인(종목·날짜당 1건).

    관리 액션은 바꾸지 않는다(§7-2 "주간 회고가 만료 항목을 강제 의제로") — 기록만이다.

    멱등은 **원장 파일**로 한다: 이 producer 는 export 주기마다 새로 불리므로(매 사이클 새
    ledger 인스턴스) ``ReviewAgendaLedger`` 의 in-memory 에피소드 dedup 만으로는 같은 사건이
    하루에 수백 번 쌓인다.

    대조 키 = ``(kind, trading_date, symbol)`` **JSON 필드**다. 파일 전체를 한 문자열로 이어
    붙여 부분일치로 판정하면 ①다른 종목의 행에 오늘 날짜가 있기만 해도 걸리고 ②지난 분기의
    같은 문장이 오늘 의제를 영영 막는다(둘 다 실사고 축).
    """
    from stockbot.risk.review_agenda import (
        KIND_EARNINGS_REVIEW,
        SOURCE_CALENDAR,
        ReviewAgendaLedger,
        ReviewAgendaRecord,
    )
    from stockbot.shared.paths import review_agenda_log_path
    from stockbot.shared.utils.log_partition import dated_log_partition_paths

    symbols = earnings_today(events, trading_date=trading_date)
    if not symbols:
        return 0
    base = review_agenda_log_path(ledger_partition_dir)
    already: set[tuple[str, str, str]] = set()
    for path in dated_log_partition_paths(base.parent, base.stem):
        try:
            text = path.read_text(encoding="utf-8")
        except OSError:
            continue
        for line in text.splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except ValueError:
                continue      # 손상 라인은 "기록 없음"으로 읽는다(중복이 낫다·누락은 복구 불가)
            if isinstance(row, dict):
                already.add((
                    str(row.get("kind") or ""),
                    str(row.get("trading_date") or ""),
                    str(row.get("symbol") or ""),
                ))
    ledger = ReviewAgendaLedger(ledger_partition_dir)
    recorded = 0
    for symbol in symbols:
        if (KIND_EARNINGS_REVIEW, trading_date, symbol) in already:
            continue
        ledger.record_once(ReviewAgendaRecord(
            kind=KIND_EARNINGS_REVIEW,
            source=SOURCE_CALENDAR,
            value_pct=0.0,
            limit_pct=0.0,
            trading_date=trading_date,
            detail=f"{symbol} 실적 발표(추정) 당일 — 보유 논지 재평가 의제",
            symbol=symbol,
        ))
        # 같은 kind 는 에피소드 dedup 이 두 번째 종목을 막으므로 매 종목마다 놓아준다
        # (이 축은 "한도 breach 에피소드"가 아니라 종목별 사건이다).
        ledger.clear(KIND_EARNINGS_REVIEW)
        recorded += 1
    return recorded


def refresh_holding_events(
    settings: Any,
    state_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    ledger_partition_dir: str | Path | None = None,
    status_lookup: StatusLookup | None = None,
) -> dict[str, Any]:
    """보유 종목 이벤트 캘린더를 ``data/state/holding_events.v1.json`` 에 1건 영속.

    ``ledger_partition_dir`` 를 주면 실적 당일 보유 종목을 회고 의제 원장에도 각인한다(STR-10).
    ``status_lookup`` 미주입이면 KIS 상태 provider 를 **조립 시도**하고, 자격증명·인증 실패는
    두 상태 축을 ``UNAVAILABLE`` 로 남긴다(없는 것을 정상으로 위장하지 않는다).
    """
    root = Path(state_dir) if state_dir is not None else resolve_state_dir(settings)
    moment = now or datetime.now(UTC)
    trading_date = market_trading_date("KR", moment)
    ledger_dir = Path(
        settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
    ) if hasattr(settings, "get") else Path(DATA_LEDGER_DIR)
    mode = "counterfactual"
    symbols, targets = _holdings_and_targets(ledger_dir=ledger_dir, mode=mode)
    if status_lookup is None:
        status_lookup = _build_status_lookup(settings)
    events = build_holding_events(
        symbols=symbols,
        status_lookup=status_lookup,
        state_dir=root,
        targets=targets,
        trading_date=trading_date,
        now_utc=moment.astimezone(UTC).isoformat(),
        holdings_source={
            "kind": "LEGACY_COUNTERFACTUAL_LEDGER",
            # The retired Python runner's ledgers: nothing updates them after the Rust cutover,
            # so their age is part of the fact (a Rust holdings reader is not wired here).
            "ledger_files_as_of": ledger_files_as_of(mode=mode, ledger_dir=ledger_dir),
        },
    )
    write_json(holding_events_path(root), events)
    agenda = 0
    if ledger_partition_dir is not None:
        try:
            agenda = _record_earnings_agenda(
                events, trading_date=trading_date, ledger_partition_dir=ledger_partition_dir,
            )
        except Exception as exc:      # 의제 기록 실패가 캘린더 산출을 되돌리지 않는다
            log.warning("holding_events_agenda_failed", extra={"error": repr(exc)[:200]})
    return {
        "status": "OK",
        "row_count": len(events.get("symbols") or []),
        "earnings_agenda": agenda,
        "trading_date": trading_date,
    }


def _holdings_and_targets(
    *, ledger_dir: str | Path, mode: str
) -> tuple[tuple[str, ...], tuple[Any, ...]]:
    """보유(shadow+core) · 목표 종목과 목표 계약 행. 판독 실패는 빈 값(never raises)."""
    from stockbot.shared.contracts.portfolio_ledger import load_target_set

    symbols = held_and_target_symbols(mode=mode, ledger_dir=ledger_dir)
    targets: tuple[Any, ...] = ()
    try:
        read = load_target_set(mode=mode, ledger_dir=ledger_dir)
        if read.target_set is not None:
            targets = tuple(read.target_set.targets)
    except Exception as exc:
        log.debug("holding_events_targets_failed", extra={"error": repr(exc)[:160]})
    return symbols, targets


def _build_status_lookup(settings: Any) -> StatusLookup | None:
    """KIS 종목상태 provider 조립(자격증명·인증 실패 = None → 두 축 UNAVAILABLE)."""
    try:
        from stockbot.markets.kr.sources.desk_collectors import build_status_provider

        provider = build_status_provider(settings)
    except Exception as exc:      # 자격증명 부재·인증 실패·import 경계 사고 전부 UNAVAILABLE
        log.info("holding_events_status_provider_unavailable", extra={"error": type(exc).__name__})
        return None
    return None if provider is None else provider.get_status


__all__ = [
    "AXIS_ACCUMULATE_REVIEW",
    "AXIS_EARNINGS",
    "AXIS_EX_DIVIDEND",
    "AXIS_MANAGEMENT",
    "AXIS_TRADING_HALT",
    "EX_DIVIDEND_ABSENT_REASON",
    "HOLDING_EVENTS_SCHEMA",
    "HOLDING_EVENT_AXES",
    "MAX_STATUS_SYMBOLS",
    "STATUS_DEGRADED_FAILURE_RATE",
    "build_holding_events",
    "earnings_today",
    "refresh_holding_events",
]
