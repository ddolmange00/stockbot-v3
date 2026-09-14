"""Pure embed-dict formatters for the read-only ops commands (P8-4).

Same pattern as discord_scan_formatter: build plain discord.Embed-compatible dicts so formatting
is unit-testable without discord. All read-only / display — these render thesis, health, and paper
P&L SUMMARIES; none of them carries or implies an order. The bot process reads shared/ files
directly (no v3_trader / dashboard import) so the process boundary stays one-way.
"""
from __future__ import annotations

from collections.abc import Mapping
from typing import Any

from stockbot.learning.measurement.shadow_trade_summary import ShadowTradeSummary
from stockbot.scenario.thesis_store import ThesisRecord, ThesisState
from stockbot.shared.contracts.dashboard_state import SystemStatus
from stockbot.strategies.engine_registry import (
    ENGINE_REGISTRY,
    EngineRole,
    EngineToggleConfig,
)

__all__ = [
    "format_engines_embed",
    "format_health_embed",
    "format_health_offline",
    "format_journal_embed",
    "format_pnl_embed",
    "format_watchlist_embed",
]

# How each engine role feeds trading — the answer to 대표님 비전 ② "언제 어떻게 참고".
_ROLE_LABEL = {
    EngineRole.ENTRY_SETUP: "진입셋업(playbook+레벨)",
    EngineRole.CONTEXT: "측정 컨텍스트(태그)",
    EngineRole.COHORT_AXIS: "측정 분류축",
    EngineRole.INFRA: "펀넬 인프라",
}

_FIELD_VALUE_MAX = 1024
_FIELD_NAME_MAX = 256
_MAX_FIELDS = 25

# READY before WATCHING before RETIRED; within a state, more days tracked first.
_STATE_ORDER = {ThesisState.READY: 0, ThesisState.WATCHING: 1, ThesisState.RETIRED: 2}


def _won(x: float) -> str:
    return f"{x:,.0f}"


def _pct(x: float | None) -> str:
    """R7-D3: percent display, honest '—' when the producer left it None (never a fabricated 0)."""
    return f"{x:.1f}%" if x is not None else "—"


def _armed(x: bool | None) -> str:
    """R7-D3: tri-state arm display — armed / off / unknown('—', producer didn't set it)."""
    if x is None:
        return "—"
    return "🔴 무장" if x else "⚪ off"


def format_watchlist_embed(records: Mapping[str, ThesisRecord], *, top: int = 15) -> dict:
    """List tracked theses (READY/WATCHING first). LABEL ONLY — READY is not a buy signal."""
    live = [r for r in records.values() if r.state is not ThesisState.RETIRED]
    live.sort(key=lambda r: (_STATE_ORDER.get(r.state, 9), -r.days_tracked, r.symbol))
    shown = live[: max(0, min(top, _MAX_FIELDS))]
    fields = [
        {
            "name": f"{r.symbol} · {r.state.value} · {r.days_tracked}일"[:_FIELD_NAME_MAX],
            "value": (r.thesis_text or "—")[:_FIELD_VALUE_MAX],
        }
        for r in shown
    ]
    return {
        "title": "👁️ 워치리스트 (관찰 thesis — 매수 신호 아님)",
        "description": f"활성 {len(live)}건 (READY/WATCHING) · 표시 {len(fields)}",
        "color": 0x4CAF50,
        "fields": fields,
    }


def format_journal_embed(record: ThesisRecord) -> dict:
    """One symbol's thesis detail: state, days, text, recent score points."""
    fields = [
        {"name": "상태", "value": f"{record.state.value} · {record.days_tracked}일 추적"},
        {"name": "thesis", "value": (record.thesis_text or "—")[:_FIELD_VALUE_MAX]},
        {
            "name": "추적 기간",
            "value": f"{record.first_seen} → {record.last_seen}",
        },
    ]
    if record.score_history:
        recent = record.score_history[-5:]
        lines = [
            f"{sp.trading_date}: rank {sp.rank} (ctx {sp.context_score:.1f})"
            for sp in recent
        ]
        fields.append({"name": "최근 스코어", "value": "\n".join(lines)[:_FIELD_VALUE_MAX]})
    return {
        "title": f"📓 {record.symbol} 저널"[:_FIELD_NAME_MAX],
        "description": "관찰 기록 (매수 신호 아님)",
        "color": 0x4CAF50,
        "fields": fields,
    }


def format_health_embed(status: SystemStatus) -> dict:
    """Loop/kill-switch/data-quality/PnL health from dashboard.json (read-only)."""
    loop = "🟢 가동" if status.loop_running else "🔴 정지"
    kill = (
        f"🛑 ACTIVE ({status.kill_switch_reason or '?'})"
        if status.kill_switch_active
        else "✅ inactive"
    )
    fields = [
        {"name": "루프", "value": loop},
        {"name": "킬스위치", "value": kill},
        {"name": "데이터품질", "value": status.data_quality},
        {"name": "브로커", "value": status.broker_connection},
        {"name": "당일 P&L", "value": f"{_won(status.daily_pnl_krw)} 원"},
        {"name": "KIS콜/분", "value": str(status.kis_calls_per_min)},
        # R7-D3: 거버너 상태. 생산자가 값을 안 실으면 '—'(honest blank, 날조 0).
        {"name": "총노출·히트·DD", "value": (
            f"{_pct(status.gross_exposure_pct)} · {_pct(status.portfolio_heat_pct)} · "
            f"{_pct(status.cumulative_drawdown_pct)}"
        )},
        {"name": "auto-kill", "value": _armed(status.auto_kill_armed)},
    ]
    return {
        "title": "🩺 시스템 헬스",
        "description": f"업데이트: {status.updated_at_utc or '—'}",
        "color": 0x2196F3 if status.loop_running else 0x9E9E9E,
        "fields": fields,
    }


def format_health_offline() -> dict:
    """Honest 'loop not running / no state file' health embed."""
    return {
        "title": "🩺 시스템 헬스",
        "description": "⚪ 루프 상태 파일 없음 (트레이더 미가동 또는 dashboard.json 부재)",
        "color": 0x9E9E9E,
        "fields": [],
    }


def format_engines_embed(toggle: EngineToggleConfig) -> dict:
    """List all scanner engines grouped by role, with on/off state. 대표님 비전 ②: 각 엔진이 무슨
    패턴을 검출하고(pattern) 어떻게 참고되는지(role) + 켜짐/꺼짐(toggle)을 한눈에. display-only.

    ⚠️ 모든 엔진은 측정-전 가중 0(family_scores={}) — '켜짐'은 vote/태그/레벨 생성을 뜻하지 랭킹/진입
    가중이 붙는다는 뜻이 아니다(원칙 G). 진입 셋업(ENTRY_SETUP)만 playbook/레벨을 watcher에 제공한다.
    """
    # group by role in a stable order
    order = [EngineRole.ENTRY_SETUP, EngineRole.CONTEXT, EngineRole.COHORT_AXIS, EngineRole.INFRA]
    fields = []
    enabled_n = sum(1 for s in ENGINE_REGISTRY if toggle.is_enabled(s.name))
    for role in order:
        specs = [s for s in ENGINE_REGISTRY if s.role is role]
        if not specs:
            continue
        lines = []
        for s in specs:
            mark = "✅" if toggle.is_enabled(s.name) else "⛔"
            lines.append(f"{mark} `{s.name}` — {s.pattern}")
        value = "\n".join(lines)
        fields.append({
            "name": _ROLE_LABEL.get(role, role.value)[:_FIELD_NAME_MAX],
            "value": value[:_FIELD_VALUE_MAX],
        })
    disabled_n = len(ENGINE_REGISTRY) - enabled_n
    return {
        "title": "🔧 스캐너 엔진 (on/off·역할·패턴)",
        "description": (
            f"총 {len(ENGINE_REGISTRY)} · 켜짐 {enabled_n} · 꺼짐 {disabled_n}. "
            "✅=태그 생성·⛔=꺼짐. 모두 측정-전 가중 0(원칙 G)."
        ),
        "color": 0x7E57C2,
        "fields": fields[:_MAX_FIELDS],
    }


def format_pnl_embed(summary: ShadowTradeSummary) -> dict:
    """Summarize Gen2 shadow(counterfactual) 매매 성과 — 청산 건수·net/gross P&L·R·전략별.

    소스 = ``shared/logs/counterfactual/trade_events*.jsonl``(D0 shadow) → ``build_closed_trades``
    멱등 페어링(FIFO 는 이미 수행) → :func:`summarize_shadow_trades`. 옛 Gen1 페이퍼 로그(死·부재
    파일 → 영구 빈값)를 대체(R7-D2). net(commission/STT 차감)은 청산 시 영속된 attribution 에서
    직독 — ``net_available`` True 면 net 을 주 기준으로, gross 는 병기. net 불완전(legacy/mixed)이면
    gross fallback(라벨 명시). 정밀 시계열/KPI 는 대시보드(ShadowPerfReader)가 제공한다.
    """
    if summary.n_closed == 0 and summary.n_open == 0:
        return {
            "title": "💰 반사실(shadow) 매매 요약",
            "description": "체결 기록 없음 (봇 미가동 또는 진입 0).",
            "color": 0x9E9E9E,
            "fields": [],
        }
    use_net = summary.net_available
    wr_value = summary.net_win_rate if use_net else summary.win_rate
    r_value = summary.avg_net_r if use_net else summary.avg_gross_r
    wins = summary.net_wins if use_net else summary.wins
    losses = summary.net_losses if use_net else summary.losses
    basis = "net" if use_net else "gross fallback(net 불완전)"
    win_rate = f"{wr_value * 100:.0f}%" if wr_value is not None else "—"
    avg_r = f"{r_value:+.2f}R" if r_value is not None else "—"
    fields: list[dict[str, Any]] = [
        {
            "name": "청산 trade",
            "value": f"{summary.n_closed} (승 {wins} · 패 {losses}) · 오픈 {summary.n_open}",
        },
        {"name": f"승률 · 평균 {basis} R", "value": f"{win_rate} · {avg_r}"},
    ]
    if use_net:
        fields.append({"name": "누적 net P&L", "value": f"{_won(summary.total_net_krw)} 원"})
    fields.append({"name": "누적 gross P&L", "value": f"{_won(summary.total_gross_krw)} 원"})
    if summary.by_strategy:
        lines = []
        for b in summary.by_strategy[: _MAX_FIELDS]:
            rv = b.avg_net_r if use_net else b.avg_gross_r
            wrv = b.net_win_rate if use_net else b.win_rate
            pnl = b.total_net_krw if use_net else b.total_gross_krw
            r = f"{rv:+.2f}R" if rv is not None else "—"
            wr = f"{wrv * 100:.0f}%" if wrv is not None else "—"
            pnl_text = f"{_won(pnl)}원" if pnl is not None else "—"
            lines.append(
                f"`{b.strategy_id}` n={b.n} · {wr} · {r} · {pnl_text} · gross {_won(b.total_gross_krw)}원"
            )
        fields.append(
            {"name": f"전략별 ({basis} R)", "value": "\n".join(lines)[:_FIELD_VALUE_MAX]}
        )
    return {
        "title": "💰 반사실(shadow) 매매 요약",
        "description": f"Gen2 counterfactual TRADE_CLOSED 영속 P&L 집계 — {basis} 주 기준·gross 병기.",
        "color": 0xFF9800,
        "fields": fields,
    }
