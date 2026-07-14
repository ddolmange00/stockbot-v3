"""R7-D2/D5 — shadow(counterfactual) 실매매 성과 요약 SSOT.

Discord ``/pnl`` 커맨드(D2)와 일일 digest 스크립트(D5)가 **같은** 로더·집계를 쓰도록 한 곳에 모은다
(이원화·중복 파서 금지). 소스 = ``<partition_dir>/trade_events*.jsonl``(Gen2·D0 shadow 가
counterfactual 파티션에 기록) → :func:`build_closed_trades`(멱등 페어링) → ClosedTrade[] → 요약.

정직(날조 금지):
  - **gross 전용**: 비용(commission/STT)은 D2 미배선 → net/R = None. 여기서는 gross R
    = realized_gross_pnl / (initial_risk_per_share * closed_qty) 로 집계하고 ``net_available=False`` 명시.
  - **관용 로드(honest-skip)**: 라이브 UI·요약이라 손상 라인은 skip(전체를 죽이지 않음). cohort 리포트의
    raise-on-corrupt(무결성 표면화)와 정책이 다르다 — 이 로더는 표시·요약 전용.

``load_shadow_closed_trades``/``gross_pnl``/``gross_r``/``entry_date`` 는 dashboard 의
:class:`~dashboard.shadow_perf_reader.ShadowPerfReader` 가 재사용(단일 소스) — 이 모듈이 SSOT.
"""
from __future__ import annotations

import json
import math
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path

from trade.learn.exit_attribution import build_closed_trades, trade_event_partition_paths
from trade.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus


def load_shadow_closed_trades(partition_dir: str | Path) -> list[ClosedTrade]:
    """``<partition_dir>/trade_events*.jsonl`` 를 관용(honest-skip) 로드 → ClosedTrade[](OPEN 포함).

    legacy 단일 + 날짜파티션 span-glob(:func:`trade_event_partition_paths` 결정론 정렬). malformed JSON 라인은
    skip(라이브 UI·요약이 한 줄 손상으로 전체가 빈값/500 이 되지 않게). :func:`build_closed_trades` 가 event_id
    로 멱등 dedup — 파티션 부재(봇 미가동) 시 빈 리스트(offline-honest)."""
    events: list[TradeEvent] = []
    for path in trade_event_partition_paths(partition_dir):
        for line in path.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                events.append(TradeEvent.from_dict(json.loads(line)))
            except (ValueError, json.JSONDecodeError):
                continue  # malformed 라인 honest-skip
    return build_closed_trades(events)


def gross_pnl(t: ClosedTrade) -> float | None:
    """realized gross P&L(KRW) — outcome/pnl 부재 시 None(정직)."""
    pnl = t.outcome.pnl if t.outcome is not None else None
    return pnl.realized_gross_pnl_krw if pnl is not None else None


def gross_r(t: ClosedTrade) -> float | None:
    """gross R = gross_pnl / (1R * closed_qty). 1R = initial_risk_per_share. 산출 불가 시 None(정직)."""
    gross = gross_pnl(t)
    if gross is None or t.outcome is None:
        return None
    per_share_risk = t.entry.initial_risk_per_share_krw
    qty = t.outcome.closed_qty
    denom = per_share_risk * qty
    if denom <= 0 or not math.isfinite(denom):
        return None
    r = gross / denom
    return r if math.isfinite(r) else None


def entry_date(t: ClosedTrade) -> str | None:
    """진입 결정일(YYYY-MM-DD) — day-sleeve 는 진입=청산 같은 날이라 귀속 정확(swing 은 근사). 부재 시 None."""
    ts = t.entry.entry_decision_ts
    if not isinstance(ts, str) or len(ts) < 10:
        return None
    return ts[:10]


@dataclass(frozen=True)
class StrategyBucket:
    """전략별 gross 성과 한 줄(D4 by_archetype 와 동형 — 축만 strategy_id)."""

    strategy_id: str
    n: int
    win_rate: float | None
    avg_gross_r: float | None
    total_gross_krw: float


@dataclass(frozen=True)
class ShadowTradeSummary:
    """/pnl·digest 공용 요약. ``net_available=False`` = 비용 미배선(gross 전용·정직)."""

    n_closed: int
    n_open: int
    wins: int
    losses: int
    win_rate: float | None
    total_gross_krw: float
    avg_gross_r: float | None
    net_available: bool
    by_strategy: tuple[StrategyBucket, ...]


def summarize_shadow_trades(trades: list[ClosedTrade]) -> ShadowTradeSummary:
    """ClosedTrade[](OPEN 포함) → 요약. closed = gross 산출 가능한 청산분만 집계(정직).

    win/loss 는 gross P&L 부호(0 은 무승부·미집계). by_strategy 는 strategy_id(부재=UNKNOWN)로 그룹핑
    — dashboard ``_by_archetype`` 와 동형 규약(win_rate = wins/집계가능 gross 건수). net-R 은 비용
    미배선이라 gross-R 로만 노출(``net_available=False``)."""
    closed = [
        t for t in trades
        if t.status == TradeStatus.CLOSED and t.outcome is not None and gross_pnl(t) is not None
    ]
    n_open = sum(1 for t in trades if t.status == TradeStatus.OPEN)
    grosses = [g for g in (gross_pnl(t) for t in closed) if g is not None]
    rs = [r for r in (gross_r(t) for t in closed) if r is not None]
    wins = sum(1 for g in grosses if g > 0)
    losses = sum(1 for g in grosses if g < 0)
    groups: dict[str, list[ClosedTrade]] = defaultdict(list)
    for t in closed:
        groups[t.entry.strategy_id or "UNKNOWN"].append(t)
    buckets: list[StrategyBucket] = []
    for sid, ts in sorted(groups.items()):
        g2 = [g for g in (gross_pnl(t) for t in ts) if g is not None]
        r2 = [r for r in (gross_r(t) for t in ts) if r is not None]
        w2 = sum(1 for g in g2 if g > 0)
        buckets.append(
            StrategyBucket(
                strategy_id=sid,
                n=len(ts),
                win_rate=round(w2 / len(g2), 4) if g2 else None,
                avg_gross_r=round(sum(r2) / len(r2), 4) if r2 else None,
                total_gross_krw=round(sum(g2), 2) if g2 else 0.0,
            )
        )
    return ShadowTradeSummary(
        n_closed=len(closed),
        n_open=n_open,
        wins=wins,
        losses=losses,
        win_rate=round(wins / len(grosses), 4) if grosses else None,
        total_gross_krw=round(sum(grosses), 2) if grosses else 0.0,
        avg_gross_r=round(sum(rs) / len(rs), 4) if rs else None,
        net_available=False,
        by_strategy=tuple(buckets),
    )


def exit_reason_distribution(trades: list[ClosedTrade]) -> dict[str, int]:
    """M-book: 청산 사유별 CLOSED trade 수. **승자 목표 도달 여부의 1차 진단축** —

    TIME_STOP 우세 = 셋업이 스탑도 타깃도 못 치고 흘러 소액 청산(진입/스탑 품질 병목·iter8 확증),
    TP1/TP2 우세 = 타깃 도달(승자), STOP/TRAILING = 손절·트레일 청산. exit_reason 은 outcome 의 최종
    사유(ClosedOutcome.exit_reason·단일). outcome 부재/OPEN 은 제외(honest — 청산 후에만 아는 값)."""
    dist: dict[str, int] = {}
    for t in trades:
        if t.status != TradeStatus.CLOSED or t.outcome is None:
            continue
        reason = str(getattr(t.outcome, "exit_reason", None))
        dist[reason] = dist.get(reason, 0) + 1
    return dist


def mfe_mae_summary(trades: list[ClosedTrade]) -> dict[str, float | int | None]:
    """M-book: 청산 trade 의 MFE/MAE(R) 평균 — "승자 반납 vs 죽은 셋업" 진단(M-excursions 소비자).

    각 CLOSED trade 의 ``outcome.excursions``(mfe_r/mae_r)를 집계. **높은 mfe_r + 낮은 realized =
    승자 반납**(익절/트레일 미흡), **낮은 mfe_r = 죽은 셋업**(진입 품질·모멘텀 부재). excursions None
    (구 포지션·미추적)은 제외(honest). n=0 이면 값 None(가짜 0 아님). mfe_r/mae_r 은 정본 클램프 [-2,+10]."""
    mfes = [t.outcome.excursions.mfe_r for t in trades
            if t.status == TradeStatus.CLOSED and t.outcome is not None
            and t.outcome.excursions is not None and t.outcome.excursions.mfe_r is not None]
    maes = [t.outcome.excursions.mae_r for t in trades
            if t.status == TradeStatus.CLOSED and t.outcome is not None
            and t.outcome.excursions is not None and t.outcome.excursions.mae_r is not None]
    return {
        "n_with_excursions": len(mfes),
        "mean_mfe_r": round(math.fsum(mfes) / len(mfes), 4) if mfes else None,
        "mean_mae_r": round(math.fsum(maes) / len(maes), 4) if maes else None,
    }


__all__ = [
    "ShadowTradeSummary",
    "StrategyBucket",
    "entry_date",
    "exit_reason_distribution",
    "gross_pnl",
    "gross_r",
    "load_shadow_closed_trades",
    "mfe_mae_summary",
    "summarize_shadow_trades",
]
