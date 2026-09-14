#!/usr/bin/env python3
"""R7-D5 — 일일 반사실(shadow) 매매 다이제스트 (배치/수동 래퍼·봇-off·읽기 전용).

장 마감 후 RunMode 파티션(기본 counterfactual=shadow)의 ``trade_events`` 원장에서 **당일 청산분**을
집계해 건수·전략별 net-R(+gross 병기)·종목별 복기·거버너 상태 스냅샷을 만든다. 텔레그램이 설정돼
있으면 (BackgroundNotifier·기존 알림 경로 재사용) 발송하고, 미설정(--env-file 미지정 또는 토큰/chat
부재)이면 stdout 으로만 출력한다(env 미설정 시 stdout).

정직(날조 금지): net(commission/STT 차감)은 청산 시 영속된 attribution 에서 직독한다(재계산 금지).
net 완전(``net_available`` True)이면 net 주 기준·gross 병기, 불완전(legacy/mixed)이면 gross
fallback(라벨 명시). 거버너 스냅샷은 dashboard.json(SystemStatus)에서 읽되 생산자가 안 실은 값은
'—'(honest blank). 실현손익 귀속은 ``ClosedOutcome.exit_decision_ts``의 청산일이며, 구형 원장의
청산시각 누락은 진입일로 추정하지 않는다.

READ-ONLY(봇-off): 로컬 jsonl + dashboard.json 읽기만. 프로덕션 상태·주문·계좌 무접촉(KIS/env guard 불요).
trade_events 부재(휴장/무체결) → 빈 요약 exit 0.

호출자(DK-18 S12-a2 현행):
- **분석 워커 슬롯**(`scripts/ops/stock_analysis_worker.py` `_DAILY_DIGEST_BATCH`) — 현행 실행 경로.
  평일·비휴장 ∧ 16:20 KST(env `DAILY_DIGEST_SLOT_KST`) 시 KST 날짜당 1회 이 `main()` 을
  **in-process 로** 호출한다. 텔레그램 발송은 워커 env `DAILY_DIGEST_ENV_FILE` 이 지정된 경우에만
  켜지고(미지정=stdout 만), 요약 본문은 어느 쪽이든 워커 로그에 그대로 남는다.
- macOS launchd 잡(`scripts/launchd/com.stockbot.v3.digest.plist`) — 구 배포 환경 전용.

수동 1회:
  .venv/bin/python scripts/run_daily_digest.py                       # stdout 만
  .venv/bin/python scripts/run_daily_digest.py --env-file trader.env # 텔레그램 발송(설정 시)
  .venv/bin/python scripts/run_daily_digest.py --mode counterfactual --date 2026-07-06
"""
from __future__ import annotations

import argparse
import sys
import time
from collections.abc import Callable
from datetime import date, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 파일 경로 실행(워커의 경로 적재)은 repo root 가 sys.path 에 없어 trade import 실패 → 선삽입.
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.app.runtime.run_mode import (  # noqa: E402
    RunModeError,
    parse_mode,
    resolve_partition,
)
from stockbot.learning.measurement.shadow_trade_summary import (  # noqa: E402
    ShadowTradeSummary,
    exit_date,
    load_shadow_closed_trades,
    summarize_shadow_trades,
)
from stockbot.markets.kr.calendar.market_session import (  # noqa: E402
    KST as _KST,
)
from stockbot.shared.contracts.dashboard_state import SystemStatus  # noqa: E402
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeStatus  # noqa: E402
from stockbot.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR  # noqa: E402
from stockbot.shared.utils.atomic_json import read_json_or_none  # noqa: E402
from stockbot.surface.delivery_receipt import (  # noqa: E402
    read_delivery_receipts,
    record_delivery_receipt,
)


def _pct(x: float | None) -> str:
    return f"{x:.1f}%" if x is not None else "—"


def _managed_open_trade_ids(partition_dir: Path) -> set[str]:
    """shadow_book이 실제 관리 중인 open trade_id 집합. 부재/손상은 빈 집합.

    trade_events의 ENTRY-only orphan을 오픈으로 세면 구 장애 잔재가 현재 포지션으로
    부풀려진다. 현재 관리 권위는 book이고 원장은 성과/감사 이력이다.
    """
    try:
        raw = read_json_or_none(partition_dir / "shadow_book.json")
    except (OSError, ValueError):
        return set()
    positions = raw.get("positions") if isinstance(raw, dict) else None
    if not isinstance(positions, dict):
        return set()
    return {
        row["trade_id"]
        for row in positions.values()
        if isinstance(row, dict) and isinstance(row.get("trade_id"), str)
    }


def _governor_line(state_root: str) -> str:
    """dashboard.json → SystemStatus 거버너 스냅샷 한 줄(부재/미설정 값은 '—' honest)."""
    raw = read_json_or_none(Path(state_root) / "dashboard.json")
    sysd = raw.get("system") if isinstance(raw, dict) else None
    if not isinstance(sysd, dict):
        return "거버너: 상태 파일 없음(봇 미가동/부재)"
    s = SystemStatus.from_dict(sysd)
    kill = f"ON({s.kill_switch_reason or '?'})" if s.kill_switch_active else "off"
    if s.auto_kill_armed is None:
        ak = "—"
    else:
        ak = "무장" if s.auto_kill_armed else "off"
    return (
        f"거버너: kill={kill} · 노출 {_pct(s.gross_exposure_pct)} · 히트 {_pct(s.portfolio_heat_pct)} · "
        f"DD {_pct(s.cumulative_drawdown_pct)} · auto-kill {ak}"
    )


def build_trade_review_lines(trades: list[ClosedTrade]) -> list[str]:
    """당일 청산 건별 복기. 원장에 없는 설명은 만들지 않고 측정 가능한 축만 표시한다."""
    rows: list[str] = []
    for trade in sorted(trades, key=lambda t: t.outcome.exit_decision_ts if t.outcome else ""):
        outcome = trade.outcome
        if outcome is None:
            continue
        pnl = outcome.pnl
        net_r = pnl.realized_r_multiple if pnl is not None else None
        r_text = f"{net_r:+.2f}R" if isinstance(net_r, (int, float)) else "R 미측정"
        excursions = outcome.excursions
        mfe = (
            f"MFE {excursions.mfe_r:+.2f}R"
            if excursions is not None and excursions.mfe_r is not None else "MFE 미측정"
        )
        giveback = (
            f"반납 {outcome.giveback_r:+.2f}R"
            if outcome.giveback_r is not None else "반납 미측정"
        )
        rows.append(
            f"  {trade.entry.symbol} · {trade.entry.strategy_id or '전략 미스탬프'} · "
            f"{outcome.exit_reason.value} · {r_text} · {mfe} · {giveback}"
        )
    return rows


def build_digest(
    summary: ShadowTradeSummary,
    date_str: str,
    governor: str,
    *,
    trade_reviews: list[str] | None = None,
) -> str:
    """요약 + 거버너 → 텔레그램/stdout 다이제스트 텍스트(순수·테스트 가능).

    net(청산 시 영속) 완전하면 net 주 기준·gross 병기, 불완전(legacy/mixed)이면 gross fallback(라벨)."""
    use_net = summary.net_available
    wr_value = summary.net_win_rate if use_net else summary.win_rate
    r_value = summary.avg_net_r if use_net else summary.avg_gross_r
    wins = summary.net_wins if use_net else summary.wins
    losses = summary.net_losses if use_net else summary.losses
    basis = "net" if use_net else "gross fallback(net 불완전)"
    wr = f"{wr_value * 100:.0f}%" if wr_value is not None else "—"
    avg_r = f"{r_value:+.2f}R" if r_value is not None else "—"
    lines = [
        f"📊 [SHADOW] 일일 요약 {date_str}",
        f"청산 {summary.n_closed} (승 {wins} · 패 {losses}) · 오픈 {summary.n_open}",
        f"승률 {wr} · 평균 {basis} R {avg_r}",
    ]
    if use_net:
        lines.append(f"누적 net {summary.total_net_krw:,.0f}원 · gross {summary.total_gross_krw:,.0f}원")
    else:
        lines.append(f"누적 gross {summary.total_gross_krw:,.0f}원")
    if summary.by_strategy:
        lines.append(f"전략별({basis} R · gross 병기):")
        for b in summary.by_strategy:
            rv = b.avg_net_r if use_net else b.avg_gross_r
            wrv = b.net_win_rate if use_net else b.win_rate
            pnl = b.total_net_krw if use_net else b.total_gross_krw
            r = f"{rv:+.2f}R" if rv is not None else "—"
            bwr = f"{wrv * 100:.0f}%" if wrv is not None else "—"
            pnl_text = f"{pnl:,.0f}원" if pnl is not None else "—"
            lines.append(
                f"  {b.strategy_id} n={b.n} · {bwr} · {r} · {pnl_text} · gross {b.total_gross_krw:,.0f}원"
            )
    if trade_reviews:
        lines.append("종목별 복기(원장 측정값):")
        lines.extend(trade_reviews)
    lines.append(governor)
    return "\n".join(lines)


def _deliver_digest(
    notifier,
    text: str,
    *,
    receipt_path: str | Path,
    message_id: str,
    max_attempts: int = 3,
    sleep_fn: Callable[[float], None] = time.sleep,
) -> bool:
    if any(
        row.get("message_id") == message_id and row.get("status") == "SENT"
        for row in read_delivery_receipts(receipt_path)
    ):
        return True
    record_delivery_receipt(
        receipt_path, message_id=message_id, status="ENQUEUED", attempt=0
    )
    if not notifier.enabled:
        record_delivery_receipt(
            receipt_path,
            message_id=message_id,
            status="FAILED",
            attempt=0,
            detail="notifier_disabled",
        )
        return False
    for attempt in range(1, max_attempts + 1):
        detail = "send_returned_false"
        try:
            sent = bool(notifier.send(text))
        except Exception as exc:
            sent = False
            detail = type(exc).__name__
        if sent:
            record_delivery_receipt(
                receipt_path, message_id=message_id, status="SENT", attempt=attempt
            )
            return True
        record_delivery_receipt(
            receipt_path,
            message_id=message_id,
            status="FAILED",
            attempt=attempt,
            detail=detail,
        )
        if attempt < max_attempts:
            sleep_fn(float(attempt))
    return False


def _split_telegram_text(text: str, *, max_chars: int = 3900) -> list[str]:
    """Split a digest below Telegram's limit, preferring complete review lines.

    ``3900`` leaves headroom below Telegram's 4096-character text limit.  A
    pathological single line is hard-split so it cannot make the whole daily
    delivery fail.
    """
    if max_chars <= 0:
        raise ValueError("max_chars must be positive")
    if not text:
        return [""]

    chunks: list[str] = []
    current_lines: list[str] = []
    for line in text.split("\n"):
        candidate_lines = [*current_lines, line]
        if len("\n".join(candidate_lines)) <= max_chars:
            current_lines = candidate_lines
            continue
        if current_lines:
            chunks.append("\n".join(current_lines))
            current_lines = []
        while len(line) > max_chars:
            chunks.append(line[:max_chars])
            line = line[max_chars:]
        current_lines = [line]
    if current_lines or not chunks:
        chunks.append("\n".join(current_lines))
    return chunks


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="R7-D5 일일 반사실 매매 다이제스트 배치 래퍼")
    p.add_argument(
        "--mode", default="counterfactual",
        help="RunMode 파티션(counterfactual=shadow 기본·또는 paper). 기본 counterfactual",
    )
    p.add_argument("--date", default=None, help="집계 기준일 YYYY-MM-DD(미지정=오늘 KST)")
    p.add_argument("--state-root", default=str(_REPO / DATA_STATE_DIR))
    p.add_argument("--log-root", default=str(_REPO / DATA_LEDGER_DIR))
    p.add_argument(
        "--env-file", default=None,
        help="트레이더 env(텔레그램 토큰) 경로. 미지정=텔레그램 미발송(stdout 만)",
    )
    args = p.parse_args(argv)

    try:
        mode = parse_mode(args.mode)
    except RunModeError as exc:
        print(f"invalid --mode {args.mode!r}: {exc}")
        return 2

    if args.date:
        try:
            date_str = date.fromisoformat(args.date).isoformat()
        except ValueError as exc:
            print(f"invalid --date {args.date!r}: {exc}")
            return 2
    else:
        date_str = datetime.now(_KST).date().isoformat()

    partition = resolve_partition(mode, state_root=args.state_root, log_root=args.log_root)
    trades = load_shadow_closed_trades(partition.log_dir)
    # 실현손익은 청산 결정일 귀속. 구형 원장의 청산시각 누락은 진입일로 추정하지 않는다.
    today = [t for t in trades if exit_date(t) == date_str]
    # 청산 성과는 해당일만, "오픈"은 발송 시점의 전체 미청산 포지션이다.
    # 청산분만 summarize에 넘기면 실제 3건이 열려 있어도 "오픈 0"을 보내는
    # 운영 거짓 음성이 된다. OPEN은 일자 필터 없이 합류하되 복기 행은 오늘 청산만 유지.
    managed_open_ids = _managed_open_trade_ids(partition.log_dir)
    digest_population = [
        t
        for t in trades
        if exit_date(t) == date_str
        or (t.status is TradeStatus.OPEN and t.entry.trade_id in managed_open_ids)
    ]
    summary = summarize_shadow_trades(digest_population)
    text = build_digest(
        summary,
        date_str,
        _governor_line(args.state_root),
        trade_reviews=build_trade_review_lines(today),
    )

    # 텔레그램 설정 시 발송(기존 BackgroundNotifier 경로 재사용), 미설정이면 stdout(항상 출력).
    print(text)
    if args.env_file:
        # import 는 여기서(env 미지정 경로는 telegram surface 불요·stdout only path 를 가볍게 유지)
        from stockbot.shared.utils.env_loader import load_env
        from stockbot.surface.telegram.notifier import TelegramNotifier

        settings = load_env(args.env_file)
        notifier = TelegramNotifier.from_settings(settings, timeout=4.0)
        chunks = _split_telegram_text(text)
        receipt_path = Path(args.state_root) / "delivery_receipts.jsonl"
        base_message_id = f"daily-digest:{mode.value}:{date_str}"
        delivered = True
        for index, chunk in enumerate(chunks, start=1):
            message_id = (
                base_message_id
                if len(chunks) == 1
                else f"{base_message_id}:part-{index:02d}-of-{len(chunks):02d}"
            )
            part_delivered = _deliver_digest(
                notifier,
                chunk,
                receipt_path=receipt_path,
                message_id=message_id,
            )
            delivered = part_delivered and delivered
        if not delivered:
            print("(텔레그램 전달 실패 — durable receipt 기록·rc 1 로 다음 주기 재시도)")
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
