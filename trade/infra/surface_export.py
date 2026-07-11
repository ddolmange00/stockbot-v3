"""Surface snapshot export producer (S6-A / D4).

The trade runner writes ONE durable JSON snapshot (``data/observe/surface_snapshot.json``)
that the operator surfaces (dashboard / discord / telegram) read DIRECTLY. The surface is a
pure CONSUMER of this file — it never imports the trade core and never touches the live loop's
in-tick state, so it renders even when the bot is OFF (통점 e: "봇 off 에도 표시"). This mirrors
the crypto ``crypto_dashboard_state`` pattern: the core periodically exports ONE snapshot; the web
app reads only that file (no DB, no cross-process coordination).

Sources are DURABLE stores read defensively (never raise):
  - watchlist        : ``WatchlistCurationStore`` (매일 감시할 종목 큐레이션 SSOT)
  - scenarios        : ``ScenarioQueueStore`` (진입 前 시나리오 — 2단 라벨·좌표·gap_reason·상태)
  - positions/perf   : ``RuntimeStateStore`` (관리 중 포지션 + daily realized P&L + peak equity)
  - candidates       : 최신 candidate export 파일(candidate.v1) 요약
  - system           : order/observe heartbeat liveness + kill-switch 상태

honest-blank vs broken-blank (D4 필드 규율)
-------------------------------------------
각 섹션은 두 종류의 "빈 값"을 **구분**한다(원칙 D — 빈칸이 '정상 대기'인지 '고장'인지 오도 금지):
  - honest-blank  : 소스는 정상 읽혔으나 아직 데이터가 없다 → ``blank_reason`` 에 사유 문자열,
                    ``error`` 는 None.
  - broken-blank  : 소스 읽기가 실패했다(손상/IO) → ``error`` 에 사유 문자열(사문 유실 방지).
소비자는 ``error`` 가 있으면 "고장 의심", ``blank_reason`` 만 있으면 "정상 0건"으로 렌더한다.

비밀값 0 (redaction)
--------------------
스냅샷은 **화이트리스트 필드만** 투영한다 — raw dict(env·candidate_view 등)를 통째로 직렬화하지
않는다. 계좌번호·앱키·토큰은 어떤 durable 소스에도 실리지 않고(candidate.v1·runtime_state 계약),
투영 필드에도 포함되지 않으므로 구조적으로 누출 불가(redaction 테스트가 강제).

read-only — 주문/리스크/정책 변경 0. export 전용.
"""
from __future__ import annotations

from datetime import datetime
from pathlib import Path
from typing import Any

from trade.entry.scenario_queue import ScenarioQueueStore, ScenarioStoreError
from trade.infra.runtime.heartbeat import heartbeat_age_seconds, read_heartbeat
from trade.infra.runtime.run_mode import RunMode, resolve_partition
from trade.manage.models import Position, PositionState
from trade.manage.position_store import RuntimeStateStore, StateStoreError
from trade.risk.kill_switch import read_active as read_kill_active
from trade.shared.contracts.dashboard_state import PositionView
from trade.shared.paths import (
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    scenario_queue_path,
    surface_snapshot_path,
    watchlist_path,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import utc_now, utc_now_iso
from trade.strategy.watchlist import WatchlistCurationStore, WatchlistStoreError

log = get_logger(__name__)

SURFACE_SNAPSHOT_SCHEMA = "surface_snapshot.v1"

# heartbeat liveness 임계(초): 이보다 오래된 heartbeat = loop 사망 추정. 러너 export 주기(기본 10s)의
# 몇 배 여유 — 잠깐의 tick 지연을 사망으로 오판하지 않게(관측 전용·trade-inert).
_HEARTBEAT_ALIVE_MAX_AGE_SEC = 90.0
# 후보 요약에 실을 상위 종목 수(표면 상단 미리보기 — 전체 랭킹은 candidate 파일 직독 소관).
_CANDIDATE_TOP_N = 20

# TP1 이 이미 실행된 것으로 볼 수 있는 durable 포지션 상태(RUNNER 는 TP2 후). display-only 파생.
_TP1_DONE_STATES = frozenset({PositionState.TP1_LOCKED, PositionState.RUNNER})


def _resolve_trade_mode(settings: Any) -> str:
    return (settings.get("TRADE_MODE", "shadow") or "shadow").strip().lower()


def _resolve_run_mode(settings: Any, trade_mode: str) -> RunMode:
    """durable state 파티션을 고르는 RunMode. 러너/루프의 매핑을 미러한다(shadow=observe→COUNTERFACTUAL,
    live=order→ KIS_ENV=prod 면 LIVE, 아니면 PAPER). state 를 READ 만 하므로 파티션 sentinel 은 만지지
    않는다(순수 경로 산술 :func:`resolve_partition`)."""
    if trade_mode == "live":
        env = (settings.get("KIS_ENV", "") or "").strip().lower()
        return RunMode.LIVE if env == "prod" else RunMode.PAPER
    return RunMode.COUNTERFACTUAL


# ── 순수 섹션 빌더(로드된 데이터 → contract 조각·단위테스트 가능) ─────────────────────────


def _position_view_dict(p: Position) -> dict[str, Any]:
    """durable Position → PositionView.to_dict()(DashboardState 정합). 라이브 MTM(current_price/r_now/
    mfe_r/mae_r)은 durable state 에 없으므로 None honest-blank(날조 0). tp1_done 은 상태에서 파생."""
    return PositionView(
        trade_id=p.run_id,
        symbol=p.symbol,
        entry_price=p.entry_price,
        current_price=None,      # durable state carries no live mark (honest blank)
        r_now=None,
        mfe_r=None,
        mae_r=None,
        active_sl=p.current_stop,
        tp1_done=p.state in _TP1_DONE_STATES,
        position_state=p.state.value,
        next_action="",          # no in-tick proposed action in durable state (honest blank)
        strategy_id=p.strategy_id,
        playbook=None,           # Position carries no playbook label (honest blank)
    ).to_dict()


def build_positions_section(positions: list[Position]) -> dict[str, Any]:
    """관리 중 포지션 섹션(DashboardState PositionView 정합). 빈 목록 = honest-blank(보유 0건)."""
    rows = [_position_view_dict(p) for p in positions]
    return {
        "rows": rows,
        "blank_reason": None if rows else "관리 중 포지션 0건(정상 — 진입 전/청산 완료).",
        "error": None,
    }


def build_performance_section(
    daily_realized_pnl_krw: float,
    realized_pnl_date: str,
    peak_equity_krw: float,
    open_position_count: int,
) -> dict[str, Any]:
    """durable realized P&L / peak equity / 보유 수 요약. 라이브 MTM/equity 는 durable state 에 없어
    제외(honest — 표면은 realized 만 신뢰). ``realized_pnl_date`` 빈 문자열 = 아직 미기록(cold)."""
    return {
        "daily_realized_pnl_krw": daily_realized_pnl_krw,
        "realized_pnl_date": realized_pnl_date or None,
        "peak_equity_krw": peak_equity_krw if peak_equity_krw > 0.0 else None,
        "open_position_count": open_position_count,
        "blank_reason": (
            None if realized_pnl_date else "당일 realized P&L 미기록(cold — 첫 청산 전)."
        ),
        "error": None,
    }


def _scenario_view(rec: Any) -> dict[str, Any]:
    """ScenarioRecord → 표면 투영(2단 라벨·좌표·gap_reason·상태). candidate_view(opaque)는 제외."""
    return {
        "scenario_id": rec.scenario_id,
        "symbol": rec.symbol,
        "playbook": rec.playbook,
        "archetype": rec.archetype.value,
        "state": rec.state.value,
        "style": rec.style,
        # 2단 라벨(D3): 1차=어떤 스캔 전략이 뽑았나, 2차=어떤 진입 대기.
        "scan_strategy": rec.scan_strategy,
        "entry_strategy": rec.entry_strategy,
        # 시나리오 좌표(롱-온리: stop < entry2 <= entry1 < target).
        "entry1": rec.entry1,
        "entry2": rec.entry2,
        "stop": rec.stop,
        "target": rec.target,
        "zone_lo": rec.zone_lo,
        "zone_hi": rec.zone_hi,
        "scenario_gap_reason": rec.scenario_gap_reason,
        "expires_at": rec.expires_at,
    }


def build_scenarios_section(watching: list[Any], entered: list[Any]) -> dict[str, Any]:
    """진입 前(WATCH/APPROACH/TRIGGERED) + 진입 後(ENTERED_*) 시나리오 섹션."""
    w = [_scenario_view(r) for r in watching]
    e = [_scenario_view(r) for r in entered]
    return {
        "watching": w,
        "entered": e,
        "blank_reason": (
            None if (w or e) else "시나리오 큐 0건(정상 — 스캔 후보 미적재/전부 만료)."
        ),
        "error": None,
    }


def build_watchlist_section(records: dict[str, Any]) -> dict[str, Any]:
    """워치리스트 큐레이션 섹션. active 레코드만 표면(제거된 것은 소비자 관심 밖). 등록순 안정."""
    rows = [rec.to_dict() for rec in records.values() if getattr(rec, "active", False)]
    return {
        "rows": rows,
        "blank_reason": (
            None if rows else "워치리스트 등록 0건(정상 — 자동/수동 등록 전)."
        ),
        "error": None,
    }


def build_candidates_section(doc: dict[str, Any] | None, source_file: str | None) -> dict[str, Any]:
    """최신 candidate export(candidate.v1) 요약 섹션. 화이트리스트 필드만 투영(비밀값 구조적 배제)."""
    if doc is None:
        return {
            "latest_file": None,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "blank_reason": "최신 스캔 후보 파일 없음(정상 — 스캔 전/장전).",
            "error": None,
        }
    raw = doc.get("candidates")
    cands = raw if isinstance(raw, list) else []
    top: list[dict[str, Any]] = []
    for c in cands[:_CANDIDATE_TOP_N]:
        if not isinstance(c, dict):
            continue
        top.append(
            {
                "rank": c.get("rank"),
                "symbol": str(c.get("symbol") or ""),
                "context_score": c.get("context_score"),
            }
        )
    return {
        "latest_file": source_file,
        "created_at_utc": doc.get("created_at_utc"),
        "count": len(cands),
        "top": top,
        "blank_reason": None if cands else "최신 스캔 결과 후보 0건.",
        "error": None,
    }


def build_system_section(
    state_root: str | Path,
    *,
    mode: str,
    env: str,
    now: datetime,
) -> dict[str, Any]:
    """order/observe heartbeat liveness + kill-switch 상태 섹션. heartbeat read 는 total(never raise);
    kill read 는 fail-SAFE ACTIVE(손상 → active=True). loop liveness = heartbeat age < 임계."""
    loops: dict[str, Any] = {}
    any_alive = False
    for loop in ("order", "observe"):
        hb = read_heartbeat(state_root, loop)
        age = heartbeat_age_seconds(hb, now=now) if hb is not None else None
        alive = age is not None and age <= _HEARTBEAT_ALIVE_MAX_AGE_SEC
        any_alive = any_alive or alive
        loops[loop] = {
            "present": hb is not None,
            "age_sec": age,
            "alive": alive,
            "status": hb.get("status") if isinstance(hb, dict) else None,
            "tick": hb.get("tick") if isinstance(hb, dict) else None,
        }
    kill_path = (Path(state_root) / "kill_switch.json").resolve()
    kill_active = read_kill_active(kill_path)  # fail-SAFE ACTIVE on a damaged switch (total)
    kill_reason: str | None = None
    if kill_active:
        # Best-effort reason lookup — a corrupt kill file still trips ACTIVE above, so the reason read
        # must never raise out of the snapshot build (a damaged switch is surfaced as active w/o reason).
        try:
            raw = read_json_or_none(kill_path)
        except (OSError, ValueError):
            raw = None
        if isinstance(raw, dict):
            r = raw.get("reason")
            kill_reason = str(r) if r is not None else None
    return {
        "loop_running": any_alive,
        "loops": loops,
        "kill_switch_active": kill_active,
        "kill_switch_reason": kill_reason,
        "mode": mode,
        "env": env,
        "error": None,
    }


# ── 방어적 소스 리더(broken → error 섹션·never raise) ─────────────────────────────


def _read_positions_and_performance(state_dir: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    try:
        state = RuntimeStateStore(state_dir).load()
    except StateStoreError as exc:
        broken = {"rows": [], "blank_reason": None, "error": f"runtime_state 손상: {exc}"[:300]}
        broken_perf = {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "blank_reason": None,
            "error": f"runtime_state 손상: {exc}"[:300],
        }
        return broken, broken_perf
    positions = list(state.positions.values())
    perf = build_performance_section(
        state.daily_realized_pnl_krw,
        state.realized_pnl_date,
        state.peak_equity_krw,
        open_position_count=len(positions),
    )
    return build_positions_section(positions), perf


def _read_scenarios(state_dir: Path) -> dict[str, Any]:
    try:
        store = ScenarioQueueStore(scenario_queue_path(state_dir))
        watching = store.records_watching()
        entered = store.records_pending_reconcile()
    except ScenarioStoreError as exc:
        return {
            "watching": [],
            "entered": [],
            "blank_reason": None,
            "error": f"시나리오 큐 손상: {exc}"[:300],
        }
    return build_scenarios_section(watching, entered)


def _read_watchlist(state_dir: Path) -> dict[str, Any]:
    try:
        records = WatchlistCurationStore(watchlist_path(state_dir)).load()
    except WatchlistStoreError as exc:
        return {"rows": [], "blank_reason": None, "error": f"워치리스트 손상: {exc}"[:300]}
    return build_watchlist_section(records)


def _read_latest_candidate(candidates_dir: Path, market: str) -> dict[str, Any]:
    try:
        files = sorted(
            (p for p in candidates_dir.glob(f"{market}_*.json") if p.is_file()),
            key=lambda p: p.name,
            reverse=True,
        )
    except OSError as exc:
        return {
            "latest_file": None,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "blank_reason": None,
            "error": f"후보 디렉토리 접근 실패: {exc}"[:300],
        }
    if not files:
        return build_candidates_section(None, None)
    latest = files[0]
    try:
        doc = read_json_or_none(latest)
    except (OSError, ValueError) as exc:
        return {
            "latest_file": latest.name,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "blank_reason": None,
            "error": f"후보 파일 손상: {exc}"[:300],
        }
    if not isinstance(doc, dict):
        return {
            "latest_file": latest.name,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "blank_reason": None,
            "error": "후보 파일이 JSON 객체가 아님.",
        }
    return build_candidates_section(doc, latest.name)


# ── 오케스트레이터(durable 소스 → 스냅샷 1개 atomic export) ──────────────────────────


def build_surface_snapshot(settings: Any, *, now: datetime | None = None) -> dict[str, Any]:
    """durable 소스를 읽어 표면 스냅샷 dict 를 조립(파일 쓰기 없음·단위테스트 진입점).

    각 섹션은 독립적으로 방어된다 — 한 소스가 손상돼도(error 섹션) 나머지는 정상 export 된다.
    """
    now = now or utc_now()
    trade_mode = _resolve_trade_mode(settings)
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    state_root = settings.get("SHARED_STATE_DIR", "shared/state") or "shared/state"
    state_dir = Path(settings.get("DATA_STATE_DIR", DATA_STATE_DIR))
    candidates_dir = Path(settings.get("SHARED_CANDIDATES_DIR", "shared/candidates"))
    market = settings.get("SCAN_MARKET", "KR") or "KR"

    run_mode = _resolve_run_mode(settings, trade_mode)
    partition = resolve_partition(run_mode, state_root=state_root, log_root=state_root)

    positions_section, performance_section = _read_positions_and_performance(partition.state_dir)
    return {
        "schema_version": SURFACE_SNAPSHOT_SCHEMA,
        "generated_at_utc": utc_now_iso(),
        "system": build_system_section(state_root, mode=trade_mode, env=env, now=now),
        "performance": performance_section,
        "positions": positions_section,
        "scenarios": _read_scenarios(state_dir),
        "watchlist": _read_watchlist(state_dir),
        "candidates": _read_latest_candidate(candidates_dir, market),
    }


def export_surface_snapshot(
    settings: Any, *, now: datetime | None = None, dest: str | Path | None = None
) -> Path:
    """표면 스냅샷을 조립해 ``data/observe/surface_snapshot.json`` 에 atomic-write. 쓴 경로 반환.

    ``dest`` 미지정 시 env(``DATA_OBSERVE_DIR``) 오버라이드된 observe dir 아래 기본 경로.
    """
    snapshot = build_surface_snapshot(settings, now=now)
    if dest is not None:
        out = Path(dest)
    else:
        observe_dir = settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR)
        out = surface_snapshot_path(observe_dir)
    write_json(out, snapshot)
    return out


__all__ = [
    "SURFACE_SNAPSHOT_SCHEMA",
    "build_candidates_section",
    "build_performance_section",
    "build_positions_section",
    "build_scenarios_section",
    "build_surface_snapshot",
    "build_system_section",
    "build_watchlist_section",
    "export_surface_snapshot",
]
