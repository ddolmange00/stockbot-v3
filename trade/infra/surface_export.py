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

import math
import time as _time
from datetime import datetime
from pathlib import Path
from typing import Any

from trade.entry.scenario_intake import SCENARIO_INTAKE_SUMMARY_SCHEMA
from trade.entry.scenario_queue import ScenarioQueueStore, ScenarioStoreError
from trade.infra.runtime.heartbeat import heartbeat_age_seconds, read_heartbeat
from trade.infra.runtime.run_mode import RunMode, resolve_partition
from trade.manage.models import Position, PositionState
from trade.manage.position_store import RuntimeStateStore, StateStoreError
from trade.risk.kill_switch import read_active as read_kill_active
from trade.risk.kill_switch import read_pause_active
from trade.shared.contracts.dashboard_state import PositionView
from trade.shared.paths import (
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    intake_summary_path,
    marks_path,
    resolve_observe_dir,
    scenario_queue_path,
    sector_rs_snapshot_path,
    surface_snapshot_path,
    watch_marks_path,
    watchlist_path,
)
from trade.shared.quant.market_regime import effective_demote_axes, effective_manage_regime
from trade.shared.quant.risk_metrics import unrealized_r_multiple
from trade.shared.utils.atomic_json import (
    JsonStateRead,
    read_json_or_none,
    read_json_state,
    write_json,
)
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import parse_iso_or_none as _parse_iso
from trade.shared.utils.time_utils import utc_now, utc_now_iso
from trade.strategy.ranking.screeners import SCREENER_TAGS
from trade.strategy.scenario_template import TEMPLATE_BY_ID
from trade.strategy.strategy_spec import (
    resolve_strategy,
    resolve_strategy_id,
    select_primary_playbook,
)
from trade.strategy.trade_plan import resolve_target_policy
from trade.strategy.watchlist import WatchlistCurationStore, WatchlistStoreError

log = get_logger(__name__)

SURFACE_SNAPSHOT_SCHEMA = "surface_snapshot.v1"

# 반사실(shadow) book 영속 파일명. SSOT = trade.infra.runtime.shadow_lifecycle._BOOK_FILENAME
# (사설 상수라 import 하지 않고 로컬 사본 유지 — drift 는 test_surface_export.py 의 가드가 강제).
SHADOW_BOOK_FILENAME = "shadow_book.json"

# heartbeat liveness 임계(초): 이보다 오래된 heartbeat = loop 사망 추정. 러너 export 주기(기본 10s)의
# 몇 배 여유 — 잠깐의 tick 지연을 사망으로 오판하지 않게(관측 전용·trade-inert).
_HEARTBEAT_ALIVE_MAX_AGE_SEC = 90.0
# 후보 요약에 실을 상위 종목 수(표면 상단 미리보기 — 전체 랭킹은 candidate 파일 직독 소관).
_CANDIDATE_TOP_N = 20

# 스캐너 신선도 임계(분) — 스캐너(v3_discord)는 이 스냅샷에 heartbeat 를 싣지 않으므로 candidate 파일의
# created_at age 로 "가동/정지"를 단언하지 않고 색 힌트만 낸다(관측 가능한 사실만). scan_reader 에서 승계.
# ⚠️ 이 라벨의 의미 = **스캔 파이프라인 건강**(슬롯 스케줄상 최대 갭 11:30→익일 08:30 ≈ 21h 라
# 26h 내 = 파이프라인 정상)이지 "데이터가 신선하다"가 아니다 — 8h 전 스캔도 fresh 로 표기된다
# (감사 2026-07-17 지적). 데이터 신선도는 age_minutes/created_at 이 권위이며 대시보드는 그걸
# 1급으로 표기한다(W0 — freshness 색만으로 "방금" 오독 금지).
_SCAN_FRESH_MAX_MIN = 26 * 60   # pipeline-fresh = 당일~익일 세션 범위
_SCAN_RECENT_MAX_MIN = 90 * 60  # recent = 주말 갭(금→월 ~72h) 허용, 그 이상 = stale

# TP1 이 이미 실행된 것으로 볼 수 있는 durable 포지션 상태(RUNNER 는 TP2 후). display-only 파생.
_TP1_DONE_STATES = frozenset({PositionState.TP1_LOCKED, PositionState.RUNNER})

# 라이브가 마크(marks.json) 신선도 임계(분): 이보다 오래된 관측가 = "stale"(라이브 위장 방지·정직 표시).
# observe 루프는 활성 후보를 매 패스(수십초~1분) 재관측하므로, 마크가 이 임계를 넘으면 루프 정지/해당
# 심볼 폴링 이탈로 본다(관측 전용·색 힌트만 — 진입 게이트와 무관).
_MARK_STALE_MAX_MIN = 5.0

# 계획 stop(시나리오 rec.stop) vs 실행 stop(active_sl=resolve_stop_source_level+트레일) 괴리율(%) 강조 임계.
# 롱 raise-only 불변식 하에 트레일이 오르면 실행 stop >= 계획 stop 이라 양의 괴리는 정상(정보), 음의 괴리
# (실행 stop < 계획 stop)는 표시↔실행 발산 이상 신호(F2② 재발 감시). 이보다 큰 |괴리|를 시각 강조(색 힌트만).
_PLAN_STOP_DIVERGENCE_WARN_PCT = 1.0


def _situation_target(spec: Any, template_id: Any) -> tuple[str | None, str | None]:
    """StrategySpec + scenario_template_id → (situation, effective target_policy). 정적 레지스트리
    파생(cohort_report._situation_of 와 동일 조회 SSOT — resolve_strategy_id/resolve_strategy 레지스트리·
    신규 저장 0). spec None(미등록 전략) → (None, None) honest-skip; template 미상 → target_policy None.
    """
    if spec is None:
        return None, None
    situation = spec.situation
    tmpl = TEMPLATE_BY_ID.get(template_id) if isinstance(template_id, str) and template_id else None
    target_policy = resolve_target_policy(tmpl, situation) if tmpl is not None else None
    return situation, target_policy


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


# ── 공통 sanitizer / 스캐너 신선도 헬퍼(scan_reader 에서 승계 — candidate glob 리더 은퇴) ────────


def _finite(v: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(NaN/inf/비수치 → 스냅샷에 새어 JSON 을 깨지 않게)."""
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if f == f and f not in (float("inf"), float("-inf")) else None


def _age_minutes(created_iso: Any, now: datetime) -> float | None:
    dt = _parse_iso(created_iso)
    if dt is None:
        return None
    return round((now - dt).total_seconds() / 60.0, 1)


def scan_freshness(age_minutes: float | None) -> str:
    """스캐너 age(분) → fresh/recent/stale/unknown 색 힌트(하드 '정지' 단언 회피)."""
    if age_minutes is None:
        return "unknown"
    if age_minutes <= _SCAN_FRESH_MAX_MIN:
        return "fresh"
    if age_minutes <= _SCAN_RECENT_MAX_MIN:
        return "recent"
    return "stale"


# ── 순수 섹션 빌더(로드된 데이터 → contract 조각·단위테스트 가능) ─────────────────────────


def _position_view_dict(p: Position) -> dict[str, Any]:
    """durable Position → PositionView.to_dict()(DashboardState 정합·+situation/target_policy). 라이브
    MTM(current_price/r_now/mfe_r/mae_r)은 durable runtime_state 에 없으므로 None honest-blank(날조 0). situation 은
    strategy_id 재파생(레지스트리 SSOT)·template 부재라 target_policy None. tp1_done 은 상태에서 파생."""
    situation, target_policy = _situation_target(
        resolve_strategy_id(p.strategy_id) if p.strategy_id else None, None
    )
    view = PositionView(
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
    view["situation"] = situation
    view["target_policy"] = target_policy
    return view


def build_positions_section(positions: list[Position]) -> dict[str, Any]:
    """관리 중 포지션 섹션(DashboardState PositionView 정합). 빈 목록 = honest-blank(보유 0건)."""
    rows = [_position_view_dict(p) for p in positions]
    return {
        "rows": rows,
        "book_source": "runtime_state",  # live(order_loop) durable book — shadow 는 shadow_book 소스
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
        # 소스·손익기준 명시(원칙 J — book_source 로 gross/net 을 구분해 라벨 오도 차단): live 경로의
        # runtime_state 는 gross realized(비용 미차감). shadow 경로(build_shadow_performance_section)는 net.
        "book_source": "runtime_state",
        "pnl_basis": "gross",
        "blank_reason": (
            None if realized_pnl_date else "당일 realized P&L 미기록(cold — 첫 청산 전)."
        ),
        "error": None,
    }


# ── 반사실(shadow) book 소스 — observe loop 이 counterfactual 파티션에 쓴 shadow_book.json 직독 ─────
# lead 판정: shadow 모드의 관리 중 포지션/성과는 RuntimeStateStore(runtime_state.json — order_loop 소유)가
# 아니라 ShadowBook(shadow_book.json — observe loop 소유)에 산다. 여기서 그 영속 파일을 방어적으로 투영한다
# (계약 = shadow_lifecycle._persist 의 payload). ShadowBook 클래스를 import 하지 않는다(무거운 관리 그래프를
# 끌어오지 않고 화이트리스트 필드만 읽는다 — build_candidates_section 과 동형의 opaque-dict 투영).


def _shadow_position_view(rec: Any) -> dict[str, Any] | None:
    """shadow_book.json 의 한 position 레코드 → PositionView dict(+situation/target_policy). 파손=None(skip).

    last_seen_price 는 ShadowBook 이 매 priced 틱 갱신하는 **실관측가** 이므로 current_price 로 노출한다
    (runtime_state 경로와 달리 반사실 book 은 마크가 있어 honest — 날조 아님). R 지표는 book 의 존재 필드로
    산출한다: r_now = unrealized_r_multiple(last_seen, entry, per_share_risk)(SSOT = shadow_perf_reader 와 동일
    공식), mfe_r = max(0, R(high_water)), mae_r = min(0, R(low_water)). W6-S1b: low_water_price 가 shadow_book
    직렬화에 배선(shadow_lifecycle._serialize_position) → MAE 실소싱(구 레코드 부재 = honest-None 폴백)."""
    if not isinstance(rec, dict):
        return None
    pos = rec.get("position")
    if not isinstance(pos, dict):
        return None
    symbol = str(pos.get("symbol") or "")
    if not symbol:
        return None
    try:
        state = PositionState(str(pos.get("state")))
    except ValueError:
        return None
    entry = _finite(pos.get("entry_price"))
    if entry is None:
        return None
    per_share_risk = _finite(pos.get("per_share_risk"))
    last_seen = _finite(rec.get("last_seen_price"))
    mfe_raw = unrealized_r_multiple(_finite(pos.get("high_water_price")), entry, per_share_risk)
    # W6-S1b: low_water_price 직렬화 배선 → MAE 실소싱(mfe 동형·min(0,·) floor·부재 시 None honest-blank).
    mae_raw = unrealized_r_multiple(_finite(pos.get("low_water_price")), entry, per_share_risk)
    sid = str(pos.get("strategy_id")) if pos.get("strategy_id") is not None else None
    situation, target_policy = _situation_target(
        resolve_strategy_id(sid) if sid else None, None  # 포지션엔 template_id 부재 → target_policy None
    )
    view = PositionView(
        trade_id=str(rec.get("trade_id") or pos.get("run_id") or ""),
        symbol=symbol,
        entry_price=entry,
        current_price=last_seen,  # 반사실 book 의 마지막 관측가(honest)
        r_now=unrealized_r_multiple(last_seen, entry, per_share_risk),
        mfe_r=max(0.0, mfe_raw) if mfe_raw is not None else None,
        mae_r=min(0.0, mae_raw) if mae_raw is not None else None,  # W6-S1b: 실소싱(부재=None honest-blank)
        active_sl=_finite(pos.get("current_stop")),
        tp1_done=state in _TP1_DONE_STATES,
        position_state=state.value,
        next_action="",
        strategy_id=sid,
        playbook=None,
    ).to_dict()
    view["situation"] = situation
    view["target_policy"] = target_policy
    # 슬라이스 D(§5-D): 마지막 manage 판정이 **실소비한** forecast attribution 화이트리스트 투영
    # (shadow_lifecycle 이 ManageResult.forecast_trace 를 스탬프 — 표면 재계산 0·없는 사실 생성 금지).
    # dict 아님/부재 = None(honest 미표시 — 구 book·conviction off).
    _tr = rec.get("last_forecast")
    view["forecast_trace"] = _tr if isinstance(_tr, dict) else None
    return view


def build_shadow_positions_section(book: dict[str, Any]) -> dict[str, Any]:
    """반사실 book 의 진행 중 포지션 섹션(미체결 resting limit/사다리는 제외 — 아직 '보유' 아님)."""
    raw = book.get("positions")
    rows: list[dict[str, Any]] = []
    if isinstance(raw, dict):
        for rec in raw.values():
            view = _shadow_position_view(rec)
            if view is not None:
                rows.append(view)
    return {
        "rows": rows,
        "book_source": "shadow_book",
        "blank_reason": None if rows else "반사실(shadow) 보유 0건(정상 — 진입 전/청산 완료).",
        "error": None,
    }


def _empty_capital_halt() -> dict[str, Any]:
    return {"count": 0, "by_kind": {}, "most_recent": None}


def _equity_block(book: dict[str, Any]) -> dict[str, Any]:
    """book 파일의 ``equity`` 하위 블록(게이트 회계 영속 자리) — 부재/손상이면 빈 dict.

    ``ShadowBook._persist`` 는 회계 계열(realized·peak·anchor·capital_halt_episodes·
    journal_emit_*)을 **전부 이 하위 블록에** 쓴다. 최상위에서 찾으면 영원히 빈 값을 읽는다
    (2026-07-20 실사고: 요약기가 최상위를 읽어 would-halt 패널이 항상 count 0 이었고, 테스트
    픽스처가 프로덕션 중첩을 재현하지 않아 통과했다 — 배치를 읽는 코드는 배치를 아는 테스트로만
    잠긴다).
    """
    eq = book.get("equity")
    return eq if isinstance(eq, dict) else {}


def capital_halt_summary(book: dict[str, Any]) -> dict[str, Any]:
    """would-have-halted 마커(``capital_halt_episodes``) 요약 — shadow 표본수집기가 "live 였다면 여기서
    그날 매매를 멈췄다"를 기록한 것(자본보존 한도 breach: daily_loss·cumulative_dd).

    **차단이 아니다**: record 모드에서 shadow 는 계속 매매하고 이 마커만 남긴다(SH-4.2b 표본 수집기 —
    raw 계열은 표본 최대, 이 마커로 live-halt 파리티 재구성). operator 가 보는 미러 신호이지 결정이
    아니다([[feedback-dashboard-mirror-only-20260719]]). 부재/손상 = honest-empty(count 0·날조 0)."""
    raw = _equity_block(book).get("capital_halt_episodes")
    eps = [e for e in raw if isinstance(e, dict)] if isinstance(raw, list) else []
    by_kind: dict[str, int] = {}
    latest: dict[str, Any] | None = None
    latest_at = ""
    for e in eps:
        kind = e.get("kind")
        if isinstance(kind, str) and kind:
            by_kind[kind] = by_kind.get(kind, 0) + 1
        at = e.get("at")
        if isinstance(at, str) and at > latest_at:  # ISO8601 은 사전순 = 시간순
            latest_at = at
            latest = {
                "kind": kind if isinstance(kind, str) and kind else None,
                "at": at,
                "value_pct": _finite(e.get("value_pct")),
                "limit_pct": _finite(e.get("limit_pct")),
            }
    return {"count": len(eps), "by_kind": by_kind, "most_recent": latest}


def _empty_journal_health(*, tracking_status: str = "UNKNOWN") -> dict[str, Any]:
    return {
        "tracking_status": tracking_status,
        "emit_failure_total": None,
        "sample_count": 0,
        "most_recent": None,
        "restore_corruption_total": 0,
    }


def journal_health_summary(book: dict[str, Any]) -> dict[str, Any]:
    """원장(trade event) 기록 실패 요약 — SH-7.3 안정성 "누락 event" 축의 미러.

    emit 실패 = 그 이벤트가 원장에 **영원히 없다** → 측정 기반이 손상된다. 0 이 아닌 값은 "net-R·
    승격 판정의 기반을 그대로 믿으면 안 된다"는 신호다.

    **정밀도 주의(적대검수 T6)**: 이 수치는 "손실 거래 수"가 아니라 **방향성 경보**(0/비0)다. 결과가
    이벤트 타입마다 다르기 때문이다 — ENTRY_SNAPSHOT 실패만 ``build_closed_trades`` 페어링에서 그
    trade 가 실제로 빠지고(`closed_trade_builder.py` ENTRY 부재 skip), TRADE_CLOSED 실패는 OPEN
    고착, FILL 실패는 체결 회계 열화다. 소비자가 lost-trade count 로 읽으면 오독.

    ``emit_failure_total`` 은 단조 총계(표본 리스트의 200개 캡과 무관 — 캡이 누락률 분자를
    과소계상하면 안 된다). ``sample_count`` 는 진단 표본 수라 총계보다 작을 수 있다.
    부재/손상 = honest-empty(0·날조 0).
    """
    eq = _equity_block(book)
    raw = eq.get("journal_emit_failures")
    samples = [e for e in raw if isinstance(e, dict)] if isinstance(raw, list) else []
    total = eq.get("journal_emit_failure_total")
    has_samples = "journal_emit_failures" in eq
    has_total = "journal_emit_failure_total" in eq
    samples_valid = isinstance(raw, list) and all(isinstance(e, dict) for e in raw)
    total_valid = isinstance(total, int) and not isinstance(total, bool) and total >= 0
    stored_status = eq.get("measurement_tracking_status")
    if stored_status in ("UNKNOWN", "BROKEN"):
        tracking_status = stored_status
    elif not has_samples and not has_total:
        tracking_status = "UNKNOWN"
    else:
        tracking_status = (
            "TRACKED"
            if has_samples and has_total and samples_valid and total_valid and total >= len(samples)
            else "BROKEN"
        )
    if not total_valid:
        total = len(samples) if (has_samples or has_total) else None
    latest: dict[str, Any] | None = None
    latest_at = ""
    for e in samples:
        at = e.get("at")
        if isinstance(at, str) and at > latest_at:  # ISO8601 사전순 = 시간순
            latest_at = at
            et = e.get("event_type")
            tid = e.get("trade_id")
            latest = {
                "event_type": et if isinstance(et, str) and et else None,
                "trade_id": tid if isinstance(tid, str) and tid else None,
                "at": at,
            }
    return {
        "tracking_status": tracking_status,
        "emit_failure_total": max(total, len(samples)) if isinstance(total, int) else None,
        "sample_count": len(samples),
        "most_recent": latest,
        "restore_corruption_total": (
            eq["restore_corruption_total"]
            if isinstance(eq.get("restore_corruption_total"), int)
            and not isinstance(eq.get("restore_corruption_total"), bool)
            and eq["restore_corruption_total"] >= 0
            else 0
        ),
    }


def book_persist_health_summary(book: dict[str, Any]) -> dict[str, Any]:
    """shadow book atomic 저장 실패 요약. 3회 연속 실패부터 신규 노출 degraded."""
    eq = _equity_block(book)
    raw = eq.get("book_persist_failures")
    samples = [e for e in raw if isinstance(e, dict)] if isinstance(raw, list) else []
    total = eq.get("book_persist_failure_total")
    if not isinstance(total, int) or isinstance(total, bool) or total < 0:
        total = len(samples)
    consecutive = eq.get("book_persist_consecutive_failures")
    if not isinstance(consecutive, int) or isinstance(consecutive, bool) or consecutive < 0:
        consecutive = 0
    latest = samples[-1] if samples else None
    return {
        "failure_total": max(total, len(samples)),
        "consecutive_failures": consecutive,
        "degraded": consecutive >= 3,
        "most_recent": (
            {
                "error": latest.get("error") if isinstance(latest.get("error"), str) else None,
                "at": latest.get("at") if isinstance(latest.get("at"), str) else None,
            }
            if latest is not None else None
        ),
    }


def build_shadow_performance_section(book: dict[str, Any], open_position_count: int) -> dict[str, Any]:
    """반사실 book 의 equity 블록(net realized P&L·peak equity) 성과 섹션.

    ShadowBook 은 KR 비용모델을 적용하므로 realized 는 **net**(runtime_state 의 gross 와 대비 — pnl_basis 로
    구분). ``realized_today_date`` 부재 = cold(첫 청산 전). ``capital_halt`` = would-halt 마커 요약(미러)."""
    eq = book.get("equity") if isinstance(book.get("equity"), dict) else {}
    realized_today = _finite(eq.get("realized_net_today_krw"))
    date_raw = eq.get("realized_today_date")
    realized_date = date_raw if isinstance(date_raw, str) and date_raw else None
    peak = _finite(eq.get("peak_equity_krw"))
    return {
        "daily_realized_pnl_krw": realized_today,
        "realized_pnl_date": realized_date,
        "peak_equity_krw": peak if (peak is not None and peak > 0.0) else None,
        "open_position_count": open_position_count,
        "book_source": "shadow_book",
        "pnl_basis": "net",  # 비용 차감 후(gross 아님 — runtime_state 경로와 구분)
        "capital_halt": capital_halt_summary(book),  # would-halt 마커(SH-4.2b·미러·차단 아님)
        "journal_health": journal_health_summary(book),  # 원장 기록 실패(SH-7.3 누락 event 축)
        "book_persist_health": book_persist_health_summary(book),
        "blank_reason": (
            None if realized_date else "당일 반사실 realized P&L 미기록(cold — 첫 청산 전)."
        ),
        "error": None,
    }


# W7-3: 시나리오 2-lane 축 도메인(대시보드 표시 분리). 심볼 출처(rec.origin)를 lane 으로 정규화한다.
# 방어 규칙(원칙 A·forward-compatible): origin 필드 부재(구 레코드)·미지 값 = "scan" lane 으로 접힌다 —
# 새 origin 도메인 값이 추가돼도 표면이 깨지지 않고 안전한 기본(스캔) lane 으로 fallback 한다.
_SCENARIO_LANES = ("scan", "watchlist")


def _scenario_lane(rec: Any) -> str:
    """rec.origin → 2-lane 축("watchlist" | "scan"). 부재/미지 값 = scan(하위·상위 호환)."""
    return "watchlist" if getattr(rec, "origin", "scan") == "watchlist" else "scan"


def _scenario_view(rec: Any, marks: dict[str, dict[str, Any]]) -> dict[str, Any]:
    """ScenarioRecord → 표면 투영(2단 라벨·좌표·gap_reason·template·상태·situation·lane). candidate_view 본체 제외.

    ``marks`` = observe 루프가 영속한 심볼→마크 레코드({price,asof,age,stale}) 맵. current_price 는 이 맵에서만
    온다(표면 무키·직접 조회 금지) — 부재(스캔 탈락·봇 off)면 None(정직한 blank). 마크 시각(asof/age/stale)을
    동반해 오래된 관측가를 '라이브'로 위장하지 않는다. situation/target_policy 는 playbook 재파생(레지스트리 SSOT).
    ``origin``(심볼 출처 raw) + ``lane``(정규화 축)을 각 행에 실어 소비자가 스캔/워치리스트 lane 으로 분리한다.
    """
    cv = getattr(rec, "candidate_view", None)
    template_id = getattr(cv, "scenario_template_id", None) if cv is not None else None
    mark = marks.get(rec.symbol)
    situation, target_policy = _situation_target(
        resolve_strategy(rec.playbook) if rec.playbook else None, template_id
    )
    return {
        # W7-3 2-lane 축(스캔 후보 vs 워치리스트 매매). origin = raw 출처(도메인 밖 값 정직 노출),
        # lane = 정규화(미지/부재 = scan). 기존 watching/entered 리스트는 보존(state 축과 직교).
        "origin": getattr(rec, "origin", "scan"),
        "lane": _scenario_lane(rec),
        "current_price": _mark_price(mark),
        "current_price_asof": mark.get("asof") if isinstance(mark, dict) else None,
        "current_price_age_min": mark.get("age_minutes") if isinstance(mark, dict) else None,
        "current_price_stale": mark.get("stale") if isinstance(mark, dict) else None,
        "situation": situation,
        "target_policy": target_policy,
        "scenario_id": rec.scenario_id,
        "symbol": rec.symbol,
        "created_at": getattr(rec, "created_at", "") or None,  # 신규/전일 잔존 구분(대시보드 큐 출처 표시)
        "playbook": rec.playbook,
        "archetype": rec.archetype.value,
        "state": rec.state.value,
        "style": rec.style,
        # 2단 라벨(D3): 1차=어떤 스캔 전략이 뽑았나, 2차=어떤 진입 대기.
        "scan_strategy": rec.scan_strategy,
        "entry_strategy": rec.entry_strategy,
        # ST6: ScenarioTemplate id (T01~T12) — 전투 양식 provenance.
        "scenario_template_id": template_id,
        # 시나리오 좌표(롱-온리: stop < entry2 <= entry1 < target).
        "entry1": rec.entry1,
        "entry2": rec.entry2,
        "stop": rec.stop,
        "target": rec.target,
        "zone_lo": rec.zone_lo,
        "zone_hi": rec.zone_hi,
        # EB-1 EntryBand 표시(구 레코드 best 부재 → worst 로 점 구간 표시).
        "entry1_best": (
            rec.entry1_best if getattr(rec, "entry1_best", None) is not None else rec.entry1
        ),
        "entry1_worst": rec.entry1,
        "entry2_best": (
            None
            if rec.entry2 is None
            else (
                rec.entry2_best
                if getattr(rec, "entry2_best", None) is not None
                else rec.entry2
            )
        ),
        "entry2_worst": rec.entry2,
        "plan_qty_leg1": rec.plan_qty_leg1,
        "plan_qty_leg2": rec.plan_qty_leg2,
        "plan_risk_krw": rec.plan_risk_krw,
        "scenario_gap_reason": rec.scenario_gap_reason,
        "expires_at": rec.expires_at,
    }


def _watchlist_lane_blank(watchlist_count: int | None) -> str:
    """워치 lane 0건 사유. 워치리스트 등록 수를 알면 "등록 0" vs "셋업 미성숙" 을 구분해 과단정을
    피한다(등록 0 = 셋업이 없는 게 아니라 감시 종목 자체가 없음). 등록 수 미지(None) = 중립 문구로
    하향(날조 금지)."""
    if watchlist_count is None:
        return "워치리스트 시나리오 0건(정상)."
    if watchlist_count <= 0:
        return "워치리스트 등록 0건(정상)."
    return "워치 종목 셋업 미성숙(정상 — 시나리오 미형성)."


def build_scenarios_section(
    watching: list[Any],
    entered: list[Any],
    marks: dict[str, dict[str, Any]] | None = None,
    *,
    watchlist_count: int | None = None,
) -> dict[str, Any]:
    """진입 前(WATCH/APPROACH/TRIGGERED) + 진입 後(ENTERED_*) 시나리오 섹션.

    ``marks`` = 심볼→마크 레코드 맵(observe 루프 영속). 각 행에 current_price(+asof/age/stale) 주입. None → 빈 맵.
    ``watchlist_count`` = 워치리스트 등록 종목 수(가용 시). 워치 lane 0건 사유의 과단정을 피하는 데만 쓴다
    (None = 미지 → 중립 문구). 스키마·랭킹·진입 무영향.
    """
    marks = marks or {}
    w = [_scenario_view(r, marks) for r in watching]
    e = [_scenario_view(r, marks) for r in entered]
    # W7-3: lane 별(스캔/워치리스트) honest-blank 사유. lane 은 watching+entered 를 통틀어 집계
    # (state 축과 직교) — 한 lane 이 두 리스트 어디에도 없으면 그 lane 은 0건(정상 대기). 기존
    # 통합 blank_reason(전체 0건)은 하위호환으로 보존한다.
    lane_counts = dict.fromkeys(_SCENARIO_LANES, 0)
    for row in (*w, *e):
        lane_counts[row["lane"]] = lane_counts.get(row["lane"], 0) + 1
    return {
        "watching": w,
        "entered": e,
        "lane_blank_reasons": {
            "scan": None if lane_counts["scan"] else "스캔 후보 시나리오 0건(정상).",
            "watchlist": (
                None if lane_counts["watchlist"]
                else _watchlist_lane_blank(watchlist_count)
            ),
        },
        "blank_reason": (
            None if (w or e) else "시나리오 큐 0건(정상 — 스캔 후보 미적재/전부 만료)."
        ),
        "error": None,
    }


def _plan_stop_by_symbol(scenarios_section: dict[str, Any]) -> dict[str, float]:
    """시나리오 섹션 → {symbol: 계획 stop}. entered(진입 후 원장 시나리오) 우선, watching 폴백 — 보유
    포지션의 소속 시나리오는 진입 후 entered 큐에 산다. 심볼당 첫 유한 stop 채택(부재/무효 skip)."""
    out: dict[str, float] = {}
    for key in ("entered", "watching"):
        for row in scenarios_section.get(key) or []:
            if not isinstance(row, dict):
                continue
            sym = row.get("symbol")
            if not (isinstance(sym, str) and sym) or sym in out:
                continue
            stop = _finite(row.get("stop"))
            if stop is not None:
                out[sym] = stop
    return out


def annotate_position_plan_stops(
    positions_section: dict[str, Any], scenarios_section: dict[str, Any]
) -> None:
    """포지션 행에 소속 시나리오의 계획 stop + 실행 stop 대비 괴리율(%)을 각인(R2 발산 감시·in-place).

    계획 stop = 시나리오 rec.stop(plan-time), 실행 stop = 행의 ``active_sl``(resolve_stop_source_level+트레일).
    두 값을 기존 스냅샷 필드 조합으로 조인(신규 durable 저장 0) — 표시↔실행 발산(과거 F2② 사고)을 화면에서
    가시화한다. 조인은 export 에서 1회 파생(프론트 크로스-패널 의존 회피 = 리더 이원화 없음). 미조인/무효 →
    ``plan_stop``=None honest-blank. 괴리율 = (active_sl - plan_stop)/plan_stop·100(양=트레일 상향 정상,
    음=실행 stop 이 계획보다 느슨 = 이상). ``plan_stop_divergent`` = |괴리| > 임계(시각 강조 색 힌트)."""
    rows = positions_section.get("rows")
    if not isinstance(rows, list):
        return
    plan_stops = _plan_stop_by_symbol(scenarios_section)
    for row in rows:
        if not isinstance(row, dict):
            continue
        plan_stop = plan_stops.get(row.get("symbol")) if isinstance(row.get("symbol"), str) else None
        active_sl = _finite(row.get("active_sl"))
        div_pct: float | None = None
        if plan_stop is not None and plan_stop > 0 and active_sl is not None:
            div_pct = (active_sl - plan_stop) / plan_stop * 100.0
        row["plan_stop"] = plan_stop
        row["plan_stop_divergence_pct"] = div_pct
        row["plan_stop_divergent"] = (
            div_pct is not None and abs(div_pct) > _PLAN_STOP_DIVERGENCE_WARN_PCT
        )


def _pause_reason(pause_path: Path) -> str | None:
    """entry_pause.json 의 reason(표시용·best-effort — 손상은 active 판정이 이미 보수 처리)."""
    try:
        raw = read_json_or_none(pause_path)
    except (OSError, ValueError):
        return None
    # OFF 전환 후 과거 reason을 남겨두는 파일 계약이므로, active=False인 상태에서
    # 사유를 표면에 노출하면 "진입 허용 + 일시정지 사유 표시"라는 모순이 된다.
    if (
        isinstance(raw, dict)
        and raw.get("active") is True
        and raw.get("reason") is not None
    ):
        return str(raw.get("reason"))
    return None


def _change_pct(current: float | None, observed: float | None) -> float | None:
    """등락율(%) = (현재-관측)/관측·100. 둘 중 하나라도 부재/비유한/관측≤0 → None(정직한 blank)."""
    if (
        current is None or observed is None
        or not math.isfinite(current) or not math.isfinite(observed)
        or observed <= 0
    ):
        return None
    return (current - observed) / observed * 100.0


def build_watchlist_section(
    records: dict[str, Any],
    marks: dict[str, dict[str, Any]] | None = None,
    eod_marks: dict[str, dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """워치리스트 큐레이션 섹션. active 레코드만 표면(제거된 것은 소비자 관심 밖). 등록순 안정.

    각 행에 시세 맥락 주입: ``observed_price``(등록시점 캡처가·레코드 영속) · ``current_price``(marks 라이브가·
    부재=blank) · ``change_pct``((현재-관측)/관측) · 마크 시각(``current_price_asof``/``_age_min``/``_stale``·오래된
    관측가 위장 방지). 소급 불가 레코드(구 스키마 capture_price 부재)는 정직한 blank.

    ``eod_marks`` = 스캔 큐레이션 훅이 universe bulk 에서 조인·영속한 워치 EOD 종가 맵
    (watch_marks_path — {symbol: {close, trading_date}}). 라이브 마크 부재 시 폴백:
    ``price_basis`` = "live" | "eod_close" | None 로 출처를 정직 표기(완료세션 종가를 라이브로
    위장하지 않음 — asof 는 그 거래일 문자열).
    """
    marks = marks or {}
    eod = eod_marks or {}
    rows = []
    for rec in records.values():
        if not getattr(rec, "active", False):
            continue
        row = rec.to_dict()
        observed = getattr(rec, "capture_price", None)
        mark = marks.get(rec.symbol)
        current = _mark_price(mark)
        if current is not None:
            row["price_basis"] = "live"
            row["current_price_asof"] = mark.get("asof") if isinstance(mark, dict) else None
            row["current_price_age_min"] = mark.get("age_minutes") if isinstance(mark, dict) else None
            row["current_price_stale"] = mark.get("stale") if isinstance(mark, dict) else None
        else:
            em = eod.get(rec.symbol)
            close = em.get("close") if isinstance(em, dict) else None
            if isinstance(close, (int, float)) and math.isfinite(close) and close > 0:
                current = float(close)
                row["price_basis"] = "eod_close"
                row["current_price_asof"] = em.get("trading_date")
            else:
                row["price_basis"] = None
                row["current_price_asof"] = None
            row["current_price_age_min"] = None
            row["current_price_stale"] = None
        row["observed_price"] = observed
        row["current_price"] = current
        row["change_pct"] = _change_pct(current, observed)
        rows.append(row)
    return {
        "rows": rows,
        "blank_reason": (
            None if rows else "워치리스트 등록 0건(정상 — 자동/수동 등록 전)."
        ),
        "error": None,
    }


def _broken_candidates_section(
    error: str, *, latest_file: str | None = None, state_dir: Path | None = None
) -> dict[str, Any]:
    """candidate 소스 손상 시의 candidates 섹션(status 필드는 None·error 로 사문 유실 방지).

    후보 파일 자체는 손상됐어도 시장 레짐(market_context)은 후보 파일과 독립 산출 가능(SH-8.9
    지수 캐시 폴백) — ``_read_market_context(None, state_dir)`` 로 동일 폴백 경로를 태운다.
    """
    return {
        "latest_file": latest_file,
        "created_at_utc": None,
        "count": 0,
        "top": [],
        "items": [],
        "strategy_vocab": list(SCREENER_TAGS),
        "trading_date": None,
        "scan_mode": None,
        "expires_at": None,
        "age_minutes": None,
        "freshness": "unknown",
        "top_score": None,
        "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
        "provenance": {"git_sha": None, "generator": None, "run_id": None},
        "market_context": _read_market_context(None, state_dir),
        "news_digest": [],
        "blank_reason": None,
        "error": error[:300],
    }


def build_candidates_section(
    doc: dict[str, Any] | None,
    source_file: str | None,
    *,
    now: datetime,
    state_dir: Path | None = None,
) -> dict[str, Any]:
    """최신 candidate export(candidate.v1) 요약 + 스캐너 status/provenance 섹션. 화이트리스트 필드만
    투영(비밀값 구조적 배제). 스캐너(v3_discord)는 heartbeat 를 안 실으므로 created_at age 로 freshness 색
    힌트만 낸다(가동/정지 단언 금지 — scan_reader 승계).

    ``state_dir`` = SH-8.9 시장 레짐 캐시 폴백 조회 루트(``_read_market_context`` 로 전달). 미지정
    (state_dir=None) 시 폴백 미조회 — 기존 byte-identical 거동(테스트 하위호환).
    """
    if doc is None:
        return {
            "latest_file": None,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "items": [],
            "strategy_vocab": list(SCREENER_TAGS),
            "trading_date": None,
            "scan_mode": None,
            "expires_at": None,
            "age_minutes": None,
            "freshness": "unknown",
            "top_score": None,
            "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
            "provenance": {"git_sha": None, "generator": None, "run_id": None},
            "market_context": _read_market_context(None, state_dir),
            "news_digest": [],
            "blank_reason": "최신 스캔 후보 파일 없음(정상 — 스캔 전/장전).",
            "error": None,
        }
    raw = doc.get("candidates")
    cands = raw if isinstance(raw, list) else []
    top: list[dict[str, Any]] = []
    items: list[dict[str, Any]] = []
    scores: list[float] = []
    for c in cands:
        if not isinstance(c, dict):
            continue
        cs = _finite(c.get("context_score"))
        if cs is not None:
            scores.append(cs)
        # 전략 카드 뷰(전 후보·화이트리스트 투영): 2단 라벨 + 타입 + 섹터 RS 태그.
        # scan_strategy 는 S3 SL1a(2026-07-11) 이후 파일만 실림 — 구파일 None = "미라벨" 카드로
        # 정직 표시(대시보드 소관). sector_rs_flag 는 engine_votes 문자열 태그에서 추출만(재계산 0).
        votes = c.get("engine_votes")
        vote_strs = {v for v in votes if isinstance(v, str)} if isinstance(votes, list) else set()
        sector_flag = (
            "LEADING" if "SECTOR_LEADING" in vote_strs
            else "LAGGING" if "SECTOR_LAGGING" in vote_strs
            else None
        )
        strategies = c.get("scan_strategies")
        types = c.get("candidate_types")
        tmpl_id = c.get("scenario_template_id")
        if tmpl_id is not None and not isinstance(tmpl_id, str):
            tmpl_id = None
        # situation/target_policy = primary playbook 재파생(select_primary_playbook → resolve_strategy →
        # 레지스트리 SSOT·신규 저장 0·producer 의 primary 선택과 동일 함수). allowed_playbooks 부재/미등록=None.
        raw_pbs = c.get("allowed_playbooks")
        allowed_pbs = [p for p in raw_pbs if isinstance(p, str)] if isinstance(raw_pbs, list) else []
        primary_pb = select_primary_playbook(allowed_pbs, style=c.get("style"))
        situation, target_policy = _situation_target(
            resolve_strategy(primary_pb) if primary_pb else None, tmpl_id
        )
        if len(top) < _CANDIDATE_TOP_N:
            # D3: top 표에 2단 라벨·template·섹터 직투영(대시보드 items 조인 불필요).
            top.append(
                {
                    "rank": c.get("rank"),
                    "symbol": str(c.get("symbol") or ""),
                    "context_score": c.get("context_score"),
                    "scan_strategy": c.get("scan_strategy"),
                    "entry_strategy": c.get("entry_strategy"),
                    "style": c.get("style"),
                    "board": c.get("board") if isinstance(c.get("board"), str) else None,
                    "sector_rs_flag": sector_flag,
                    "scenario_template_id": tmpl_id,
                    "situation": situation,
                    "target_policy": target_policy,
                    "approach_facts": _approach_facts_view(c),
                }
            )
        items.append(
            {
                "rank": c.get("rank"),
                "symbol": str(c.get("symbol") or ""),
                "context_score": c.get("context_score"),
                "scan_strategy": c.get("scan_strategy"),
                "scan_strategies": [s for s in strategies if isinstance(s, str)]
                if isinstance(strategies, list) else [],
                "entry_strategy": c.get("entry_strategy"),
                "candidate_types": [t for t in types if isinstance(t, str)]
                if isinstance(types, list) else [],
                "style": c.get("style"),
                # W0(대시보드): 후보 파일에 있던 board(KOSPI/KOSDAQ)가 여기서 드롭되고 있었다 —
                # 코스닥 bear_elevated 레짐에 후보를 귀속시키는 표시 축(오늘의 판 보드 분리).
                "board": c.get("board") if isinstance(c.get("board"), str) else None,
                "sector_rs_flag": sector_flag,
                "scenario_template_id": tmpl_id,
                "situation": situation,
                "target_policy": target_policy,
                "approach_facts": _approach_facts_view(c),
            }
        )
    dq = doc.get("data_quality") if isinstance(doc.get("data_quality"), dict) else {}
    prov = doc.get("provenance") if isinstance(doc.get("provenance"), dict) else {}
    stale = dq.get("stale_symbols")
    age = _age_minutes(doc.get("created_at_utc"), now)
    return {
        "latest_file": source_file,
        "created_at_utc": doc.get("created_at_utc"),
        "count": len(cands),
        "top": top,
        "items": items,
        # 전략 카드의 전체 어휘(검색식 15종 — 발화 0 전략도 빈 카드로 관측: 배치2 발화율 목표).
        # SSOT = trade.strategy.ranking.screeners.SCREENER_TAGS(레지스트리 파생·하드코딩 0).
        "strategy_vocab": list(SCREENER_TAGS),
        "trading_date": doc.get("trading_date"),
        "scan_mode": doc.get("scan_mode"),
        "expires_at": doc.get("expires_at"),
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "top_score": round(max(scores), 2) if scores else None,
        "data_quality": {
            "status": dq.get("status"),
            "provider": dq.get("provider"),
            "stale_symbol_count": len(stale) if isinstance(stale, list) else 0,
        },
        "provenance": {
            "git_sha": prov.get("git_sha"),
            "generator": prov.get("generator"),
            "run_id": prov.get("run_id"),
        },
        # W0(대시보드): 스캔 시점 시장 판 — 구 화이트리스트가 드롭하던 market_regime/market_context
        # 를 명시 투영(_read_market_context). 후보 파일이 원천이라 candidates 섹션 하위가 정직.
        "market_context": _read_market_context(doc, state_dir),
        # W2: 봇이 이 스캔에서 실참조한 뉴스(provenance.news_digest) — 표면은 재해석 없이 투영만.
        "news_digest": _read_news_digest(doc),
        "blank_reason": None if cands else "최신 스캔 결과 후보 0건.",
        "error": None,
    }


def _read_news_digest(doc: dict[str, Any]) -> list[dict[str, Any]]:
    """W2: provenance.news_digest 화이트리스트 투영 — 봇이 실참조한 기사만(표면 생성 0).

    행 단위 방어(손상 행 drop·부분 성공 허용)·제목 200자 클램프·tags 는 str 만. 부재/비-list →
    [](honest blank — 뉴스 provider 미배선/무참조 스캔·구파일).
    """
    prov = doc.get("provenance") if isinstance(doc.get("provenance"), dict) else {}
    raw = prov.get("news_digest")
    if not isinstance(raw, list):
        return []
    out: list[dict[str, Any]] = []
    for row in raw:
        if not isinstance(row, dict):
            continue
        # 구파일 방어: producer 정리 이전 스캔 파일의 하이라이트 마크업/엔티티도 표시 전 제거.
        import html as _html
        import re as _re
        title = _html.unescape(_re.sub(r"</?b>", "", str(row.get("title") or ""))).strip()
        symbol = str(row.get("symbol") or "").strip()
        if not title or not symbol:
            continue
        tags = row.get("tags")
        out.append(
            {
                "symbol": symbol,
                "rank": row.get("rank") if isinstance(row.get("rank"), int) else None,
                "title": title[:200],
                "published_at": row.get("published_at")
                if isinstance(row.get("published_at"), str) else None,
                "tags": [t for t in tags if isinstance(t, str)][:6]
                if isinstance(tags, list) else [],
                # 클릭 이동(owner) — http(s) 만 통과(표시층 주입 방어). 구파일(키 부재) = None.
                "url": row.get("url")
                if isinstance(row.get("url"), str)
                and row.get("url").startswith(("http://", "https://")) else None,
            }
        )
    return out


def _load_market_context_cache_fallback(state_dir: Path | None) -> dict[str, Any] | None:
    """SH-8.9: 스캔-비의존 폴백(저장된 지수 캐시로 재계산된 market_context) 직독. fail-soft {None}."""
    if state_dir is None:
        return None
    try:
        from trade.shared.paths import market_context_fallback_path

        raw = read_json_or_none(market_context_fallback_path(state_dir))
    except OSError:
        return None
    if not isinstance(raw, dict) or (raw.get("kospi") is None and raw.get("kosdaq") is None):
        return None
    return raw


def _market_context_is_empty(mc: dict[str, Any] | None) -> bool:
    """market_context 가 **실질적으로 비었는가**(키 부재뿐 아니라 빈 껍데기도 포함).

    ⚠️ 실사고(2026-07-22): SH-8.9 폴백이 ``mc is None`` 일 때만 발동해, 후보 파일이 **키는 있는데
    값이 전부 None 인 껍데기**(``{market_regime:None, kospi:{}, kosdaq:{}, ...}`` 7키)를 실었을 때
    폴백을 건너뛰고 그 껍데기를 그대로 화면에 투영했다. 폴백 파일은 바로 옆에서 정상 로드되는데도
    쓰이지 않아, owner 화면의 "오늘의 판"이 재기동 후에도 계속 빈칸이었다.

    판정 기준 = **board 레짐이 하나라도 실값을 갖는가**. `composite_regime` 이 두 board 모두 없으면
    표시할 판이 없는 것이므로 폴백을 태운다(있으면 스캔 산출이 항상 우선 — SH-8.9 설계 유지).
    """
    if not isinstance(mc, dict) or not mc:
        return True
    for board in ("kospi", "kosdaq"):
        node = mc.get(board)
        if isinstance(node, dict) and node.get("composite_regime"):
            return False
    return True


def _read_market_context(
    doc: dict[str, Any] | None, state_dir: Path | None = None
) -> dict[str, Any]:
    """W0(대시보드): 후보 파일 provenance 의 market_regime/market_context 를 표면 섹션으로 투영.

    감사(2026-07-17)의 최대 발견 — 봇은 board 별 레짐(composite_regime·trend/vol/flow metrics)과
    breadth 를 매일 완전하게 산출해 후보 파일에 싣는데, 표면 provenance 화이트리스트(3키)가 전부
    드롭해 대시보드가 "오늘의 판"을 그릴 수 없었다. 화이트리스트 **명시 투영**(원문 dict 통짜
    전달 금지 — 스키마 오염·비밀 누수 방지 규율 유지). 부재/비-dict → honest blank.
    cum 단위는 외부 교차 검증 완료(2026-07-18: 언론 "11거래일 연속 ~22조" = 일평균 ~2조 ↔
    cum20 -40.6조/20일 = -2.03조/일 부합 — 파서 버그 아닌 실제 시장).

    SH-8.9(owner 2026-07-22): 후보 파일에 market_context 가 아예 없을 때(스캔 미가동 — ``doc`` 가
    None 이거나 provenance 에 키 자체가 없을 때)만, 저장된 지수 캐시로 재계산된 폴백을 대신
    투영한다 — **후보 파일 산출이 있으면 그쪽이 항상 우선**(이 함수는 스캔 값이 이미 있으면 폴백을
    아예 조회하지 않는다). 폴백 사용 시 ``source.kind="index_cache_fallback"`` + 계산 시각·봉수를
    스탬프해 "실시간 스캔값인지 캐시 재계산인지" 화면에서 구분 가능하게 한다.
    """
    prov = doc.get("provenance") if isinstance(doc, dict) and isinstance(doc.get("provenance"), dict) else {}
    mc = prov.get("market_context") if isinstance(prov.get("market_context"), dict) else None
    source = (
        prov.get("market_context_source")
        if isinstance(prov.get("market_context_source"), dict) else None
    )
    if _market_context_is_empty(mc):
        fb = _load_market_context_cache_fallback(state_dir)
        if fb is not None:
            mc = fb
            source = {
                "kind": "index_cache_fallback",
                "computed_at_utc": fb.get("computed_at_utc"),
                "kospi_bar_count": fb.get("kospi_bar_count"),
                "kosdaq_bar_count": fb.get("kosdaq_bar_count"),
            }
    mc = mc if isinstance(mc, dict) else {}

    def _board(name: str) -> dict[str, Any] | None:
        b = mc.get(name)
        if not isinstance(b, dict):
            return None
        tm = b.get("trend_metrics") if isinstance(b.get("trend_metrics"), dict) else {}
        vm = b.get("vol_metrics") if isinstance(b.get("vol_metrics"), dict) else {}
        fm = b.get("flow_metrics") if isinstance(b.get("flow_metrics"), dict) else {}
        pm = b.get("posture_metrics") if isinstance(b.get("posture_metrics"), dict) else {}
        # 모든 수치는 _finite 경유 — 손상 파일의 리터럴 NaN 토큰은 read_json_or_none 을 통과하고
        # (JSONDecodeError 아님) _broken 게이트를 우회하는데, Starlette JSONResponse(allow_nan=False)가
        # 그 NaN 에서 500 → /api/surface 전 패널 동시 blank. 모듈 never-crash-JSON 불변식(다른 섹션
        # builder 와 동일 규율)을 여기서도 지킨다(검수 2026-07-18).
        _ts = b.get("trend_state") if isinstance(b.get("trend_state"), str) else None
        _vs = b.get("volatility_state") if isinstance(b.get("volatility_state"), str) else None
        _fs = b.get("kr_flow_state") if isinstance(b.get("kr_flow_state"), str) else None
        return {
            "trend_state": b.get("trend_state"),
            "volatility_state": b.get("volatility_state"),
            "composite_regime": b.get("composite_regime"),
            # O-3(거울 red line 2026-07-19): 봇이 manage 에 **실소비**하는 유효 레짐 — 같은 3라벨
            # (trend/vol/kr_flow)에 봇의 그 순수 함수를 적용한 결정론 투영(강등 조건 SSOT =
            # market_regime.effective_demote_axes 공유·표면 자체 규칙 0). 화면이 composite
            # ("bull_panic")만 보여주고 봇은 sideways 로 사고하던 표시-실사고 불일치 봉합.
            # demoted_axes = 어느 축이 bull 을 강등했나(빈 리스트 = 무강등·구 스냅샷 = None 정직).
            "effective_manage_regime": effective_manage_regime(_ts, _vs, _fs),
            "effective_demoted_axes": list(effective_demote_axes(_ts, _vs, _fs)),
            # 다층 국면(owner 2026-07-19): 장기 trend x 단기 방향 → 행동 자세(급락장 "강세" 오독 차단).
            "posture": b.get("posture") if isinstance(b.get("posture"), str) else None,
            "kr_flow_state": b.get("kr_flow_state"),
            "breadth_state": b.get("breadth_state"),
            "advance_decline_ratio": _finite(b.get("advance_decline_ratio")),
            "confidence": _finite(b.get("confidence")),
            "trend": {
                "ma200_dist_pct": _finite(tm.get("ma200_dist_pct")),
                "ret_63d_pct": _finite(tm.get("ret_63d_pct")),
                "adx_14": _finite(tm.get("adx_14")),
                "vote": _finite(tm.get("vote")),
            },
            "short": {
                "ret_20d_pct": _finite(pm.get("ret_20d_pct")),
                "dd_from_high_60d_pct": _finite(pm.get("dd_from_high_60d_pct")),
                "ma20_dist_pct": _finite(pm.get("ma20_dist_pct")),
                "ma50_dist_pct": _finite(pm.get("ma50_dist_pct")),
            },
            "vol": {
                "rv20_annual_pct": _finite(vm.get("rv20_annual_pct")),
                "rv20_percentile": _finite(vm.get("rv20_percentile")),
                "atr_pct": _finite(vm.get("atr_pct")),
                "atr_percentile": _finite(vm.get("atr_percentile")),
            },
            "flow": {
                "foreign_net_z20": _finite(fm.get("foreign_net_z20")),
                "inst_net_z20": _finite(fm.get("inst_net_z20")),
                "foreign_cum5_krw": _finite(fm.get("foreign_cum5_krw")),
                "foreign_cum20_krw": _finite(fm.get("foreign_cum20_krw")),
            },
        }

    if mc:
        blank_reason = None
    elif doc is None:
        blank_reason = (
            "최신 스캔 후보 파일 없음 — 지수 캐시 폴백도 미가용(재기동 직후 264봉 미만이거나 계산 대기)."
        )
    else:
        blank_reason = (
            "오늘 daily 스캔(PREMARKET/CLOSE) 산출분 없음 — market_context 는 INTRADAY 에선 계산하지 않음."
            " 지수 캐시 폴백도 미가용."
        )
    return {
        "market_regime": prov.get("market_regime")
        if isinstance(prov.get("market_regime"), str) else None,
        "asof_session": mc.get("asof_session"),
        "computed_at_utc": mc.get("computed_at_utc"),
        "kospi": _board("kospi"),
        "kosdaq": _board("kosdaq"),
        # 같은 거래일 daily 스캔(PREMARKET/CLOSE)에서 이식된 경우 또는 SH-8.9 지수 캐시 폴백의
        # 출처(파일/kind·scan_mode·시각) — "스캔 시점 산출인지 캐시 재계산인지" 정직 표기용.
        # 직접 산출(daily 파일이 최신)이면 None.
        "source": source,
        "blank_reason": blank_reason,
    }


def _count_map(raw: Any) -> dict[str, int]:
    """{str: int} 카운트 맵 sanitize(비-정수/비문자 키 드롭·JSON 오염 차단). 부재/비-dict → {}."""
    if not isinstance(raw, dict):
        return {}
    out: dict[str, int] = {}
    for k, v in raw.items():
        if isinstance(v, bool) or not isinstance(v, int):
            continue
        out[str(k)] = v
    return out


def build_intake_funnel_section(doc: dict[str, Any] | None, *, now: datetime) -> dict[str, Any]:
    """scenario_intake_summary.v1 durable 요약 → 표면 전환 퍼널 섹션(화이트리스트 투영·재계산 0·W6-S4).

    후보 수(candidates) → 시나리오 적재 수(converted) → skip 사유 분포(skipped_by_reason) → entry2 소스
    분포(entry2_by_source). ``generated_at_utc`` age 로 신선도 색 힌트(candidates freshness 승계 — 스캔
    주기 밖 '정지' 단언 금지). doc None = honest-blank(스캔 전·정상). 카운트 맵은 _count_map 으로 sanitize.
    """
    if doc is None:
        return {
            "candidates": None,
            "converted": None,
            "skipped_total": None,
            "intake_rate": None,
            "skipped_by_reason": {},
            "entry2_by_source": {},
            "intake_by_playbook": {},
            "trading_date": None,
            "scan_profile": None,
            "asof": None,
            "age_minutes": None,
            "freshness": "unknown",
            "blank_reason": "전환 요약 없음(정상 — 스캔/큐 적재 전).",
            "error": None,
        }
    asof = doc.get("generated_at_utc")
    age = _age_minutes(asof, now)
    intake_rate = _finite(doc.get("intake_rate"))
    by_pb_raw = doc.get("intake_by_playbook")
    by_pb: dict[str, dict[str, int]] = {}
    if isinstance(by_pb_raw, dict):
        for pb, counts in by_pb_raw.items():
            by_pb[str(pb)] = _count_map(counts)
    return {
        "candidates": doc.get("candidates") if isinstance(doc.get("candidates"), int) else None,
        "converted": doc.get("converted") if isinstance(doc.get("converted"), int) else None,
        "skipped_total": (
            doc.get("skipped_total") if isinstance(doc.get("skipped_total"), int) else None
        ),
        "intake_rate": intake_rate,
        "skipped_by_reason": _count_map(doc.get("skipped_by_reason")),
        "entry2_by_source": _count_map(doc.get("entry2_by_source")),
        "intake_by_playbook": by_pb,
        "trading_date": doc.get("trading_date"),
        "scan_profile": doc.get("scan_profile"),
        "asof": asof if isinstance(asof, str) and asof else None,
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "blank_reason": None,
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
    kill read 는 fail-SAFE ACTIVE(손상 → active=True). loop liveness = heartbeat age < 임계.

    **mode 별 기대 루프**: shadow 는 observe 루프만 돈다(order_loop 은 live 전용 — `runner.py` 상호배타
    분기). 그래서 shadow 에서 order heartbeat 가 stale/부재인 것은 **정상**이지 장애가 아니다(직전엔
    구식 order stamp 를 상시 "dead" 로 띄워 정상 상태를 결함처럼 보였다 — 거울 왜곡). `expected` 로
    이 프로세스가 그 루프를 돌려야 하는지 표기하고, `loop_running` 은 **기대 루프만** 판정한다.
    """
    expected_loops = {"observe"} if mode == "shadow" else {"order", "observe"}
    loops: dict[str, Any] = {}
    any_expected_alive = False
    for loop in ("order", "observe"):
        hb = read_heartbeat(state_root, loop)
        age = heartbeat_age_seconds(hb, now=now) if hb is not None else None
        alive = age is not None and age <= _HEARTBEAT_ALIVE_MAX_AGE_SEC
        expected = loop in expected_loops
        if expected:
            any_expected_alive = any_expected_alive or alive
        loops[loop] = {
            "present": hb is not None,
            "expected": expected,  # 이 mode 가 이 루프를 돌려야 하는가(shadow=observe만)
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
        "loop_running": any_expected_alive,
        "loops": loops,
        "kill_switch_active": kill_active,
        "kill_switch_reason": kill_reason,
        # B-2(2026-07-19): 운영자 진입 pause 상태(kill 형제 파일·fail-safe 리더 — 손상=paused 표시).
        "entry_paused": read_pause_active(Path(state_root) / "entry_pause.json"),
        "entry_pause_reason": _pause_reason(Path(state_root) / "entry_pause.json"),
        "mode": mode,
        "env": env,
        "error": None,
    }


# ── 방어적 소스 리더(broken → error 섹션·never raise) ─────────────────────────────


def _read_positions_and_performance(state_dir: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    try:
        state = RuntimeStateStore(state_dir).load()
    except StateStoreError as exc:
        broken = {
            "rows": [],
            "book_source": "runtime_state",
            "blank_reason": None,
            "error": f"runtime_state 손상: {exc}"[:300],
        }
        broken_perf = {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "book_source": "runtime_state",
            "pnl_basis": "gross",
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


def _read_shadow_book(book_path: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    """shadow 모드 positions/performance 를 counterfactual 파티션의 shadow_book.json 에서 읽는다.
    부재 → honest-blank(반사실 진입 전) · 손상 → broken(error). never raise."""
    raw = read_json_state(book_path)
    if raw is JsonStateRead.UNREADABLE or (
        raw is not JsonStateRead.MISSING and not isinstance(raw, dict)
    ):
        raw_type = "unreadable" if raw is JsonStateRead.UNREADABLE else type(raw).__name__
        err = f"shadow_book 손상: JSON object 아님({raw_type})"[:300]
        broken_pos = {"rows": [], "book_source": "shadow_book", "blank_reason": None, "error": err}
        broken_perf = {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "book_source": "shadow_book",
            "pnl_basis": "net",
            "capital_halt": _empty_capital_halt(),  # 손상 시에도 스키마 일관(honest-empty)
            "journal_health": _empty_journal_health(tracking_status="BROKEN"),
            "book_persist_health": book_persist_health_summary({}),
            "blank_reason": None,
            "error": err,
        }
        return broken_pos, broken_perf
    book = raw if isinstance(raw, dict) else {}
    positions_section = build_shadow_positions_section(book)
    perf = build_shadow_performance_section(book, open_position_count=len(positions_section["rows"]))
    return positions_section, perf


def _read_marks(state_dir: Path, now: datetime) -> dict[str, dict[str, Any]]:
    """observe 루프 영속 marks.json → {symbol: {price, asof, age_minutes, stale}}. 부재/손상 → {}(현재가
    blank·fail-soft). ``asof`` = 그 심볼 마크가 쓰인 시각(marks entry ``at`` — observe 패스 시각), ``age_minutes``
    = now 대비 경과, ``stale`` = age > _MARK_STALE_MAX_MIN(오래된 마크를 '라이브'로 위장하지 않게 정직 표시)."""
    try:
        raw = read_json_or_none(marks_path(state_dir))
    except (ValueError, OSError):
        return {}
    if not isinstance(raw, dict):
        return {}
    marks = raw.get("marks")
    if not isinstance(marks, dict):
        return {}
    out: dict[str, dict[str, Any]] = {}
    for sym, entry in marks.items():
        if not isinstance(entry, dict):
            continue
        price = entry.get("price")
        if not (isinstance(price, (int, float)) and math.isfinite(price) and price > 0):
            continue
        at = entry.get("at")
        asof = at if isinstance(at, str) and at else None
        age = _age_minutes(asof, now)
        out[str(sym)] = {
            "price": float(price),
            "asof": asof,
            "age_minutes": age,
            "stale": age is not None and age > _MARK_STALE_MAX_MIN,
        }
    return out


def _mark_price(mark: dict[str, Any] | None) -> float | None:
    """마크 레코드 → 라이브가(부재/None=blank). marks 소비부의 단일 접근점(구 float 맵과 대체)."""
    return mark.get("price") if isinstance(mark, dict) else None


def _approach_facts_view(c: dict[str, Any]) -> dict[str, Any]:
    """후보의 접근 성격 raw facts(ApproachFacts) 화이트리스트 투영 — rvol·분봉 체결강도·최근접 구조레벨
    거리(ATR). 소스 = candidate.v1 의 ``approach_facts`` dict(ApproachFacts.to_dict 는 non-None 키만
    실으므로 빠진 키 = 정상 대기). 각 값은 _finite 로 sanitize → 부재/무효는 None honest-blank(날조 0).
    trade-inert(사실 스탬프이지 랭킹/사이징/진입 가중 무영향 — 원칙 G)."""
    raw = c.get("approach_facts")
    af = raw if isinstance(raw, dict) else {}
    return {
        "rvol": _finite(af.get("rvol")),
        "buy_strength_pct": _finite(af.get("buy_strength_pct")),
        "nearest_level_dist_atr": _finite(af.get("nearest_level_dist_atr")),
    }


def _read_scenarios(
    state_dir: Path,
    marks: dict[str, dict[str, Any]],
    *,
    watchlist_count: int | None = None,
) -> dict[str, Any]:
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
    return build_scenarios_section(watching, entered, marks, watchlist_count=watchlist_count)


def _read_watchlist(
    state_dir: Path, marks: dict[str, dict[str, Any]], observe_dir: Path | None = None
) -> dict[str, Any]:
    try:
        records = WatchlistCurationStore(watchlist_path(state_dir)).load()
    except WatchlistStoreError as exc:
        return {"rows": [], "blank_reason": None, "error": f"워치리스트 손상: {exc}"[:300]}
    # 워치 EOD 종가 마크(스캔 큐레이션 훅 산출) — 라이브 마크 부재 시 current_price 폴백.
    # observe_dir = resolve_observe_dir 해석(O-1 SSOT — writer 와 SAME dir). 부재/손상 = 빈 맵(fail-soft).
    eod_raw = read_json_or_none(watch_marks_path(observe_dir))
    eod_marks = eod_raw.get("marks") if isinstance(eod_raw, dict) else None
    return build_watchlist_section(
        records, marks, eod_marks=eod_marks if isinstance(eod_marks, dict) else None
    )


def _read_latest_candidate(
    candidates_dir: Path, market: str, now: datetime, *, state_dir: Path | None = None
) -> dict[str, Any]:
    # "latest" = 가장 최근 스캔(mtime 내림차순). ⚠️ 파일명(``KR_<MODE>_<DATE>``) 정렬 금지: MODE 가
    # DATE 앞이라 알파벳 정렬이 항상 PREMARKET(P) > INTRADAY(I) 를 골라, 같은 날 더 늦게 완료된
    # intraday 스캔을 두고도 stale premarket 을 "마지막 스캔"으로 표시했다(날짜를 넘어서도 오선택).
    try:
        candidates = [
            (p.stat().st_mtime, p)
            for p in candidates_dir.glob(f"{market}_*.json")
            if p.is_file() and not p.name.startswith("sample_")
        ]
    except OSError as exc:
        return _broken_candidates_section(f"후보 디렉토리 접근 실패: {exc}", state_dir=state_dir)
    if not candidates:
        return build_candidates_section(None, None, now=now, state_dir=state_dir)
    ordered = sorted(candidates, key=lambda mp: mp[0], reverse=True)
    latest = ordered[0][1]
    try:
        doc = read_json_or_none(latest)
    except (OSError, ValueError) as exc:
        return _broken_candidates_section(
            f"후보 파일 손상: {exc}", latest_file=latest.name, state_dir=state_dir
        )
    if not isinstance(doc, dict):
        return _broken_candidates_section(
            "후보 파일이 JSON 객체가 아님.", latest_file=latest.name, state_dir=state_dir
        )

    # W0 오늘의 판 폴백(2026-07-20 실사고): market_context(breadth·board 레짐)는 **설계상 daily
    # 프로파일(PREMARKET/CLOSE)에서만** 산출된다("INTRADAY 매회 무의미"). 그런데 최신 파일만 읽으면
    # 장중 내내 최신 = INTRADAY 라 아침에 멀쩡히 계산한 오늘의 판이 빈칸이 됐다(owner 실화면).
    # 같은 trading_date 의 이전 파일(mtime 내림차순)에서 market_context 를 가진 것을 찾아 provenance
    # 만 이식한다 — 봇이 오늘 실제 산출한 값의 재사용이지 날조가 아니며, 출처(source scan_mode)를
    # 함께 스탬프해 정직 표시한다. 다른 날짜 파일로는 절대 넘어가지 않는다(전일 레짐 위장 금지).
    def _prov_mc(d: dict) -> dict | None:
        prov = d.get("provenance") if isinstance(d.get("provenance"), dict) else {}
        mc = prov.get("market_context")
        return mc if isinstance(mc, dict) and mc else None

    if _prov_mc(doc) is None:
        today = doc.get("trading_date")
        for _mt, path in ordered[1:]:
            try:
                alt = read_json_or_none(path)
            except (OSError, ValueError):
                continue
            if not isinstance(alt, dict) or alt.get("trading_date") != today:
                continue
            alt_mc = _prov_mc(alt)
            if alt_mc is None:
                continue
            prov = dict(doc.get("provenance") or {})
            prov["market_context"] = dict(alt_mc)
            prov["market_context_source"] = {
                "file": path.name,
                "scan_mode": alt.get("scan_mode"),
                "created_at_utc": alt.get("created_at_utc"),
            }
            if prov.get("market_regime") is None and alt.get("provenance", {}).get("market_regime"):
                prov["market_regime"] = alt["provenance"]["market_regime"]
            doc = {**doc, "provenance": prov}
            break
    return build_candidates_section(doc, latest.name, now=now, state_dir=state_dir)


def _read_sector_rs(
    observe_root: str | Path | None, now: datetime, *, market: str = "KR"
) -> dict[str, Any]:
    """섹터 RS 스냅샷(sector_rs.v1 — 스캐너 producer 가 영속) 섹션. 화이트리스트 투영·재계산 0.

    honest-blank: 파일 없음 = 스캔 전(정상). broken: 손상/형식 오류. asof age 로 신선도 힌트만
    (candidates freshness 승계 — 스캔 주기 밖 단언 금지).
    """
    path = sector_rs_snapshot_path(observe_root, market=market)
    try:
        doc = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        return {"sectors": [], "market": None, "ref_date": None, "asof": None,
                "age_minutes": None, "freshness": "unknown",
                "blank_reason": None, "error": f"sector_rs 스냅샷 손상: {exc}"[:300]}
    if doc is None:
        return {"sectors": [], "market": None, "ref_date": None, "asof": None,
                "age_minutes": None, "freshness": "unknown",
                "blank_reason": "sector_rs 스냅샷 없음(정상 — 스캔 전).", "error": None}
    raw = doc.get("sectors")
    sectors: list[dict[str, Any]] = []
    for s in raw if isinstance(raw, list) else []:
        if not isinstance(s, dict):
            continue
        sectors.append(
            {
                "sector": str(s.get("sector") or ""),
                "rs_pct": _finite(s.get("rs_pct")),
                "cap_weighted_return_pct": _finite(s.get("cap_weighted_return_pct")),
                "market_return_pct": _finite(s.get("market_return_pct")),
                "rank": s.get("rank"),
                "member_count": s.get("member_count"),
                "is_leading": bool(s.get("is_leading")),
                "is_lagging": bool(s.get("is_lagging")),
            }
        )
    age = _age_minutes(doc.get("asof"), now)
    return {
        "sectors": sectors,
        "market": doc.get("market"),
        "ref_date": doc.get("ref_date"),
        "asof": doc.get("asof"),
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "blank_reason": None if sectors else "sector_rs 스냅샷 비어 있음(분류 데이터 부재).",
        "error": None,
    }


def _read_intake_summary(observe_dir: str | Path | None, now: datetime) -> dict[str, Any]:
    """전환 요약(scenario_intake_summary.v1 — scenario_intake 가 영속) 섹션. 화이트리스트 투영·재계산 0.

    honest-blank: 파일 없음 = 스캔/큐 적재 전(정상). broken: 손상/형식 오류(사문 유실 방지). 구스키마
    (schema_version 불일치)도 broken 처리 — 형상 드리프트를 라이브 위장하지 않게(sector_rs 리더 동형).
    """
    path = intake_summary_path(observe_dir)
    try:
        doc = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        base = build_intake_funnel_section(None, now=now)
        base["blank_reason"] = None
        base["error"] = f"전환 요약 손상: {exc}"[:300]
        return base
    if doc is None:
        return build_intake_funnel_section(None, now=now)
    if not isinstance(doc, dict) or doc.get("schema_version") != SCENARIO_INTAKE_SUMMARY_SCHEMA:
        base = build_intake_funnel_section(None, now=now)
        base["blank_reason"] = None
        base["error"] = "전환 요약 스키마 불일치(구/미지원 버전)."
        return base
    return build_intake_funnel_section(doc, now=now)


# ── 오케스트레이터(durable 소스 → 스냅샷 1개 atomic export) ──────────────────────────


def _read_kr_earnings(state_dir: Path) -> dict[str, Any]:
    """KR-EC 국장 실적 캘린더(kr_earnings_calendar.json 일 캐시) 화이트리스트 투영 — 표시 전용·
    추정 라벨(estimated/basis) 관통(날조 금지 — 확정일 아님을 화면이 그대로 안다). 부재 = honest blank."""
    raw = read_json_or_none(state_dir / "kr_earnings_calendar.json")
    if not isinstance(raw, dict):
        return {"rows": [], "kst_date": None,
                "blank_reason": "kr_earnings 캐시 없음 — DART_API_KEY 미배선 또는 첫 배치 전"}
    rows = []
    for r in raw.get("rows") or []:
        if not isinstance(r, dict):
            continue
        rows.append({k: r.get(k) for k in ("symbol", "date", "basis", "estimated", "n_samples", "deadline")})
    return {"rows": rows[:80], "kst_date": raw.get("kst_date"),
            "source": raw.get("source") if isinstance(raw.get("source"), str) else None,
            "blank_reason": None}


# ── 실시간 미국 지수선물 (owner 2026-07-20 "미국 지수 선물지수로 실시간") ───────────────────────
# 국장 장중엔 미국 현물이 닫혀 있어 유의미한 실시간 신호 = 지수 **선물**(ES/NQ — 글로벌 24h 근접).
# 소스 = Yahoo Finance chart API(무키 공개 JSON). **봇 소비**: `interpretation_brief.
# _facts_from_snapshot` 의 `실시간_미국선물` 로 들어가 해석 입력에 실제 반영된다(2026-07-22 배선 —
# 그 전까지는 표시 전용이었다).
# ⚠️ KIS 로 대체 불가(2026-07-22 판정 — 재조사 금지): 해외선물 TR `HHDFC55010000` 은 공식 마스터의
# 실존 심볼(ESU26)·공식 예제 심볼(BONU25)에도 `rt_cd=0` + **빈 응답**이고 앱키 2종 동일 →
# 계정 측 해외선물 **실시간시세 미개통**. 근거 전문 = `scripts/probe_kis_realtime_global.py` docstring.
# 억지로 KIS 로 바꾸면 화면이 빈칸이 되므로 Yahoo 를 유지한다.
# fail-soft: 실패 = 마지막 성공값 유지(나이 표기) 또는 honest blank — 외부 장애가 표면 export 를
# 절대 죽이지 않는다. TTL 캐시로 export 데몬(10s)의 과호출 차단.
_US_FUTURES_SYMBOLS: tuple[tuple[str, str], ...] = (
    ("ES=F", "S&P500 선물"),
    ("NQ=F", "나스닥100 선물"),
)
# ── KR 지수선물: 소스 판정 완료(2026-07-22 전부 실응답 확인 — 재조사 불필요) ────────────────────
# owner 요구: *"장마감해도 코스피 선물이나 코스닥 선물로 실시간 확인할 수 있잖아"*.
#
#  · **Yahoo 는 불가**: search API 에 `quoteType=FUTURE` KR 물이 없다(전부 미국물 RTY=F·M2K=F,
#    KR 은 ETF/ETN 뿐). 지수 ^KS200/^KS11/^KQ11 는 값은 오지만 **야간에 멈춘다**(02:21 조회 시
#    `regularMarketTime` = 07-21 18:05 고정).
#  · **KIS 는 권한 있음**(owner 확인 + 실증): 해외선물 `HHDFC55010000` SRS_CD=CNHU24 → rt_cd=0.
#    국내 `FHMIF10000000` 도 rt_cd=0 이나 **output1(선물 본체) 공백** · 종목코드를 무엇으로 바꿔도
#    같은 지수값 반환 · 일별차트 검증 시 `rt_cd=2 OPSQ2001`(종목코드 오류) → **코드 체계 미확정.**
#
# → 추측 코드를 등재하지 않는다(등재하면 KOSPI200 **지수**가 "선물"로 표시되어 owner 가 지적한
#   "실시간인 척하는 다른 데이터"를 재생산). 다음 단계 = KIS 선물 종목코드 마스터로 실코드 확정.
#   확인 도구 = `scripts/probe_kis_domestic_futures.py`.
# ⚠️ 다만 owner 요구의 1차 목표(*"장마감 이후면 마지막 포착된 지수값 보여주고 기록"*)는 **선물
#   없이도 달성된다** — KIS `FHKUP03500100`(지수 일봉·SH-8.11)과 실시간 지수/업종 provider
#   `trade/observe/providers/kis_index_realtime.py`(SH-8.12 그룹 C·값+`fetched_at_utc` 동봉)가
#   그 경로다.
#   ⚠️ 정정(2026-07-22 실덤프): 이전 서술은 `FHMIF10000000` 이 "코스피·코스닥·KOSPI200"을 준다고
#   적었으나 **틀렸다** — 실응답 output2=종합(코스피)·output3=KOSPI200 **둘뿐이고 코스닥은 없다**.
#   코스닥 실시간은 `FHPUP02140000` + `FID_INPUT_ISCD=1001` 로 **확정·배선 완료**(probe 실측 753.34 ·
#   `FID_MRKT_CLS_CODE` 는 K/Q 무관하나 생략하면 OPSQ2001 이라 필수). 소비 지점 = 이 파일의
#   `_kr_index_live` → 스냅샷 `kr_index_live` 섹션.
_KR_FUTURES_SYMBOLS: tuple[tuple[str, str], ...] = ()
_KR_FUTURES_BLANK_REASON = (
    "KR 지수선물 미배선 — KIS 권한·TR 은 확인됨(FHMIF10000000 rt_cd=0), "
    "선물 종목코드 체계 미확정(output1 공백·OPSQ2001). 상세 = scripts/probe_kis_domestic_futures.py"
)
# ── KIS 국내 지수선물: 권한 있음 · 코드 체계만 미확정 (2026-07-22 실응답 판정) ──────────────────
# owner 정정: *"kis에 다 신청 되어있어"* — 맞다. 이전 주석의 "신청 여부 불명"은 **틀린 서술**이었고
# 확인 없이 미룬 것이 잘못이다. 실제로 확인한 것:
#   · 해외선물 `HHDFC55010000` + SRS_CD=CNHU24 → rt_cd=0 "정상처리" · 32필드 → **권한 실증**
#   · 국내선물 `FHMIF10000000` (/uapi/domestic-futureoption/v1/quotations/inquire-price)
#     → rt_cd=0. 다만 응답은 output1/2/3 구조이고 **output1(선물 본체)이 항상 공백**,
#       output2=코스피 지수(6747.95) · output3=KOSPI200 지수(1073.39) 만 채워진다.
#   · 종목코드를 101W09 / 101W3000 / 4101W09 등 무엇으로 바꿔도 **같은 지수값**이 온다
#     = 이 TR 이 코드를 무시하고 지수만 반환하거나, 코드 형식이 전부 틀렸다는 뜻.
#   · 일별 차트(`FHKIF03020200`)로 코드 유효성을 검증하면 **rt_cd=2 OPSQ2001(종목코드 오류)**.
# → 따라서 **추측 코드를 등재하지 않는다.** 등재하면 output3 지수값이 "선물"로 표시되어
#   owner 가 오늘 지적한 결함(실시간인 척하는 다른 데이터)을 정확히 재생산한다.
# 다음 단계 = KIS 선물 종목코드 마스터(종목정보 파일 또는 선물 목록 API)로 실코드 확정 → 등재.
_US_FUTURES_TTL_SEC = 90.0
_US_FUTURES_TIMEOUT_SEC = 2.5
_us_futures_cache: dict[str, Any] = {"at_mono": None, "rows": None, "fetched_at_utc": None}


def _fetch_yahoo_quotes_once(
    symbols: tuple[tuple[str, str], ...] = _US_FUTURES_SYMBOLS,
) -> list[dict[str, Any]]:
    """Yahoo v8 chart meta 에서 (심볼, 라벨) 목록의 현재가/전일종가 1회 fetch(예외는 호출자가 처리).

    심볼-불문 일반 함수다 — US 선물(ES/NQ)과 KR 지수선물이 같은 경로를 쓴다(이원화 금지).
    빈 목록이면 빈 리스트를 반환한다(호출자가 blank_reason 으로 사유를 표기).
    """
    import httpx

    rows: list[dict[str, Any]] = []
    if not symbols:
        return rows
    with httpx.Client(timeout=_US_FUTURES_TIMEOUT_SEC, headers={"User-Agent": "Mozilla/5.0"}) as http:
        for sym, label in symbols:
            r = http.get(
                f"https://query1.finance.yahoo.com/v8/finance/chart/{sym}",
                params={"interval": "1m", "range": "1d"},
            )
            r.raise_for_status()
            meta = (((r.json().get("chart") or {}).get("result") or [{}])[0].get("meta")) or {}
            price = _finite(meta.get("regularMarketPrice"))
            prev = _finite(meta.get("chartPreviousClose")) or _finite(meta.get("previousClose"))
            if price is None:
                continue
            chg = ((price - prev) / prev * 100.0) if prev else None
            rows.append({
                "symbol": sym, "label": label, "current": price,
                "prev_close": prev, "change_pct": round(chg, 2) if chg is not None else None,
            })
    return rows


def _fetch_us_futures_once() -> list[dict[str, Any]]:
    """US 선물 전용 얇은 래퍼(기존 호출부·테스트 계약 보존 — 동작 byte-identical)."""
    return _fetch_yahoo_quotes_once(_US_FUTURES_SYMBOLS)


def _us_futures_live(fetch_fn: Any = None) -> dict[str, Any]:
    """TTL 캐시된 라이브 선물 섹션. 실패 = 마지막 성공값(있으면) + stale 나이, 없으면 honest blank."""
    now_mono = _time.monotonic()
    at = _us_futures_cache["at_mono"]
    if at is not None and (now_mono - at) < _US_FUTURES_TTL_SEC and _us_futures_cache["rows"]:
        return {"rows": _us_futures_cache["rows"], "fetched_at_utc": _us_futures_cache["fetched_at_utc"],
                "source": "yahoo", "blank_reason": None}
    try:
        rows = (fetch_fn or _fetch_us_futures_once)()
    except Exception as exc:
        log.debug("us_futures_fetch_failed", extra={"error": repr(exc)[:120]})
        rows = []
    if rows:
        _us_futures_cache.update(
            at_mono=now_mono, rows=rows, fetched_at_utc=utc_now_iso(),
        )
        return {"rows": rows, "fetched_at_utc": _us_futures_cache["fetched_at_utc"],
                "source": "yahoo", "blank_reason": None}
    if _us_futures_cache["rows"]:  # 이번 실패 — 마지막 성공값 유지(정직: fetched_at 그대로 = 나이 노출)
        return {"rows": _us_futures_cache["rows"], "fetched_at_utc": _us_futures_cache["fetched_at_utc"],
                "source": "yahoo", "blank_reason": None}
    return {"rows": [], "fetched_at_utc": None, "source": "yahoo",
            "blank_reason": "선물 시세 조회 실패(Yahoo 무응답) — 실시간 미국 신호 결손."}


# ── KR 실시간 지수·업종 (owner 2026-07-22 "krx가 하고있는거 kis로 대체 · 실시간으로 파악가능하게") ──
# 소스 = KIS(`trade/observe/providers/kis_index_realtime.py` · SH-8.12 그룹 C). KRX 지수 일봉은
# 완료봉이라 장중 갱신이 없고 스크래핑이 죽으면 통째로 결손된다(SH-8.5 코스닥 5거래일 연속). 이 경로는
# 장중 실시간이고 마감 후엔 **마지막 포착값 + 그때의 관측시각**을 그대로 낸다(나이 노출 — 옛 값을
# 방금 값으로 위장하지 않는다. owner 가 지적한 바로 그 결함).
# ⚠️ rate-limit: KIS 앱키 단위 프로세스 전역이고 **가동 중 러너와 공유**한다. export 데몬은 10s 주기라
# 무캐시면 분당 3콜 x 6회가 된다 → TTL 로 3콜/분으로 묶는다. 클라이언트는 새로 만들지 않고
# `_shared_quote_client_or_none`(P2-5 limiter 공유)로 얻는다.
# 소비자: ①대시보드(surface_snapshot → dashboard/surface_reader) ②해석 브리핑 입력
# (`interpretation_brief._facts_from_snapshot` 의 `실시간_국장지수` = 봇 실소비).
_KR_INDEX_TTL_SEC = 60.0
_KR_INDEX_SECTOR_ROWS = 40  # 실측 38행 — 상한은 폭주 가드일 뿐 절단 목적이 아니다
_kr_index_cache: dict[str, Any] = {"at_mono": None, "section": None}
_kr_index_provider: Any = None


def _kr_index_quotes(snap: Any) -> dict[str, Any]:
    """``IndexSnapshot`` → 스냅샷 투영. 값과 ``fetched_at_utc`` 는 **항상 같이** 나간다."""
    return {
        "rows": [
            {"code": q.code, "name": q.name, "current": q.current,
             "change": q.change, "change_pct": q.change_pct}
            for q in snap.quotes[:_KR_INDEX_SECTOR_ROWS]
        ],
        "fetched_at_utc": snap.fetched_at_utc,
        "source": snap.source,
        "blank_reason": snap.blank_reason,
    }


def _kr_index_blank(reason: str) -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    blank = {"rows": [], "fetched_at_utc": None, "source": "kis", "blank_reason": reason}
    return {"index": dict(blank), "kosdaq": dict(blank), "sectors": dict(blank)}


def _kr_index_live(settings: Any, provider: Any = None) -> dict[str, Any]:
    """KR 실시간 지수(코스피·KOSPI200)·코스닥 종합·코스피 업종 섹션. TTL 캐시·fail-soft.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 KIS quote client 로 모듈 싱글턴을 1회
    조립한다 — 매 export 마다 클라이언트를 새로 만들면 앱키 전역 rate-limit 이 프로세스 안에서
    단편화되고(P2-5), provider 가 들고 있는 **마지막 포착값도 함께 버려진다**.
    자격증명 부재 → honest blank(사유 문자열). export 를 절대 죽이지 않는다.
    """
    global _kr_index_provider

    now_mono = _time.monotonic()
    at = _kr_index_cache["at_mono"]
    if provider is None and at is not None and (now_mono - at) < _KR_INDEX_TTL_SEC:
        cached = _kr_index_cache["section"]
        if cached is not None:
            return cached

    if provider is None:
        if _kr_index_provider is None:
            try:
                from trade.observe.orchestration.live_providers import (
                    _shared_quote_client_or_none,
                )
                from trade.observe.providers.kis_index_realtime import (
                    KisIndexRealtimeProvider,
                )

                client = _shared_quote_client_or_none(settings)
                if client is None:
                    return _kr_index_blank(
                        "KIS quote 자격증명 부재 — 실시간 지수 조회 불가(KRX 지수 일봉은 완료봉)"
                    )
                _kr_index_provider = KisIndexRealtimeProvider(client)
            except Exception as exc:
                log.debug("kr_index_provider_build_failed", extra={"error": repr(exc)[:120]})
                return _kr_index_blank(f"실시간 지수 provider 조립 실패({type(exc).__name__}).")
        provider = _kr_index_provider

    try:
        section = {
            "index": _kr_index_quotes(provider.get_index()),
            "kosdaq": _kr_index_quotes(provider.get_kosdaq_index()),
            "sectors": _kr_index_quotes(provider.get_sectors()),
        }
    except Exception as exc:  # provider 는 자체 fail-soft — 여기 도달은 계약 파손이므로 사유를 남긴다
        log.debug("kr_index_live_failed", extra={"error": repr(exc)[:120]})
        return _kr_index_blank(f"실시간 지수 조회 실패({type(exc).__name__}).")

    _kr_index_cache.update(at_mono=now_mono, section=section)
    return section


# ── 실시간 미국 지수·우량 섹터 (owner 2026-07-22 "미국지수 변동성, 미국 우량 섹터 이거도 실시간") ──
# 소스 = KIS 해외주식 시세(`trade/observe/providers/kis_us_realtime.py` · SH-8.14-A). 그동안 이 두 축은
# `us_market_brief.json` **일 캐시(전일 종가)** 였고 화면 라벨도 "표시 전용"이었다 — owner 가 지적한
# 지점이다. 이제 실시간이고 **해석 브리핑 입력으로 봇이 실제로 읽는다**(아래 §소비자).
# ⚠️ rate-limit: KIS 앱키 단위 프로세스 전역이고 **가동 중 러너와 공유**한다. export 데몬은 10s 주기라
# 무캐시면 분당 (3+11)x6 = 84콜이 된다. → **축별 TTL 분리**:
#   · 지수 3콜 = 60s TTL → 분당 3콜. 방향·변동성 판단축이라 해상도를 유지한다.
#   · 섹터 11콜 = 300s TTL → 분당 2.2콜. 섹터 로테이션은 분 단위로 뒤집히는 축이 아니라 5분이면
#     충분하고, 콜 수가 지수의 3.7배라 같은 TTL 을 주면 예산을 섹터가 독식한다.
#   합계 ≈ 5.2콜/분(무캐시 84콜 대비 1/16).
# 클라이언트는 새로 만들지 않고 `_shared_quote_client_or_none`(P2-5 limiter 공유)로 얻는다.
# 소비자: ①대시보드(surface_snapshot.us_market.index_live/sectors_live) ②해석 브리핑 입력
# (`interpretation_brief._facts_from_snapshot` 의 `실시간_미국지수`·`실시간_미국섹터` = 봇 실소비).
_US_INDEX_TTL_SEC = 60.0
_US_SECTOR_TTL_SEC = 300.0
_us_realtime_cache: dict[str, Any] = {
    "index_at_mono": None, "index": None, "sectors_at_mono": None, "sectors": None,
}
_us_realtime_provider: Any = None


def _us_quotes_section(snap: Any) -> dict[str, Any]:
    """``UsQuoteSnapshot`` → 스냅샷 투영. 값과 ``fetched_at_utc`` 는 **항상 같이** 나간다.

    행마다 ``market`` 을 싣는다 — 미장은 서양식 색(초록↑/빨강↓)이라 국장(빨강↑/파랑↓)과 규약이
    다르고, 표면이 심볼명으로 시장을 추측하면 안 된다.
    """
    return {
        "rows": [
            # ``change``/``change_pct`` 는 파생값이라 부동소수 잡음(5.839999999999918)이 그대로
            # 스냅샷·LLM 입력에 새면 안 된다 → 반올림. ``current``/``prev_close`` 는 KIS 원본
            # 정밀도(4자리)라 손대지 않는다(원본 훼손 금지).
            {"symbol": q.symbol, "label": q.label, "current": q.current,
             "prev_close": q.prev_close, "change": round(q.change, 4),
             "change_pct": round(q.change_pct, 2), "market": q.market}
            for q in snap.quotes
        ],
        "fetched_at_utc": snap.fetched_at_utc,
        "source": snap.source,
        "market": snap.market,
        "blank_reason": snap.blank_reason,
    }


def _us_realtime_blank(reason: str) -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    from trade.observe.providers.kis_us_realtime import US_MARKET_TAG

    blank = {"rows": [], "fetched_at_utc": None, "source": "kis",
             "market": US_MARKET_TAG, "blank_reason": reason}
    return {"index_live": dict(blank), "sectors_live": dict(blank)}


def _us_realtime_live(settings: Any, provider: Any = None) -> dict[str, Any]:
    """실시간 미국 지수·섹터 섹션. **축별 TTL**(지수 60s · 섹터 300s)·fail-soft.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 KIS quote client 로 모듈 싱글턴을 1회
    조립한다 — 매 export 마다 새로 만들면 앱키 전역 rate-limit 이 프로세스 안에서 단편화되고(P2-5),
    provider 가 들고 있는 **마지막 포착값도 함께 버려진다**.
    자격증명 부재 → honest blank(사유 문자열). export 를 절대 죽이지 않는다.
    """
    global _us_realtime_provider

    # 주입 provider 는 테스트 seam 이므로 TTL 캐시를 타지 않는다(모듈 전역 캐시가 호출 간에 새지
    # 않게 — `_kr_index_live` 와 같은 규약).
    use_cache = provider is None
    if provider is None:
        if _us_realtime_provider is None:
            try:
                from trade.observe.orchestration.live_providers import (
                    _shared_quote_client_or_none,
                )
                from trade.observe.providers.kis_us_realtime import KisUsRealtimeProvider

                client = _shared_quote_client_or_none(settings)
                if client is None:
                    return _us_realtime_blank(
                        "KIS quote 자격증명 부재 — 실시간 미국 지수·섹터 조회 불가"
                        "(us_market_brief 는 전일 종가 일 캐시)"
                    )
                _us_realtime_provider = KisUsRealtimeProvider(client)
            except Exception as exc:
                log.debug("us_realtime_provider_build_failed", extra={"error": repr(exc)[:120]})
                return _us_realtime_blank(f"실시간 미국 시세 provider 조립 실패({type(exc).__name__}).")
        provider = _us_realtime_provider

    now_mono = _time.monotonic()
    section: dict[str, Any] = {}
    # 두 축을 **독립 TTL** 로 판정한다 — 한 축이 만료돼도 다른 축을 덩달아 재조회하지 않는다
    # (섹터 11콜이 지수 60s 주기에 끌려가면 rate-limit 예산을 독식한다).
    axes = (
        ("index_live", "index", _US_INDEX_TTL_SEC, provider.get_index),
        ("sectors_live", "sectors", _US_SECTOR_TTL_SEC, provider.get_sectors),
    )
    for out_key, cache_key, ttl, getter in axes:
        at = _us_realtime_cache[f"{cache_key}_at_mono"]
        cached = _us_realtime_cache[cache_key]
        if use_cache and at is not None and (now_mono - at) < ttl and cached is not None:
            section[out_key] = cached
            continue
        try:
            fresh = _us_quotes_section(getter())
        except Exception as exc:  # provider 는 자체 fail-soft — 도달 = 계약 파손이므로 사유를 남긴다
            log.debug("us_realtime_failed", extra={"axis": out_key, "error": repr(exc)[:120]})
            section[out_key] = _us_realtime_blank(
                f"실시간 미국 시세 조회 실패({type(exc).__name__})."
            )[out_key]
            continue
        if use_cache:
            _us_realtime_cache[cache_key] = fresh
            _us_realtime_cache[f"{cache_key}_at_mono"] = now_mono
        section[out_key] = fresh
    return section


def _read_us_market(state_dir: Path) -> dict[str, Any]:
    """전일 미국장 브리핑(us_market_brief.json — us_trade.observe.us_market_brief 일 캐시) 화이트리스트
    투영(owner 2026-07-19 "미장 소식"). 부재/파손 = honest blank(키 미배선·러너 미가동). 재계산·추가
    fetch 0(캐시 직독).

    ⚠️ 여기 실리는 ``quotes``/``sectors`` 는 **전일 확정 종가**다(일 캐시). 같은 축의 **실시간**은
    ``_us_realtime_live``(KIS · SH-8.14-A)가 ``index_live``/``sectors_live`` 로 따로 낸다 —
    나이가 다른 두 사실을 한 키에 합치지 않는다(합치면 소비자가 어느 쪽이 지금인지 구분 못 한다)."""
    path = state_dir / "us_market_brief.json"
    blank = {"quotes": [], "news": [], "kst_date": None, "fetched_at_utc": None,
             "blank_reason": "us_market_brief 캐시 없음 — FINNHUB_API_KEY 미배선 또는 러너 미가동"}
    raw = read_json_or_none(path)
    if not isinstance(raw, dict):
        return blank
    quotes = []
    for q in raw.get("quotes") or []:
        if not isinstance(q, dict):
            continue
        quotes.append({
            "symbol": str(q.get("symbol") or ""),
            "label": str(q.get("label") or ""),
            "current": _finite(q.get("current")),
            "prev_close": _finite(q.get("prev_close")),
            "change_pct": _finite(q.get("change_pct")),
        })
    news = []
    for n in raw.get("news") or []:
        if not isinstance(n, dict) or not n.get("headline"):
            continue
        _url = n.get("url")
        news.append({
            "headline": str(n.get("headline")),
            "source": str(n.get("source") or ""),
            "ts_epoch": _finite(n.get("ts_epoch")),
            # 클릭 이동(owner) — http(s) 만 통과(표시층 주입 방어).
            "url": _url if isinstance(_url, str) and _url.startswith(("http://", "https://")) else None,
            "summary": str(n.get("summary") or "") or None,
        })
    sectors = []
    for s in raw.get("sectors") or []:
        if not isinstance(s, dict):
            continue
        sectors.append({
            "symbol": str(s.get("symbol") or ""),
            "label": str(s.get("label") or ""),
            "change_pct": _finite(s.get("change_pct")),
        })
    earnings = []
    for e in raw.get("earnings") or []:
        if not isinstance(e, dict) or not e.get("date") or not e.get("symbol"):
            continue
        earnings.append({
            "date": str(e.get("date")), "symbol": str(e.get("symbol")),
            "hour": e.get("hour") if isinstance(e.get("hour"), str) else None,
            "eps_estimate": _finite(e.get("eps_estimate")),
        })
    econ = []
    for e in raw.get("econ_calendar") or []:
        if not isinstance(e, dict) or not e.get("date") or not e.get("name"):
            continue
        econ.append({"date": str(e.get("date")), "name": str(e.get("name"))})
    return {
        "quotes": quotes, "news": news, "sectors": sectors, "earnings": earnings,
        "econ_calendar": econ,
        "kst_date": raw.get("kst_date") if isinstance(raw.get("kst_date"), str) else None,
        "fetched_at_utc": (
            raw.get("fetched_at_utc") if isinstance(raw.get("fetched_at_utc"), str) else None
        ),
        "blank_reason": None if (quotes or news) else "캐시에 데이터 0(fetch 실패 지속)",
    }


def _read_interpretation(state_dir: Path) -> dict[str, Any]:
    """해석 브리핑(interpretation_brief.json — 로컬 LLM Advisor 산출) 화이트리스트 투영.

    거울 원칙: 해석의 입력 = 이 스냅샷 자신(봇 산출 사실만)·producer 가 스키마 검증+환각 뉴스 차단.
    표시층은 model/generated_at 을 함께 노출("AI 해석" 정직 라벨). 부재 = honest blank(LLM 미가동 등).
    """
    raw = read_json_or_none(state_dir / "interpretation_brief.json")
    blank = {"market_thesis": None, "us_impact_on_kr": None, "news_notes": [],
             "kr_news_notes": [], "caveats": None, "model": None, "generated_at_utc": None,
             "kst_date": None,
             "blank_reason": "해석 브리핑 없음 — Ollama 미가동/스캔 전(Advisor 표시 전용)"}
    if not isinstance(raw, dict):
        return blank

    def _s(k: str) -> str | None:
        v = raw.get(k)
        return v if isinstance(v, str) and v.strip() else None

    def _note_list(key: str, fields: tuple) -> list:
        out = []
        for n in raw.get(key) or []:
            if not isinstance(n, dict):
                continue
            row = {f: (n.get(f) if isinstance(n.get(f), str) else None) for f in fields}
            if any(row.values()):
                out.append(row)
        return out

    thesis = _s("market_thesis")
    us_imp = _s("us_impact_on_kr")
    return {
        "market_thesis": thesis,
        "us_impact_on_kr": us_imp,
        "news_notes": _note_list("news_notes", ("headline", "why_matters", "kr_impact")),
        "kr_news_notes": _note_list("kr_news_notes", ("title", "implication")),
        "caveats": _s("caveats"),
        "model": _s("model"),
        "generated_at_utc": _s("generated_at_utc"),
        "kst_date": _s("kst_date"),
        "blank_reason": None if (thesis or us_imp) else "해석 생성 실패 지속(구 캐시도 무효)",
    }


def build_surface_snapshot(settings: Any, *, now: datetime | None = None) -> dict[str, Any]:
    """durable 소스를 읽어 표면 스냅샷 dict 를 조립(파일 쓰기 없음·단위테스트 진입점).

    각 섹션은 독립적으로 방어된다 — 한 소스가 손상돼도(error 섹션) 나머지는 정상 export 된다.
    """
    now = now or utc_now()
    trade_mode = _resolve_trade_mode(settings)
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    log_root = settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
    state_dir = Path(state_root)
    marks = _read_marks(state_dir, now)  # 심볼→마크 레코드(시나리오/워치리스트 current_price·asof/stale 조인)
    candidates_path = candidates_dir(resolve_observe_dir(settings))  # O-1: 빈문자 split-brain 봉합(SSOT 해석)
    market = settings.get("SCAN_MARKET", "KR") or "KR"

    run_mode = _resolve_run_mode(settings, trade_mode)
    # 소스 분기(원칙 J): shadow 모드의 관리 중 포지션/성과는 observe loop 의 ShadowBook(counterfactual 파티션
    # log_dir/shadow_book.json)에 산다 — runtime_state(order_loop 소유·live 경로)가 아니다. live 모드만
    # RuntimeStateStore 를 읽는다. 두 소스 모두 섹션에 book_source 를 실어 소비자가 gross/net·출처를 구분한다.
    if run_mode is RunMode.COUNTERFACTUAL:
        book_path = (
            resolve_partition(run_mode, state_root=log_root, log_root=log_root).log_dir
            / SHADOW_BOOK_FILENAME
        )
        positions_section, performance_section = _read_shadow_book(book_path)
    else:
        partition = resolve_partition(run_mode, state_root=state_root, log_root=state_root)
        positions_section, performance_section = _read_positions_and_performance(partition.state_dir)
    watchlist_section = _read_watchlist(state_dir, marks, observe_dir=resolve_observe_dir(settings))
    # 워치 lane 0건 사유의 과단정 회피용 등록 수(가용 시). 워치리스트 손상 시엔 등록 수 미지 → None
    # (rows=[] 를 "등록 0" 으로 오단정하지 않는다).
    watchlist_count = (
        None if watchlist_section.get("error") else len(watchlist_section.get("rows") or [])
    )
    scenarios_section = _read_scenarios(state_dir, marks, watchlist_count=watchlist_count)
    # R2: 포지션 행에 소속 시나리오 계획 stop + 실행 stop 괴리율 각인(표시↔실행 발산 감시·in-place·신규 저장 0).
    annotate_position_plan_stops(positions_section, scenarios_section)
    return {
        "schema_version": SURFACE_SNAPSHOT_SCHEMA,
        "generated_at_utc": utc_now_iso(),
        "system": build_system_section(state_root, mode=trade_mode, env=env, now=now),
        "performance": performance_section,
        "positions": positions_section,
        "scenarios": scenarios_section,
        "watchlist": watchlist_section,
        "candidates": _read_latest_candidate(candidates_path, market, now, state_dir=state_dir),
        "sector_rs": _read_sector_rs(resolve_observe_dir(settings), now, market=market),
        # W6-S4: 후보→시나리오 전환 퍼널(scenario_intake 가 매 스캔 durable 로 영속한 요약 직독·재계산 0).
        "intake_funnel": _read_intake_summary(resolve_observe_dir(settings), now),
        # 미국장 섹션 3원 — **나이가 다른 사실을 키 이름으로 구분**한다(한 묶음에 섞지 않는다):
        #   · quotes/news/sectors = 전일 확정(us_market_brief 일 캐시 직독·추가 fetch 0)
        #   · futures_live        = 실시간 지수선물(Yahoo ES/NQ — KIS 해외선물은 계정 측 실시간시세
        #                           미개통으로 데이터 자체가 안 온다. scripts/probe_kis_realtime_global.py
        #                           판정 참조. 억지 전환 시 화면이 빈칸이 되므로 Yahoo 유지)
        #   · index_live/sectors_live = 실시간 미국 지수·우량 섹터(KIS · SH-8.14-A)
        # 셋 다 해석 브리핑 입력으로 **봇이 실제로 읽는다**(표시 전용 아님).
        "us_market": {
            **_read_us_market(state_dir),
            "futures_live": _us_futures_live(),
            **_us_realtime_live(settings),
        },
        # KR 실시간 지수·업종(owner 2026-07-22 · SH-8.12 그룹 C 배선): KIS 3콜(60s TTL).
        # 마감 후엔 마지막 포착값 + 그때의 관측시각(나이 노출). 해석 브리핑이 실제로 소비한다.
        "kr_index_live": _kr_index_live(settings),
        # KR-EC(owner 2026-07-19): 국장 실적 캘린더(추정 — DART 패턴 역산 L3 + 법정기한 L4).
        "kr_earnings": _read_kr_earnings(state_dir),
        # 해석 브리핑(로컬 LLM Advisor — 입력 = 이 스냅샷 자신·표시 전용·집행 게이트 아님).
        "interpretation": _read_interpretation(state_dir),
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
        # O-1: env 해석 = resolve_observe_dir 단일 지점(빈문자 split-brain 방지·reader 들과 SAME 해석).
        out = surface_snapshot_path(resolve_observe_dir(settings))
    write_json(out, snapshot)
    return out


__all__ = [
    "SHADOW_BOOK_FILENAME",
    "SURFACE_SNAPSHOT_SCHEMA",
    "annotate_position_plan_stops",
    "build_candidates_section",
    "build_intake_funnel_section",
    "build_performance_section",
    "build_positions_section",
    "build_scenarios_section",
    "build_shadow_performance_section",
    "build_shadow_positions_section",
    "build_surface_snapshot",
    "build_system_section",
    "build_watchlist_section",
    "export_surface_snapshot",
    "scan_freshness",
]
