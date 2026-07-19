#!/usr/bin/env python3
"""R7-D5 — 일일 반사실(shadow) 매매 다이제스트 (launchd/수동 래퍼·봇-off·읽기 전용).

장 마감 후 RunMode 파티션(기본 counterfactual=shadow)의 ``trade_events`` 원장에서 **당일 진입분**을
집계해 건수·전략별 net-R(+gross 병기)·거버너 상태 스냅샷을 한 줄 요약으로 만든다. 텔레그램이 설정돼
있으면 (BackgroundNotifier·기존 알림 경로 재사용) 발송하고, 미설정(--env-file 미지정 또는 토큰/chat
부재)이면 stdout 으로만 출력한다(env 미설정 시 stdout).

정직(날조 금지): net(commission/STT 차감)은 청산 시 영속된 attribution 에서 직독한다(재계산 금지).
net 완전(``net_available`` True)이면 net 주 기준·gross 병기, 불완전(legacy/mixed)이면 gross
fallback(라벨 명시). 거버너 스냅샷은 dashboard.json(SystemStatus)에서 읽되 생산자가 안 실은 값은
'—'(honest blank). 진입일 귀속(entry_date) = day-sleeve 는 진입=청산 같은 날이라 당일 청산분을 담고,
전일 진입 swing 의 당일 청산은 별도 트랙(D5 는 당일 진입 활동 요약).

READ-ONLY(봇-off): 로컬 jsonl + dashboard.json 읽기만. 프로덕션 상태·주문·계좌 무접촉(KIS/env guard 불요).
trade_events 부재(휴장/무체결) → 빈 요약 exit 0.

수동 1회:
  .venv/bin/python scripts/run_daily_digest.py                       # stdout 만
  .venv/bin/python scripts/run_daily_digest.py --env-file trader.env # 텔레그램 발송(설정 시)
  .venv/bin/python scripts/run_daily_digest.py --mode counterfactual --date 2026-07-06
"""
from __future__ import annotations

import argparse
import sys
from datetime import date, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 파일 경로 실행(launchd)은 repo root 가 sys.path 에 없어 engine import 실패 → 선삽입(run_calibration_report 선례).
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from trade.infra.runtime.run_mode import (  # noqa: E402
    RunModeError,
    parse_mode,
    resolve_partition,
)
from trade.learn.measurement.shadow_trade_summary import (  # noqa: E402
    ShadowTradeSummary,
    entry_date,
    load_shadow_closed_trades,
    summarize_shadow_trades,
)
from trade.shared.contracts.dashboard_state import SystemStatus  # noqa: E402
from trade.shared.market_session import KST as _KST  # noqa: E402 — O-6 리터럴 재선언 금지(SSOT)
from trade.shared.paths import DATA_LEDGER_DIR, DATA_STATE_DIR  # noqa: E402
from trade.shared.utils.atomic_json import read_json_or_none  # noqa: E402


def _pct(x: float | None) -> str:
    return f"{x:.1f}%" if x is not None else "—"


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


def build_digest(summary: ShadowTradeSummary, date_str: str, governor: str) -> str:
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
    lines.append(governor)
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="R7-D5 일일 반사실 매매 다이제스트 래퍼")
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
    # 당일 진입분만(entry_date 귀속). day-sleeve 는 진입=청산 같은 날이라 당일 청산분을 담는다.
    today = [t for t in trades if entry_date(t) == date_str]
    summary = summarize_shadow_trades(today)
    text = build_digest(summary, date_str, _governor_line(args.state_root))

    # 텔레그램 설정 시 발송(기존 BackgroundNotifier 경로 재사용), 미설정이면 stdout(항상 출력).
    print(text)
    if args.env_file:
        # import 는 여기서(env 미지정 경로는 telegram surface 불요·stdout only path 를 가볍게 유지)
        from surface.telegram.notifier import BackgroundNotifier, TelegramNotifier
        from trade.shared.utils.env_loader import load_env

        settings = load_env(args.env_file)
        notifier = BackgroundNotifier(TelegramNotifier.from_settings(settings, timeout=4.0))
        if notifier.enabled:
            notifier.send(text)
            notifier.flush(timeout=10.0)
        else:
            print("(텔레그램 미설정 — 토큰/chat_id 부재 → stdout 만)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
