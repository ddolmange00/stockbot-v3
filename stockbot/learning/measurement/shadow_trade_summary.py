"""R7-D2/D5 — shadow(counterfactual) 실매매 성과 요약 SSOT.

Discord ``/pnl`` 커맨드(D2)와 일일 digest 스크립트(D5)가 **같은** 로더·집계를 쓰도록 한 곳에 모은다
(이원화·중복 파서 금지). 소스 = ``<partition_dir>/trade_events*.jsonl``(Gen2·D0 shadow 가
counterfactual 파티션에 기록) → :func:`build_closed_trades`(멱등 페어링) → ClosedTrade[] → 요약.

정직(날조 금지):
  - **net SSOT**: 비용(commission/STT)은 청산 시점에 이미 확정돼 ``TRADE_CLOSED.payload.pnl``
    (:class:`PnlAttribution`)에 영속된다 — ``realized_net_pnl_krw``/``realized_r_multiple``. 여기서
    비용을 **재계산하지 않고** 그 영속값을 직독한다(청산 당시 cost model·rate 와 갈리는 이원화 방지).
    gross P&L/R 도 진단용으로 병행 보존. ``net_available`` = 집계 대상 closed 가 **전부** net 을
    가질 때만 True(빈 집합·legacy/mixed 는 False → partial 을 전체 net 으로 오표시 금지).
  - **관용 로드(honest-skip)**: 라이브 UI·요약이라 손상 라인은 skip(전체를 죽이지 않음). cohort 리포트의
    raise-on-corrupt(무결성 표면화)와 정책이 다르다 — 이 로더는 표시·요약 전용.

``load_shadow_closed_trades``/``gross_pnl``/``gross_r``/``entry_date`` 는 dashboard 의
:class:`~dashboard.shadow_perf_reader.ShadowPerfReader` 가 재사용(단일 소스) — 이 모듈이 SSOT.

KP-2(2026-08-02): **일별 실현 시리즈**도 여기로 승격했다(:func:`daily_realized_series`) — 대시보드
P&L 그래프와 레이스 보드의 봇 실현 자본곡선이 같은 집계를 각자 들고 있던 이원화를 닫는다.
"""
from __future__ import annotations

import json
import math
from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.learning.exit_attribution.closed_trade_builder import (
    ClosedTradeBuildResult,
    build_closed_trades_with_diagnostics,
)
from stockbot.shared.contracts.trade_journal import ClosedTrade, TradeEvent, TradeStatus


def load_shadow_closed_trades_with_malformed(
    partition_dir: str | Path,
) -> tuple[list[ClosedTrade], int]:
    """관용 span loader + skip한 malformed 라인 수. cohort reader의 tuple 계약과 동형."""
    result, malformed = load_shadow_closed_trade_build_result_with_malformed(partition_dir)
    return list(result.trades), malformed


def load_shadow_closed_trade_build_result_with_malformed(
    partition_dir: str | Path,
) -> tuple[ClosedTradeBuildResult, int]:
    """관용 span loader + typed assembly diagnostics + malformed-line count."""
    events: list[TradeEvent] = []
    malformed = 0
    for path in trade_event_partition_paths(partition_dir):
        for line in path.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
                if not isinstance(row, dict):
                    raise TypeError("trade event is not a JSON object")
                events.append(TradeEvent.from_dict(row))
            except (TypeError, ValueError, json.JSONDecodeError):
                malformed += 1
    return build_closed_trades_with_diagnostics(events), malformed


def load_shadow_closed_trades(partition_dir: str | Path) -> list[ClosedTrade]:
    """``<partition_dir>/trade_events*.jsonl`` 를 관용(honest-skip) 로드 → ClosedTrade[](OPEN 포함).

    legacy 단일 + 날짜파티션 span-glob(:func:`trade_event_partition_paths` 결정론 정렬). malformed JSON 라인은
    skip(라이브 UI·요약이 한 줄 손상으로 전체가 빈값/500 이 되지 않게). :func:`build_closed_trades` 가 event_id
    로 멱등 dedup — 파티션 부재(봇 미가동) 시 빈 리스트(offline-honest)."""
    return load_shadow_closed_trades_with_malformed(partition_dir)[0]


def gross_pnl(t: ClosedTrade) -> float | None:
    """realized gross P&L(KRW) — outcome/pnl 부재 시 None(정직)."""
    pnl = t.outcome.pnl if t.outcome is not None else None
    return pnl.realized_gross_pnl_krw if pnl is not None else None


def gross_r(t: ClosedTrade) -> float | None:
    """gross R = gross_pnl / (1R * closed_qty).

    U7-i 신규 청산은 outcome에 정산 분모를 명시하므로 net-R과 같은 실제 체결 R을 쓴다. 구 원장은
    필드가 없어 ENTRY_SNAPSHOT 계획 R로 폴백하며 persisted net-R도 그대로 보존한다.
    """
    gross = gross_pnl(t)
    if gross is None or t.outcome is None:
        return None
    per_share_risk = (
        t.outcome.risk_per_share
        if t.outcome.risk_per_share is not None
        else t.entry.initial_risk_per_share_krw
    )
    qty = t.outcome.closed_qty
    denom = per_share_risk * qty
    if denom <= 0 or not math.isfinite(denom):
        return None
    r = gross / denom
    return r if math.isfinite(r) else None


def net_pnl(t: ClosedTrade) -> float | None:
    """청산 시 영속된 realized net P&L(KRW). 비용 재계산 금지 — 원장값 직독(부재·비유한 시 None).

    isfinite 가드(gross_r·cohort 와 대칭): 라이브 경로는 항상 유한하고 reload 는 정규화하지만,
    다른 경로가 NaN/Inf 필드를 직접 넣어도 sum→total_net 오염을 원천 차단(§3-J latent)."""
    pnl = t.outcome.pnl if t.outcome is not None else None
    if pnl is None:
        return None
    v = pnl.realized_net_pnl_krw
    return v if isinstance(v, (int, float)) and math.isfinite(v) else None


def net_r(t: ClosedTrade) -> float | None:
    """청산 시 영속된 net R(``PnlAttribution.realized_r_multiple`` — cohort_report 와 동일 필드).

    isfinite 가드로 gross_r·cohort(비유한 r skip)와 대칭 — 비유한 net R 이 집계에 새지 않는다."""
    pnl = t.outcome.pnl if t.outcome is not None else None
    if pnl is None:
        return None
    v = pnl.realized_r_multiple
    return v if isinstance(v, (int, float)) and math.isfinite(v) else None


def entry_date(t: ClosedTrade) -> str | None:
    """진입 결정일(YYYY-MM-DD) — day-sleeve 는 진입=청산 같은 날이라 귀속 정확(swing 은 근사). 부재 시 None."""
    ts = t.entry.entry_decision_ts
    if not isinstance(ts, str) or len(ts) < 10:
        return None
    return ts[:10]


def exit_date(t: ClosedTrade) -> str | None:
    """청산 결정일(YYYY-MM-DD).

    구형 원장의 누락값을 진입일로 대체하면 스윙 실현손익이 잘못된 날짜에 귀속되므로 None을 유지한다.
    """
    outcome = t.outcome
    ts = outcome.exit_decision_ts if outcome is not None else None
    if not isinstance(ts, str) or len(ts) < 10:
        return None
    return ts[:10]


@dataclass(frozen=True)
class DailyRealizedPoint:
    """청산일 1일의 실현 손익 + 그날까지의 누적(gross·net 병행)."""

    date: str
    realized_gross_krw: float
    cumulative_gross_krw: float
    realized_net_krw: float | None
    cumulative_net_krw: float | None

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "realized_gross_krw": self.realized_gross_krw,
            "cumulative_gross_krw": self.cumulative_gross_krw,
            "realized_net_krw": self.realized_net_krw,
            "cumulative_net_krw": self.cumulative_net_krw,
        }


def daily_realized_series(
    closed: Sequence[ClosedTrade], *, net_available: bool = False
) -> list[DailyRealizedPoint]:
    """청산일별 실현 손익 + 누적 시계열(오름차순). **일별 실현 시리즈의 SSOT**.

    소비자: 대시보드 P&L 그래프(``ShadowPerfReader._pnl_series``)와 레이스 보드의 봇 실현 자본곡선
    (``benchmark_race.bot_realized_levels``) — 같은 사실을 두 벌로 집계하던 것을 이 함수로 단일화한다.

    · 귀속일 = :func:`exit_date`(청산 결정일). 청산일을 못 읽는 구형 레코드는 **제외**한다 —
      진입일로 추정하면 스윙 손익이 잘못된 날짜에 붙는다(호출자가 그 수를 따로 세어 사유로 남긴다).
    · gross 산출 불가 레코드도 제외(집계 대상은 :func:`gross_pnl` 이 값을 주는 청산뿐).
    · net 계열은 ``net_available`` (= 집계 대상 전부가 net 을 가짐)일 때만 채운다. 스코프별 재판정이
      아니라 호출자의 단일 게이트를 받는다 — 부분 net 을 전체 net 으로 오표시하지 않기 위해서다.
    · 반올림 2자리(KRW) — 두 소비자가 같은 숫자를 보도록 이 함수가 자릿수까지 소유한다.
    """
    by_day_gross: dict[str, float] = defaultdict(float)
    by_day_net: dict[str, float] = defaultdict(float)
    for t in closed:
        day = exit_date(t)
        gross = gross_pnl(t)
        if day is None or gross is None:
            continue
        by_day_gross[day] += gross
        value = net_pnl(t)
        if value is not None:
            by_day_net[day] += value
    cumulative_gross = 0.0
    cumulative_net = 0.0
    out: list[DailyRealizedPoint] = []
    for day in sorted(by_day_gross):
        cumulative_gross += by_day_gross[day]
        cumulative_net += by_day_net[day]
        out.append(
            DailyRealizedPoint(
                date=day,
                realized_gross_krw=round(by_day_gross[day], 2),
                cumulative_gross_krw=round(cumulative_gross, 2),
                realized_net_krw=round(by_day_net[day], 2) if net_available else None,
                cumulative_net_krw=round(cumulative_net, 2) if net_available else None,
            )
        )
    return out


@dataclass(frozen=True)
class StrategyBucket:
    """전략별 성과 한 줄(D4 by_archetype 와 동형 — 축만 strategy_id). net·gross 병행."""

    strategy_id: str
    n: int
    win_rate: float | None
    avg_gross_r: float | None
    total_gross_krw: float
    net_win_rate: float | None
    avg_net_r: float | None
    total_net_krw: float | None


@dataclass(frozen=True)
class ShadowTradeSummary:
    """/pnl·digest 공용 요약. net 은 persisted TRADE_CLOSED attribution 에서만 읽는다(재계산 금지).

    ``net_available`` = 집계 대상 closed 가 전부 net 을 가질 때만 True(그때만 net_* 필드가 채워짐).
    """

    n_closed: int
    n_open: int
    wins: int
    losses: int
    win_rate: float | None
    total_gross_krw: float
    avg_gross_r: float | None
    net_available: bool
    net_wins: int | None
    net_losses: int | None
    net_win_rate: float | None
    total_net_krw: float | None
    avg_net_r: float | None
    by_strategy: tuple[StrategyBucket, ...]


def summarize_shadow_trades(trades: list[ClosedTrade]) -> ShadowTradeSummary:
    """ClosedTrade[](OPEN 포함) → 요약. closed = gross 산출 가능한 청산분만 집계(정직).

    win/loss 는 gross P&L 부호(0 은 무승부·미집계). by_strategy 는 strategy_id(부재=UNKNOWN)로 그룹핑
    — dashboard ``_by_archetype`` 와 동형 규약(win_rate = wins/집계가능 gross 건수). net 은 청산 시
    영속된 attribution 을 직독하며(재계산 금지), ``net_available`` 은 집계 대상 closed 가 전부 net 을
    가질 때만 True."""
    closed = [
        t for t in trades
        if t.status == TradeStatus.CLOSED and t.outcome is not None and gross_pnl(t) is not None
    ]
    n_open = sum(1 for t in trades if t.status == TradeStatus.OPEN)
    grosses = [g for g in (gross_pnl(t) for t in closed) if g is not None]
    rs = [r for r in (gross_r(t) for t in closed) if r is not None]
    nets = [v for v in (net_pnl(t) for t in closed) if v is not None]
    net_rs = [v for v in (net_r(t) for t in closed) if v is not None]
    # net 은 집계 대상 전부가 net P&L·net R 을 가질 때만 완전(빈 집합·legacy/mixed 는 미완전 → False).
    net_available = bool(closed) and len(nets) == len(closed) and len(net_rs) == len(closed)
    wins = sum(1 for g in grosses if g > 0)
    losses = sum(1 for g in grosses if g < 0)
    net_wins = sum(1 for v in nets if v > 0) if net_available else None
    net_losses = sum(1 for v in nets if v < 0) if net_available else None
    groups: dict[str, list[ClosedTrade]] = defaultdict(list)
    for t in closed:
        groups[t.entry.strategy_id or "UNKNOWN"].append(t)
    buckets: list[StrategyBucket] = []
    for sid, ts in sorted(groups.items()):
        g2 = [g for g in (gross_pnl(t) for t in ts) if g is not None]
        r2 = [r for r in (gross_r(t) for t in ts) if r is not None]
        n2 = [v for v in (net_pnl(t) for t in ts) if v is not None]
        nr2 = [v for v in (net_r(t) for t in ts) if v is not None]
        bucket_net = len(n2) == len(ts) and len(nr2) == len(ts)
        w2 = sum(1 for g in g2 if g > 0)
        nw2 = sum(1 for v in n2 if v > 0)
        buckets.append(
            StrategyBucket(
                strategy_id=sid,
                n=len(ts),
                win_rate=round(w2 / len(g2), 4) if g2 else None,
                avg_gross_r=round(sum(r2) / len(r2), 4) if r2 else None,
                total_gross_krw=round(sum(g2), 2) if g2 else 0.0,
                net_win_rate=round(nw2 / len(n2), 4) if bucket_net else None,
                avg_net_r=round(sum(nr2) / len(nr2), 4) if bucket_net else None,
                total_net_krw=round(sum(n2), 2) if bucket_net else None,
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
        net_available=net_available,
        net_wins=net_wins,
        net_losses=net_losses,
        net_win_rate=round(net_wins / len(nets), 4) if net_available else None,
        total_net_krw=round(sum(nets), 2) if net_available else None,
        avg_net_r=round(sum(net_rs) / len(net_rs), 4) if net_available else None,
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
    "DailyRealizedPoint",
    "ShadowTradeSummary",
    "StrategyBucket",
    "daily_realized_series",
    "entry_date",
    "exit_date",
    "exit_reason_distribution",
    "gross_pnl",
    "gross_r",
    "load_shadow_closed_trade_build_result_with_malformed",
    "load_shadow_closed_trades",
    "load_shadow_closed_trades_with_malformed",
    "mfe_mae_summary",
    "net_pnl",
    "net_r",
    "summarize_shadow_trades",
]
