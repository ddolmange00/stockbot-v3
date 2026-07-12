"""US shadow 매매 러너 v1 (U4) — 후보 로드 → 시나리오 등록 → tick 폴링 (실주문 0).

Usage:
    .venv/bin/python -m us_trade.infra.us_shadow_runner --once          # tick 1회
    .venv/bin/python -m us_trade.infra.us_shadow_runner --loop         # 정규장 폴링 루프

env(us_scan_runner 동형 해석·전부 운용 파라미터·shadow 조정 대상):
  US_SHADOW_EQUITY_USD        default 100000  (shadow 장부 자본)
  US_SHADOW_RISK_PCT          default 0.5     (1R 예산 % — shared SizingParams 문헌 prior 동일)
  US_SHADOW_MAX_POSITION_PCT  default 20.0
  US_SHADOW_MAX_SCENARIOS     default 10      (동시 계획 상한 — 후보 랭킹 순)
  US_SHADOW_POLL_SEC          default 10.0    (--loop 폴링 주기)

거동: 최신 US 후보 파일(candidate.v1)을 파싱해 시드 매칭 시나리오를 등록(심볼당 1계획·D-day 유효)
→ tick 마다 활성 심볼(현재가 필요한 pending+open)만 KIS 현재가 폴링(rate 페이싱 = client limiter)
→ fill/manage 평가 → book atomic 영속 + TradeEvent 원장. **진입 fill 은 REGULAR 세션에서만**
평가(관측가가 정규장 가격일 때만 limit touch 의미 — 시간외 = 관측만·전역 research §12 v1 권고),
청산 평가는 세션 무관(EXIT-always 불변식 KR 동형·단 shadow 라 가격 관측이 있을 때만).
"""
from __future__ import annotations

import logging
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import UsSessionPhase
from trade.shared.utils.atomic_json import read_json_or_none
from trade.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from trade.shared.utils.time_utils import market_trading_date, utc_now_iso

from us_trade.entry.us_scenario import UsShadowSizing, build_us_scenarios
from us_trade.infra.us_scan_runner import env_float, env_int, resolve_env_file
from us_trade.manage.us_shadow_book import UsShadowBook
from us_trade.manage.us_trade_journal import UsTradeJournalWriter, us_counterfactual_dir
from us_trade.observe.providers.kis_us_quote_feed import build_us_quote_client, fetch_us_quote
from us_trade.observe.us_market_clock import us_phase
from us_trade.paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR

logger = logging.getLogger(__name__)

US_SHADOW_BOOK_FILENAME = "us_shadow_book.json"


def _latest_candidate_file(candidates_dir: Path) -> Path | None:
    try:
        files = sorted(
            (p for p in candidates_dir.glob("US_*.json") if p.is_file()),
            key=lambda p: p.stat().st_mtime,
            reverse=True,
        )
    except OSError:
        return None
    return files[0] if files else None


def _sessions_held_factory(calendar: UsTradingCalendar):
    from datetime import date as _date

    def _held(entry_yyyy_mm_dd: str, today_yyyy_mm_dd: str) -> int:
        try:
            d0 = _date.fromisoformat(entry_yyyy_mm_dd)
            d1 = _date.fromisoformat(today_yyyy_mm_dd)
        except ValueError:
            return 0
        if d1 <= d0:
            return 0
        return max(0, len(calendar.trading_days_between(d0, d1)) - 1)  # 진입일 제외 완료 세션 수

    return _held


def run_tick(
    client,
    calendar: UsTradingCalendar,
    book: UsShadowBook,
    settings: Settings,
    *,
    now: datetime,
) -> dict:
    """1 tick: (필요 시) 시나리오 등록 → 만료 reap → 활성 심볼 폴링 → fill/manage → persist."""
    trading_date = market_trading_date("US", now)
    phase = us_phase(now, calendar)
    now_iso = utc_now_iso()
    summary: dict = {"trading_date": trading_date, "phase": str(phase),
                     "registered": 0, "fills": [], "exits": [], "reaped": []}

    # D-day 만료 pending 정리(전 세션 계획은 재무장하지 않음 — 후보 파일 expiry 계약 동형)
    summary["reaped"].extend(book.reap_expired_pending(trading_date))

    # 시나리오 등록 — 오늘 거래일 후보 파일이 있을 때만(과거 파일로 오늘 계획 금지·look-ahead 아님:
    # 후보는 완료봉 기반 사전 계획이라 당일 장중 등록이 정당)
    observe_root = Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
    latest = _latest_candidate_file(observe_root / "candidates")
    if latest is not None:
        try:
            doc = read_json_or_none(latest)
            cf = parse_candidate_file(doc) if isinstance(doc, dict) else None
        except (OSError, ValueError) as exc:
            logger.warning("us_shadow: 후보 파일 파싱 실패 — 등록 skip: %s", exc)
            cf = None
        if cf is not None and cf.trading_date == trading_date:
            equity = env_float(settings, "US_SHADOW_EQUITY_USD", 100_000.0)
            sizing = UsShadowSizing(
                equity_usd=equity,
                risk_per_trade_pct=env_float(settings, "US_SHADOW_RISK_PCT", 0.5),
                max_position_pct=env_float(settings, "US_SHADOW_MAX_POSITION_PCT", 20.0),
            )
            scenarios, gaps = build_us_scenarios(
                list(cf.candidates),
                sizing=sizing,
                trading_date=trading_date,
                now_iso=now_iso,
                max_scenarios=env_int(settings, "US_SHADOW_MAX_SCENARIOS", 10),
            )
            # 포트폴리오 거버너(검수 F1): plan 간 합산 노출/리스크 상한 — 무제한 등록이
            # 실자본 전환 시 과베팅 경로이고 shadow 장부도 fundable 하지 않게 만든다.
            # 기본 = 무차입(gross 100%) + 총 at-risk 2%(0.5%/plan x 동시 4개 상당) — 운용
            # 파라미터(안전 경계이지 알파 아님)·shadow 조정 대상.
            summary["registered"] = book.register_scenarios(
                scenarios,
                max_gross_notional_usd=equity
                * env_float(settings, "US_SHADOW_MAX_GROSS_PCT", 100.0) / 100.0,
                max_aggregate_risk_usd=equity
                * env_float(settings, "US_SHADOW_MAX_OPEN_RISK_PCT", 2.0) / 100.0,
            )
            summary["scenario_gaps"] = {g.reason: sum(1 for x in gaps if x.reason == g.reason)
                                        for g in gaps}

    # stale 포지션 강제청산(검수 F4): N 세션 무시세(거래정지/상폐) = 마지막 실측가 청산·태깅 —
    # 패자가 장부에서 조용히 증발하는 생존편향 sink 차단.
    held_fn = _sessions_held_factory(calendar)
    stale_closed = book.force_close_stale(
        current_trading_date=trading_date,
        sessions_since_fn=held_fn,
        max_stale_sessions=env_int(settings, "US_SHADOW_STALE_SESSIONS", 3),
        now_iso=now_iso,
    )
    summary["exits"].extend(f"{s} stale_forced" for s in stale_closed)

    # 활성 심볼 폴링 — 진입 fill 은 REGULAR 세션만(fills_enabled — 검수 S2), 청산 평가는 항상.
    fills_enabled = phase is UsSessionPhase.REGULAR
    active = sorted({p.symbol for p in book.pending} | set(book.positions))
    for symbol in active:
        if not fills_enabled and symbol not in book.positions:
            continue  # pending-only 심볼은 시간외 폴링 자체가 무의미(콜 절약) — 정합성은 플래그가 보장
        quote = fetch_us_quote(client, symbol)
        if quote is None:
            continue
        report = book.on_quote(
            symbol, quote.last,
            now_iso=now_iso, trading_date=trading_date,
            sessions_held_fn=held_fn, excd=quote.excd,
            fills_enabled=fills_enabled,
        )
        summary["fills"].extend(report.fills)
        summary["exits"].extend(report.exits)
        summary["reaped"].extend(report.reaped)
    book.persist()
    return summary


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    loop = "--loop" in args
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    settings = load_env(resolve_env_file())
    TraderEnvGuard.check(settings)
    client = build_us_quote_client(settings)
    calendar = UsTradingCalendar()

    state_root = Path(settings.get("US_DATA_STATE_DIR", US_DATA_STATE_DIR) or US_DATA_STATE_DIR)
    state_root.mkdir(parents=True, exist_ok=True)
    now = datetime.now(tz=UTC)
    journal = UsTradeJournalWriter(
        us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")),
        session_date=market_trading_date("US", now),
    )
    book = UsShadowBook(state_root / US_SHADOW_BOOK_FILENAME, emit=journal.emit)

    poll_sec = env_float(settings, "US_SHADOW_POLL_SEC", 10.0)
    while True:
        summary = run_tick(client, calendar, book, settings, now=datetime.now(tz=UTC))
        print(
            f"[us-shadow] {summary['trading_date']} phase={summary['phase']} "
            f"registered={summary['registered']} pending={len(book.pending)} "
            f"open={len(book.positions)} fills={summary['fills']} exits={summary['exits']} "
            f"reaped={summary['reaped']} net_total=${book.realized_net_usd_total:,.2f}"
        )
        if not loop:
            return 0
        time.sleep(poll_sec)


if __name__ == "__main__":
    sys.exit(main())
