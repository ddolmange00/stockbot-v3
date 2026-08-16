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
import threading
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, date, datetime
from pathlib import Path

from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.contracts.shadow_comparison import ShadowComparisonArm
from trade.shared.contracts.watchlist import (
    WATCHLIST_ACTION_MONITOR,
    WATCHLIST_ACTION_SETUP_WAIT,
)
from trade.shared.paths import DATA_OBSERVE_DIR, shadow_comparison_book_dir, watchlist_path
from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.us_session import UsSessionPhase
from trade.shared.utils.atomic_json import read_json_or_none
from trade.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from trade.shared.utils.time_utils import market_trading_date
from trade.shared.watchlist import (
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    add_registration,
    is_persistent_watchlist_record,
    prune,
    remove_registration,
    set_action_state,
)

from us_trade.entry.us_scenario import UsShadowSizing, build_us_scenarios
from us_trade.infra.us_scan_runner import env_float, env_int, resolve_env_file
from us_trade.infra.us_shadow_approval import (
    UsAnalysisIdentity,
    UsShadowApprovalError,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
    UsShadowComparisonGate,
    load_us_analysis_identity,
)
from us_trade.manage.us_shadow_book import UsPendingLeg, UsShadowBook
from us_trade.manage.us_trade_journal import UsTradeJournalWriter, us_counterfactual_dir
from us_trade.observe.providers.kis_us_quote_feed import build_us_quote_client, fetch_us_quote
from us_trade.observe.us_market_clock import us_phase
from us_trade.paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
from us_trade.strategy.us_catalog import match_seed

logger = logging.getLogger(__name__)

US_SHADOW_BOOK_FILENAME = "us_shadow_book.json"
US_WATCHLIST_STALE_DAYS = 5
US_WATCHLIST_RETENTION_DAYS = 30


@dataclass(frozen=True)
class UsShadowComparisonRuntime:
    arm: ShadowComparisonArm
    book: UsShadowBook
    approval_gate: UsShadowComparisonGate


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


def _curate_scenario_watchlist(
    book: UsShadowBook,
    *,
    expired_unfilled: list[UsPendingLeg],
    invalidated_symbols: set[str],
    trading_date: str,
) -> dict[str, int]:
    """시나리오 결과를 US 관심종목 수명주기에 반영한다(주문 경로 영향 0).

    * 스캔 후보라는 이유만으로는 등록하지 않는다.
    * 실제 시나리오가 등록됐지만 한 leg도 체결되지 않은 채 D-day가 끝난 종목만 좋은 자리 대기로
      승격한다.
    * 다음 시나리오가 살아 있으면 자격 확인일을 갱신하고, 구조 손절 관통으로 무효화되면 자동
      전술 감시만 제거한다. 수동/코어 분류는 보존한다.
    """
    store = WatchlistCurationStore(watchlist_path(book.path.parent))
    base_date = date.fromisoformat(trading_date)
    promoted = removed = 0
    try:
        with CURATION_WRITE_LOCK:
            records = store.load()
            initial_records = records
            first_leg_by_symbol: dict[str, UsPendingLeg] = {}
            for leg in expired_unfilled:
                current = first_leg_by_symbol.get(leg.symbol)
                if current is None or leg.leg_index < current.leg_index:
                    first_leg_by_symbol[leg.symbol] = leg

            for symbol, leg in first_leg_by_symbol.items():
                before = records.get(symbol)
                reason = f"scenario_unfilled:{leg.strategy_id}"
                records = add_registration(
                    records,
                    symbol,
                    "auto",
                    reason,
                    on_date=trading_date,
                    capture_price=leg.price,
                    scan_strategy=leg.strategy_id,
                    action_state=WATCHLIST_ACTION_SETUP_WAIT,
                )
                if before is None or not before.active:
                    promoted += 1

            # 이미 선별된 전술 감시만 새 유효 시나리오로 touch한다. 신규 스캔 후보를 이 경로에서
            # 등록하면 다시 전량 편입으로 회귀하므로 records에 없는 심볼은 건너뛴다.
            active_scenario_symbols = {
                leg.symbol for leg in book.pending if leg.symbol not in book.positions
            }
            for symbol in active_scenario_symbols:
                record = records.get(symbol)
                if (
                    record is None
                    or not record.active
                    or record.registration_source != "auto"
                    or record.action_state != WATCHLIST_ACTION_SETUP_WAIT
                ):
                    continue
                records = add_registration(
                    records,
                    symbol,
                    "auto",
                    record.registration_reason,
                    on_date=trading_date,
                )

            for symbol in invalidated_symbols:
                record = records.get(symbol)
                if (
                    record is None
                    or not record.active
                    or record.action_state != WATCHLIST_ACTION_SETUP_WAIT
                ):
                    continue
                if (
                    record.registration_source != "auto"
                    or is_persistent_watchlist_record(record)
                ):
                    records = set_action_state(
                        records, symbol, WATCHLIST_ACTION_MONITOR
                    )
                    continue
                records = remove_registration(
                    records,
                    symbol,
                    "scenario_invalidated:plan_stop",
                    on_date=trading_date,
                )
                removed += 1

            for symbol, record in list(records.items()):
                if (
                    not record.active
                    or record.registration_source != "auto"
                    or record.action_state != WATCHLIST_ACTION_SETUP_WAIT
                    or is_persistent_watchlist_record(record)
                ):
                    continue
                stale_days = (base_date - date.fromisoformat(record.last_seen)).days
                if stale_days >= US_WATCHLIST_STALE_DAYS:
                    records = remove_registration(
                        records,
                        symbol,
                        f"stale:{stale_days}d",
                        on_date=trading_date,
                    )
                    removed += 1

            records = prune(
                records, US_WATCHLIST_RETENTION_DAYS, on_date=trading_date,
            )
            if records != initial_records:
                store.save(records)
    except Exception as exc:
        logger.warning("us_shadow: 관심종목 큐레이션 실패 — 매매 tick은 유지: %s", exc)
        return {"promoted": 0, "removed": 0, "failed": 1}
    return {"promoted": promoted, "removed": removed, "failed": 0}


def _approved_candidates(
    eligible: list[tuple[object, UsShadowApprovalIdentity]],
    *,
    gate: object,
    now: datetime,
) -> tuple[list[object], dict[str, dict[str, object]], Counter[str]]:
    approved: list[object] = []
    lineage: dict[str, dict[str, object]] = {}
    reasons: Counter[str] = Counter()
    for candidate, identity in eligible:
        reason = gate.authorize(identity, now=now)
        if reason is not None:
            reasons[reason] += 1
            continue
        selection = gate.selection_lineage(identity, now=now)
        if selection is None:
            reasons["us_approval_lineage_missing"] += 1
            continue
        approved.append(candidate)
        lineage[identity.symbol] = selection
    return approved, lineage, reasons


def run_tick(
    client,
    calendar: UsTradingCalendar,
    book: UsShadowBook,
    settings: Settings,
    *,
    now: datetime,
    approval_gate: UsShadowApprovalGate | None = None,
    analysis_identity_loader: Callable[
        [str | Path, str], UsAnalysisIdentity | None
    ] = load_us_analysis_identity,
    comparison_runtimes: tuple[UsShadowComparisonRuntime, ...] = (),
) -> dict:
    """1 tick: (필요 시) 시나리오 등록 → 만료 reap → 활성 심볼 폴링 → fill/manage → persist."""
    trading_date = market_trading_date("US", now)
    phase = us_phase(now, calendar)
    now_iso = now.astimezone(UTC).isoformat()
    summary: dict = {"trading_date": trading_date, "phase": str(phase),
                     "registered": 0, "fills": [], "exits": [], "reaped": [],
                     "approval_gaps": {}, "comparison": {},
                     "watchlist": {"promoted": 0, "removed": 0, "failed": 0}}

    # D-day 만료 pending 정리(전 세션 계획은 재무장하지 않음 — 후보 파일 expiry 계약 동형)
    expired_unfilled = [
        leg for leg in book.pending
        if leg.trading_date != trading_date and leg.symbol not in book.positions
    ]
    summary["reaped"].extend(book.reap_expired_pending(trading_date))
    for runtime in comparison_runtimes:
        summary["comparison"][runtime.arm.value] = {
            "registered": 0, "fills": [], "exits": [], "reaped": [],
            "approval_gaps": {}, "failed": 0,
        }
        try:
            summary["comparison"][runtime.arm.value]["reaped"].extend(
                runtime.book.reap_expired_pending(trading_date)
            )
        except Exception as exc:
            summary["comparison"][runtime.arm.value]["failed"] += 1
            logger.warning("us_shadow comparison reap failed arm=%s: %s", runtime.arm, exc)

    # 시나리오 등록 — 오늘 거래일 후보 파일이 있을 때만(과거 파일로 오늘 계획 금지·look-ahead 아님:
    # 후보는 완료봉 기반 사전 계획이라 당일 장중 등록이 정당)
    observe_root = Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
    analysis_root = Path(
        settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR) or DATA_OBSERVE_DIR
    )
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
            gate = approval_gate or UsShadowApprovalGate(book.path.parent)
            eligible: list[tuple[object, UsShadowApprovalIdentity]] = []
            identity_reasons: Counter[str] = Counter()
            for candidate in cf.candidates:
                seed = match_seed(candidate.candidate_types)
                if seed is None:
                    identity_reasons["observation_only_or_no_shadow_seed"] += 1
                    continue
                analysis = analysis_identity_loader(analysis_root, candidate.symbol)
                if analysis is None:
                    identity_reasons["exact_us_analysis_missing"] += 1
                    continue
                try:
                    identity = UsShadowApprovalIdentity.from_facts(
                        candidate,
                        seed,
                        analysis,
                        sizing,
                        trading_date=trading_date,
                        valid_until=cf.expires_at,
                    )
                except UsShadowApprovalError:
                    identity_reasons["us_approval_identity_invalid"] += 1
                    continue
                eligible.append((candidate, identity))
            approved_candidates, approval_lineage_by_symbol, approval_reasons = (
                _approved_candidates(eligible, gate=gate, now=now)
            )
            approval_reasons.update(identity_reasons)
            summary["approval_gaps"] = dict(sorted(approval_reasons.items()))
            scenarios, gaps = build_us_scenarios(
                approved_candidates,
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
                approval_lineage_by_symbol=approval_lineage_by_symbol,
            )
            summary["scenario_gaps"] = {g.reason: sum(1 for x in gaps if x.reason == g.reason)
                                        for g in gaps}

            for runtime in comparison_runtimes:
                arm_summary = summary["comparison"][runtime.arm.value]
                try:
                    arm_candidates, arm_lineage, arm_reasons = _approved_candidates(
                        eligible, gate=runtime.approval_gate, now=now,
                    )
                    arm_reasons.update(identity_reasons)
                    arm_summary["approval_gaps"] = dict(sorted(arm_reasons.items()))
                    arm_scenarios, arm_gaps = build_us_scenarios(
                        arm_candidates,
                        sizing=sizing,
                        trading_date=trading_date,
                        now_iso=now_iso,
                        max_scenarios=env_int(settings, "US_SHADOW_MAX_SCENARIOS", 10),
                    )
                    arm_summary["registered"] = runtime.book.register_scenarios(
                        arm_scenarios,
                        max_gross_notional_usd=equity
                        * env_float(settings, "US_SHADOW_MAX_GROSS_PCT", 100.0) / 100.0,
                        max_aggregate_risk_usd=equity
                        * env_float(settings, "US_SHADOW_MAX_OPEN_RISK_PCT", 2.0) / 100.0,
                        approval_lineage_by_symbol=arm_lineage,
                    )
                    arm_summary["scenario_gaps"] = {
                        gap.reason: sum(1 for item in arm_gaps if item.reason == gap.reason)
                        for gap in arm_gaps
                    }
                except Exception as exc:
                    arm_summary["failed"] += 1
                    logger.warning(
                        "us_shadow comparison registration failed arm=%s: %s",
                        runtime.arm, exc,
                    )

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
    for runtime in comparison_runtimes:
        arm_summary = summary["comparison"][runtime.arm.value]
        try:
            closed = runtime.book.force_close_stale(
                current_trading_date=trading_date,
                sessions_since_fn=held_fn,
                max_stale_sessions=env_int(settings, "US_SHADOW_STALE_SESSIONS", 3),
                now_iso=now_iso,
            )
            arm_summary["exits"].extend(f"{symbol} stale_forced" for symbol in closed)
        except Exception as exc:
            arm_summary["failed"] += 1
            logger.warning("us_shadow comparison stale-close failed arm=%s: %s", runtime.arm, exc)

    # 활성 심볼 폴링 — 진입 fill 은 REGULAR 세션만(fills_enabled — 검수 S2), 청산 평가는 항상.
    fills_enabled = phase is UsSessionPhase.REGULAR
    active_by_book: dict[str, set[str]] = {
        "LLM_SELECTED": {p.symbol for p in book.pending} | set(book.positions),
        **{
            runtime.arm.value: {p.symbol for p in runtime.book.pending}
            | set(runtime.book.positions)
            for runtime in comparison_runtimes
        },
    }
    active = sorted(set().union(*active_by_book.values())) if active_by_book else []
    invalidated_symbols: set[str] = set()
    for symbol in active:
        if not fills_enabled and not any(
            symbol in owned_book.positions
            for owned_book in (book, *(runtime.book for runtime in comparison_runtimes))
        ):
            continue
        quote = fetch_us_quote(client, symbol)
        if quote is None:
            continue
        if symbol in active_by_book["LLM_SELECTED"]:
            report = book.on_quote(
                symbol, quote.last,
                now_iso=now_iso, trading_date=trading_date,
                sessions_held_fn=held_fn, excd=quote.excd,
                fills_enabled=fills_enabled,
            )
            summary["fills"].extend(report.fills)
            summary["exits"].extend(report.exits)
            summary["reaped"].extend(report.reaped)
            invalidated_symbols.update(report.invalidated_symbols)
        for runtime in comparison_runtimes:
            if symbol not in active_by_book[runtime.arm.value]:
                continue
            arm_summary = summary["comparison"][runtime.arm.value]
            try:
                report = runtime.book.on_quote(
                    symbol, quote.last,
                    now_iso=now_iso, trading_date=trading_date,
                    sessions_held_fn=held_fn, excd=quote.excd,
                    fills_enabled=fills_enabled,
                )
                arm_summary["fills"].extend(report.fills)
                arm_summary["exits"].extend(report.exits)
                arm_summary["reaped"].extend(report.reaped)
            except Exception as exc:
                arm_summary["failed"] += 1
                logger.warning("us_shadow comparison quote failed arm=%s: %s", runtime.arm, exc)
    summary["watchlist"] = _curate_scenario_watchlist(
        book,
        expired_unfilled=expired_unfilled,
        invalidated_symbols=invalidated_symbols,
        trading_date=trading_date,
    )
    book.persist()
    for runtime in comparison_runtimes:
        try:
            runtime.book.persist()
        except Exception as exc:
            summary["comparison"][runtime.arm.value]["failed"] += 1
            logger.warning("us_shadow comparison persist failed arm=%s: %s", runtime.arm, exc)
    return summary


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    loop = "--loop" in args
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    settings = load_env(resolve_env_file())
    TraderEnvGuard.check(settings)
    return run_loop(settings, stop=threading.Event(), once=not loop)


def run_loop(settings: Settings, *, stop: threading.Event, once: bool = False) -> int:
    """Stop-aware US Shadow runtime used by the unified trade runner and standalone CLI."""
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
    comparison_runtimes = tuple(
        UsShadowComparisonRuntime(
            arm=arm,
            book=UsShadowBook(
                shadow_comparison_book_dir(state_root, arm.value)
                / US_SHADOW_BOOK_FILENAME,
                emit=UsTradeJournalWriter(
                    shadow_comparison_book_dir(
                        us_counterfactual_dir(settings.get("US_DATA_LEDGER_DIR")),
                        arm.value,
                    ),
                    session_date=market_trading_date("US", now),
                ).emit,
            ),
            approval_gate=UsShadowComparisonGate(state_root, arm),
        )
        for arm in ShadowComparisonArm
    )

    poll_sec = env_float(settings, "US_SHADOW_POLL_SEC", 10.0)
    while not stop.is_set():
        summary = run_tick(
            client,
            calendar,
            book,
            settings,
            now=datetime.now(tz=UTC),
            comparison_runtimes=comparison_runtimes,
        )
        print(
            f"[us-shadow] {summary['trading_date']} phase={summary['phase']} "
            f"registered={summary['registered']} pending={len(book.pending)} "
            f"open={len(book.positions)} fills={summary['fills']} exits={summary['exits']} "
            f"reaped={summary['reaped']} net_total=${book.realized_net_usd_total:,.2f}"
        )
        if once:
            return 0
        if stop.wait(poll_sec):
            break
    return 0


if __name__ == "__main__":
    sys.exit(main())
