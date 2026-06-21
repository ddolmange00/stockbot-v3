"""Pure embed-dict formatters for the read-only ops commands (P8-4).

Same pattern as discord_scan_formatter: build plain discord.Embed-compatible dicts so formatting
is unit-testable without discord. All read-only / display — these render thesis, health, and paper
P&L SUMMARIES; none of them carries or implies an order. The bot process reads shared/ files
directly (no v3_trader / dashboard import) so the process boundary stays one-way.
"""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from typing import Any

from engine.shared.contracts.dashboard_state import SystemStatus
from v3_discord.scanner.engine_registry import (
    ENGINE_REGISTRY,
    EngineRole,
    EngineToggleConfig,
)
from v3_discord.scanner.thesis_store import ThesisRecord, ThesisState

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


def _num(d: Mapping[str, Any], key: str) -> float:
    v = d.get(key)
    try:
        f = float(v)  # type: ignore[arg-type]
    except (TypeError, ValueError):
        return 0.0
    return f if f == f and f not in (float("inf"), float("-inf")) else 0.0


def format_pnl_embed(fills: Sequence[Mapping[str, Any]]) -> dict:
    """Summarize paper fills (paper_order_log.jsonl). Counts + cumulative cash/cost facts.

    No FIFO trade pairing here (that is the dashboard's job) — this is an honest fill SUMMARY.
    Sign of net_cash_krw follows the producer (PaperFill); we sum it verbatim and label it as a
    cumulative cash-flow fact, not a computed realized P&L (which needs pairing).
    """
    n = len(fills)
    buys = sum(1 for f in fills if str(f.get("side", "")).upper() == "BUY")
    sells = n - buys
    net_cash = sum(_num(f, "net_cash_krw") for f in fills)
    costs = sum(
        _num(f, "commission_krw") + _num(f, "tax_krw") + _num(f, "slippage_krw")
        for f in fills
    )
    if n == 0:
        return {
            "title": "💰 페이퍼 체결 요약",
            "description": "체결 기록 없음 (관찰 단계 — 주문 0).",
            "color": 0x9E9E9E,
            "fields": [],
        }
    return {
        "title": "💰 페이퍼 체결 요약",
        "description": "FIFO 손익 매칭 아님 — 체결 사실 집계(대시보드가 정밀 손익 제공).",
        "color": 0xFF9800,
        "fields": [
            {"name": "체결 수", "value": f"{n} (매수 {buys} · 매도 {sells})"},
            {"name": "누적 net cash", "value": f"{_won(net_cash)} 원"},
            {"name": "누적 비용(수수료+세금+슬리피지)", "value": f"{_won(costs)} 원"},
        ],
    }
