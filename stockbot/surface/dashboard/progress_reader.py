"""SH-8.2/SH-8.7 — 계층별 실증 진행 상황 + 데이터 정직성 리더 (read-only · 손기록 비참조).

owner 지적: "작업만 하고 plan/phase 기록을 안 한다" + "내가 일일이 확인 못 한다". 이 리더는
``flow_V2/*/plan.md``·``PHASES.md`` 같은 손기록을 **절대 읽지 않는다** — 기록 누락이 그대로 화면에
재현되면 문제가 해결되지 않는다. 대신 코드·git·실제 산출 파일에서만 사실을 도출한다.

4개 섹션:
  1. 데이터 정직성(SH-8.7) — surface_snapshot.json/*_index_history.json 신선도·결손·정직-실패 검출
  2. 계층별 실증 — 코드량·테스트 참조·런타임 산출물·최근 커밋·판정(가동/정체/미가동/매핑 미정의)
  3. 자동 검출 결함 — 호출부 0건 후보(grep 기반) + 자백형 dead code(주석 키워드)
  4. 계측 완결성 — trade_events counterfactual 파티션의 날짜별 필드 채움률

전부 read-only. 어떤 파일도 쓰지 않는다. 결과는 프로세스 메모리에 60초 TTL 캐시(요청마다 전체
스캔하면 페이지가 느려진다 — owner 명시).

SH-8.7(2026-07-22 owner 지적: "실시간이 없어진 채로 남아있는게 너무 많아, 내가 일일이 다 찾아야
해?") — data_health 섹션은 owner 가 그날 수동으로 찾은 3건을 상시 자동 검출로 승격한다:
  A. 신선도 위반 — 섹션별 asof/fetched_at 나이가 기대 주기(섹션마다 다름) 초과.
  B. 결손 연속일 — kospi/kosdaq_index_history.json 의 평일 연속 None 런.
  C. blank_reason 미설정 — 섹션/부속 구조가 비었는데 blank_reason·error 둘 다 없는 "조용한 None".
  D. krx_index_history 의 failures envelope(SH-8.5) 소비 — 이전엔 아무도 안 읽었다.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import time
from collections import Counter
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.markets.kr.calendar.market_session import KR_SESSION_COMPLETE, KST
from stockbot.shared.utils.process_probe import run_without_console
from stockbot.shared.utils.time_utils import parse_iso_or_none

_TTL_SECONDS = 60.0

# ---------------------------------------------------------------------------
# 계층 -> 코드 디렉터리(stockbot/ 트리). 한 계층이 여러 패키지로 나뉜 경우 튜플로 전부 적는다.
# ---------------------------------------------------------------------------
_LAYER_ORDER: tuple[str, ...] = (
    "entry", "execute", "infra", "learn", "levels",
    "manage", "observe", "risk", "shared", "strategy", "surface",
)
_LAYER_CODE_DIRS: dict[str, tuple[str, ...]] = {
    "entry": ("stockbot/entry",),
    "execute": ("stockbot/execution",),
    "infra": ("stockbot/app",),
    "learn": ("stockbot/learning",),
    "levels": ("stockbot/structure",),
    "manage": ("stockbot/position",),
    "observe": ("stockbot/market_data", "stockbot/markets"),
    "risk": ("stockbot/risk",),
    "shared": ("stockbot/shared",),
    "strategy": ("stockbot/strategies", "stockbot/scenario"),
    "surface": ("stockbot/surface",),
}
# 테스트 참조 판정에 쓰는 import 패턴(파일 내용에 이 substring 이 있으면 그 계층 참조로 센다).
_LAYER_TEST_PATTERNS: dict[str, tuple[str, ...]] = {
    "entry": ("stockbot.entry",),
    "execute": ("stockbot.execution",),
    "infra": ("stockbot.app",),
    "learn": ("stockbot.learning",),
    "levels": ("stockbot.structure",),
    "manage": ("stockbot.position",),
    "observe": ("stockbot.market_data", "stockbot.markets"),
    "risk": ("stockbot.risk",),
    "shared": ("stockbot.shared",),
    "strategy": ("stockbot.strategies", "stockbot.scenario"),
    "surface": ("stockbot.surface",),
}


@dataclass(frozen=True)
class ArtifactSpec:
    """계층이 만들어야 할 런타임 산출물 위치. ``dirs`` 는 복수 후보(모드-파티션 등)를 허용하고
    전부 합쳐 최신 파일을 고른다."""

    dirs: tuple[str, ...]
    glob: str
    evidence: str


# 계층 -> 산출물 spec. 전부 실제 producer 코드를 직접 확인(file:line)한 근거. None = 이 계층은
# 자기 소유 영속 산출물이 없다(교차계층 라이브러리/계산-only 층) -> "매핑 미정의"로 정직 표기
# (날조 금지 — owner 명시 제약).
_LAYER_ARTIFACTS: dict[str, ArtifactSpec | None] = {
    "entry": ArtifactSpec(
        ("data/state",), "scenario_queue.json",
        "stockbot/scenario/scenario_queue.py:675 ScenarioQueue.__init__ 기본경로 = scenario_queue_path() "
        "(architecture.md: 진입 권위 원장 = 시나리오 큐)",
    ),
    "execute": ArtifactSpec(
        ("data/ledger/paper", "data/ledger/counterfactual"), "reconciliation_log-*.jsonl",
        "stockbot/app/runtime/order_loop.py:7653,7934 reconcile_log = runtime.partition.log_dir / "
        "'reconciliation_log.jsonl' (stockbot/execution/order_reconciler.py Reconciler.finding_sink 소비처)",
    ),
    "infra": ArtifactSpec(
        ("data/ledger/counterfactual",), "trade_events-*.jsonl",
        "stockbot/learning/trade_journal_sink.py — TRADE_EVENTS_STEM 파티션 writer(journal sink)",
    ),
    "learn": ArtifactSpec(
        ("data/learning/verdict_reports",), "*.json",
        "scripts/ops/stock_analysis_worker.py:_run_eod_verdict_once -> scripts/run_eod_verdict.py "
        "-> stockbot.learning.measurement.reject_tracker.{tag_verdict,verdict_runner} -> verdict_reports_dir()",
    ),
    "levels": None,  # stockbot/structure 는 build_level_map() 계산 결과를 후보 payload 에 embed만 한다
    # (stockbot/app/scan/candidate_writer.py 소비) — 자기 소유 영속 파일이 없다.
    "manage": ArtifactSpec(
        ("data/state/paper", "data/state/counterfactual"), "runtime_state.json",
        "stockbot/position/position_store.py:587 PositionStore.__init__ -> state_dir/'runtime_state.json' "
        "(stockbot/app/runtime/order_loop.py 가 mode 파티션 state_dir 로 생성)",
    ),
    "observe": ArtifactSpec(
        ("data/observe/candidates",), "*.json",
        "stockbot/app/scan/candidate_writer.py — CandidateWriter(스캐너 funnel 최종 산출)",
    ),
    "risk": ArtifactSpec(
        ("data/state",), "kill_switch.json",
        "stockbot/risk/kill_switch.py — 단일 kill_switch.json state 파일(shared/state root)",
    ),
    "shared": None,  # architecture.md: "기저 — 프로젝트-내 상위 레이어 의존 0"인 순수 라이브러리 층.
    # 자기 산출물 없이 전 계층이 공유 소비(paths/kis/quant/contracts/utils) — 마땅한 대응 경로가 없다.
    "strategy": ArtifactSpec(
        ("data/state",), "watchlist.json",
        "stockbot/scenario/watchlist.py WatchlistCurationStore — data/state/watchlist.json",
    ),
    "surface": ArtifactSpec(
        ("data/observe",), "surface_snapshot.json",
        "stockbot/surface/surface_export.py 산출(surface_snapshot.v1) -> stockbot/surface/dashboard/surface_reader.py 직독 소비"
        "(surface_export.py 는 infra 코드 위치이나 산출물은 surface 계층의 계약 파일)",
    ),
}

_FRESH_DAYS = 3.0  # "최신" 임계 — owner 명시 없음, 실측 캘린더 기준 상식적 값(SH-8.2 자체 판정 기준)

# ---------------------------------------------------------------------------
# 섹션 2 — 자동 검출 결함
# ---------------------------------------------------------------------------
_CORPUS_DIRS: tuple[str, ...] = ("stockbot", "scripts")
_TOKEN_RE = re.compile(r"[A-Za-z_]\w*")
_TOP_LEVEL_DEF_RE = re.compile(r"^(?:def|class)\s+([A-Za-z_]\w*)")
_CONFESSION_KEYWORDS: tuple[str, ...] = ("dead config", "미배선", "deferred", "호출부 0", "unwired")

# ---------------------------------------------------------------------------
# 섹션 3 — 계측 완결성 (trade_events counterfactual 파티션)
# ---------------------------------------------------------------------------
_ENTRY_FIELDS: tuple[tuple[str, str], ...] = (
    ("policy_version", "policy_version"),
    ("policy_config_hash", "policy_config_hash"),
    ("feature_snapshot.scenario_entry", "feature_snapshot.scenario_entry"),
    ("feature_snapshot.scenario_stop", "feature_snapshot.scenario_stop"),
)
_CLOSED_FIELDS: tuple[tuple[str, str], ...] = (
    ("excursions", "excursions"),
    ("giveback_r", "giveback_r"),
    ("pnl.realized_r_multiple", "pnl.realized_r_multiple"),
    ("pnl.realized_net_pnl_krw", "pnl.realized_net_pnl_krw"),
    ("exit_reason", "exit_reason"),
)

# ---------------------------------------------------------------------------
# SH-8.7 — 데이터 정직성(data_health). surface_snapshot.json + *_index_history.json 직독.
# 전부 read-only(어떤 파일도 쓰지 않음) · 외부 호출 0 · trade/ 코드 미접촉(디스크 JSON 직독만).
# ---------------------------------------------------------------------------
_SURFACE_SNAPSHOT_REL = "data/observe/surface_snapshot.json"
_INDEX_HISTORY_FILES: tuple[tuple[str, str], ...] = (
    ("kospi", "data/state/kospi_index_history.json"),
    ("kosdaq", "data/state/kosdaq_index_history.json"),
)

# A. 신선도 임계 — 근거 없는 필드는 등재하지 않는다(정직 표기 · 원칙 A). 근거는 각 상수 옆 주석.
_WATCHLIST_EOD_STALE_HOURS = 33.0
# 근거: watchlist eod_close 폴백(stockbot/surface/surface_export.py:723-729)은 watch_marks.json 을 읽고,
# 그 파일은 scan_orchestrator 의 스캔 패스가 쓴다(stockbot/app/scan/scan_orchestrator.py:1006
# _write_watch_marks). 그 스캔 파이프라인 자체가 문서화한 최대 정상 갭 = 26h(surface_export.py:104
# _SCAN_FRESH_MAX_MIN, 슬롯 스케줄 11:30→익일 08:30). KRX 종가 확정(15:30 KST)과 스캔 슬롯 오픈
# (08:30 KST) 사이 버퍼 ~7h 를 더해 33h — 이 시간을 넘으면 최소 1 거래일 갱신이 통째로 누락된 것.
_LIVE_MARK_STALE_EVIDENCE = (
    "current_price_stale=True(producer 자체 계산 — stockbot/surface/surface_export.py:113 "
    "_MARK_STALE_MAX_MIN=5min 그대로 승계, 재계산·중복 임계 도입 안 함)"
)
_US_FUTURES_STALE_SECONDS = 600.0
# 근거: stockbot/surface/surface_export.py:1514 _US_FUTURES_TTL_SEC=90s(라이브 재조회 주기) + 표면 export
# 데몬 주기 10s(stockbot/app/runner.py:97 _DEFAULT_SURFACE_EXPORT_SEC) — 정상 동작 시 수십 초 내
# 항상 최신이어야 한다. 600s(10분)는 관대한 상한. 실패 시 마지막 성공값을 blank_reason 없이 그대로
# 유지하는 은닉 경로가 있어(surface_export.py:1575-1577) 이 임계가 그 사각을 잡는 유일한 장치다.
_PRODUCER_FRESHNESS_SECTIONS: tuple[str, ...] = ("candidates", "sector_rs", "intake_funnel")
# candidates/sector_rs/intake_funnel 은 producer 가 이미 scan_freshness()(surface_export.py:167)로
# fresh/recent/stale/unknown 을 계산해 싣는다 — 별도 임계를 재정의하지 않고 producer 판정을 그대로
# 승계한다(원칙 3: 코드 중복 생성 금지). "stale" 만 위반으로 본다("recent"=주말 갭 허용, 정상).

_DATA_HEALTH_UNDEFINED_THRESHOLDS: tuple[str, ...] = (
    "positions.rows[*] — 개별 가격 asof/staleness 필드가 스키마에 없음(포지션은 forecast_trace.at 만 있고 "
    "가격 관측 시각 필드가 없다) — 검출기가 만들지 않는다(원칙 A: 근거 없이 임계 도입 금지).",
    "performance/system — 섹션 자체에 asof/fetched_at류 필드 없음(런타임 상태 스냅샷).",
    "interpretation.generated_at_utc — LLM 브리핑은 source_fingerprint 변경시에만 재생성"
    "(stockbot/analysis/interpretation_brief.py) — 고정 재생성 주기 근거 없음.",
    "kr_earnings — kst_date(날짜)만 있고 *_at_utc 류 시각 필드 없음.",
)

# B. 결손 연속일(평일만). owner 실사고 재현치 = kosdaq 5거래일 연속. 기본 2, env override.
_HISTORY_GAP_MIN_TRADING_DAYS_DEFAULT = 2
_HISTORY_GAP_MIN_DAYS_ENV = "DATA_HEALTH_HISTORY_GAP_MIN_DAYS"

# C. blank_reason — 상단 섹션 중 "비었다"를 판정할 수 있는 핵심 필드(그 섹션이 스스로 blank_reason 을
# 실는 계약을 이미 갖고 있는 것만 대상 — 계약 없는 섹션에 검출기가 새 계약을 발명하지 않는다).
_TOP_SECTION_EMPTY_PREDICATES: dict[str, Any] = {
    "positions": lambda v: not (v.get("rows") or []),
    "watchlist": lambda v: not (v.get("rows") or []),
    "kr_earnings": lambda v: not (v.get("rows") or []),
    "candidates": lambda v: not v.get("count"),
    "sector_rs": lambda v: not (v.get("sectors") or []),
    "intake_funnel": lambda v: not v.get("candidates"),
    "scenarios": lambda v: not (v.get("watching") or []) and not (v.get("entered") or []),
    "performance": lambda v: not v.get("realized_pnl_date"),
    "us_market": lambda v: not (v.get("quotes") or []) and not (v.get("news") or []),
    "interpretation": lambda v: not v.get("market_thesis"),
}
# market_context(candidates 하위 nested dict — 자체 blank_reason 보유)의 regime 파생 필드. 2026-07-21
# lead 수동 발견 실물: index_history 결손(B) 이후 kospi/kosdaq 아래 이 필드들이 전부 None 인데
# market_context.blank_reason 은 그대로 None(정직-실패 규약 미이행) — owner 가 화면에서 "—" 로 본 것.
_MARKET_CONTEXT_REGIME_FIELDS: tuple[str, ...] = ("trend_state", "composite_regime")


def _read_json_dict(path: Path) -> dict[str, Any] | None:
    """디스크 JSON -> dict. 부재/손상/비-dict = None(honest — 검출기가 예외로 죽지 않는다)."""
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError:
        return None
    try:
        data = json.loads(raw)
    except ValueError:
        return None
    return data if isinstance(data, dict) else None


def _history_gap_min_trading_days() -> int:
    raw = os.environ.get(_HISTORY_GAP_MIN_DAYS_ENV)
    if raw is None:
        return _HISTORY_GAP_MIN_TRADING_DAYS_DEFAULT
    try:
        v = int(raw)
    except ValueError:
        return _HISTORY_GAP_MIN_TRADING_DAYS_DEFAULT
    return v if v > 0 else _HISTORY_GAP_MIN_TRADING_DAYS_DEFAULT


def _eod_close_asof_to_utc(date_str: Any) -> datetime | None:
    """워치리스트 eod_close 폴백의 ``current_price_asof``("YYYY-MM-DD" 거래일)를 그 거래일 KRX
    마감 확정 시각(``KR_SESSION_COMPLETE``=15:30 KST — market_session.py SSOT, 리터럴 재선언 금지)
    의 UTC 순간으로 근사한다. 포맷 불일치(예: live 마크의 full ISO)는 None(정직 skip)."""
    if not isinstance(date_str, str) or len(date_str) != 10 or date_str[4] != "-" or date_str[7] != "-":
        return None
    try:
        d = datetime.strptime(date_str, "%Y-%m-%d").date()
    except ValueError:
        return None
    return datetime.combine(d, KR_SESSION_COMPLETE, tzinfo=KST).astimezone(UTC)


def _watchlist_freshness_violations(watchlist: dict[str, Any], now: datetime) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for row in (watchlist.get("rows") or []):
        if not isinstance(row, dict):
            continue
        basis = row.get("price_basis")
        symbol = row.get("symbol")
        if basis == "live":
            if row.get("current_price_stale") is True:
                out.append({
                    "section": "watchlist.rows", "symbol": symbol, "price_basis": basis,
                    "asof": row.get("current_price_asof"),
                    "age_minutes": row.get("current_price_age_min"),
                    "reason": _LIVE_MARK_STALE_EVIDENCE,
                })
        elif basis == "eod_close":
            close_at = _eod_close_asof_to_utc(row.get("current_price_asof"))
            if close_at is None:
                continue
            age_h = (now - close_at).total_seconds() / 3600.0
            if age_h > _WATCHLIST_EOD_STALE_HOURS:
                out.append({
                    "section": "watchlist.rows", "symbol": symbol, "price_basis": basis,
                    "asof": row.get("current_price_asof"), "age_hours": round(age_h, 1),
                    "threshold_hours": _WATCHLIST_EOD_STALE_HOURS,
                    "reason": f"eod_close asof 나이 {round(age_h, 1)}h > 임계 {_WATCHLIST_EOD_STALE_HOURS}h"
                    "(최소 1 거래일 갱신 누락)",
                })
    return out


def _scenario_freshness_violations(scenarios: dict[str, Any]) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for lane_key in ("watching", "entered"):
        for row in (scenarios.get(lane_key) or []):
            if isinstance(row, dict) and row.get("current_price_stale") is True:
                out.append({
                    "section": f"scenarios.{lane_key}", "symbol": row.get("symbol"),
                    "asof": row.get("current_price_asof"),
                    "age_minutes": row.get("current_price_age_min"),
                    "reason": _LIVE_MARK_STALE_EVIDENCE,
                })
    return out


def _producer_freshness_violations(snapshot: dict[str, Any]) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for sec in _PRODUCER_FRESHNESS_SECTIONS:
        v = snapshot.get(sec)
        if not isinstance(v, dict):
            continue
        if v.get("freshness") == "stale":
            out.append({
                "section": sec, "freshness": "stale", "age_minutes": v.get("age_minutes"),
                "reason": "producer 자체 scan_freshness()=stale(surface_export.py:167 그대로 승계)",
            })
    return out


def _futures_freshness_violation(snapshot: dict[str, Any], now: datetime) -> dict[str, Any] | None:
    um = snapshot.get("us_market")
    fl = um.get("futures_live") if isinstance(um, dict) else None
    if not isinstance(fl, dict):
        return None
    fetched_at = parse_iso_or_none(fl.get("fetched_at_utc"))
    if fetched_at is None:
        return None
    age_s = (now - fetched_at).total_seconds()
    if age_s <= _US_FUTURES_STALE_SECONDS:
        return None
    return {
        "section": "us_market.futures_live", "fetched_at_utc": fl.get("fetched_at_utc"),
        "age_seconds": round(age_s, 1), "threshold_seconds": _US_FUTURES_STALE_SECONDS,
        "reason": f"fetched_at_utc 나이 {round(age_s, 1)}s > 임계 {_US_FUTURES_STALE_SECONDS}s"
        "(TTL/export 주기 대비 이상 — 실패-시-마지막값-유지 은닉 경로 의심, blank_reason 은 그대로 None일 수 있음)",
    }


def _freshness_violations(snapshot: dict[str, Any], now: datetime) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    out += _watchlist_freshness_violations(snapshot.get("watchlist") or {}, now)
    out += _scenario_freshness_violations(snapshot.get("scenarios") or {})
    out += _producer_freshness_violations(snapshot)
    fut = _futures_freshness_violation(snapshot, now)
    if fut is not None:
        out.append(fut)
    return out


def _index_history_gap_report(idx_name: str, path: Path, min_run: int) -> dict[str, Any]:
    rel = f"data/state/{idx_name}_index_history.json"
    data = _read_json_dict(path)
    bars = data.get("bars") if isinstance(data, dict) else None
    if not isinstance(bars, dict):
        return {
            "index": idx_name, "path": rel, "available": False,
            "error": "파일 부재/손상 — bars 필드 없음",
        }
    weekday_dates: list[str] = []
    for d in sorted(bars):
        try:
            wd = datetime.strptime(d, "%Y%m%d").weekday()
        except ValueError:
            continue
        if wd < 5:
            weekday_dates.append(d)
    weekday_none = [d for d in weekday_dates if bars.get(d) is None]
    trailing_run = 0
    last_non_none: str | None = None
    for d in reversed(weekday_dates):
        if bars.get(d) is None:
            trailing_run += 1
        else:
            last_non_none = d
            break
    pct = round(100.0 * len(weekday_none) / len(weekday_dates), 1) if weekday_dates else None
    return {
        "index": idx_name, "path": rel, "available": True,
        "trailing_weekday_none_run": trailing_run,
        "last_non_none_trading_date": last_non_none,
        "weekday_total": len(weekday_dates),
        "weekday_none_total": len(weekday_none),
        "weekday_none_pct": pct,
        "min_run_threshold": min_run,
        "violation": trailing_run >= min_run,
    }


def _top_section_blank_reason_violations(snapshot: dict[str, Any]) -> list[dict[str, Any]]:
    out: list[dict[str, Any]] = []
    for sec, is_empty in _TOP_SECTION_EMPTY_PREDICATES.items():
        v = snapshot.get(sec)
        if not isinstance(v, dict) or "blank_reason" not in v:
            continue
        try:
            empty = bool(is_empty(v))
        except (TypeError, AttributeError):
            continue
        if empty and v.get("blank_reason") is None and v.get("error") is None:
            out.append({"section": sec, "reason": "핵심 필드가 비었는데 blank_reason/error 둘 다 None"})
    return out


def _market_context_blank_reason_violation(snapshot: dict[str, Any]) -> dict[str, Any] | None:
    cands = snapshot.get("candidates")
    mc = cands.get("market_context") if isinstance(cands, dict) else None
    if not isinstance(mc, dict):
        return None
    null_markets = [
        mkt for mkt in ("kospi", "kosdaq")
        if isinstance(mc.get(mkt), dict)
        and all(mc[mkt].get(f) is None for f in _MARKET_CONTEXT_REGIME_FIELDS)
    ]
    if not null_markets or mc.get("blank_reason") is not None:
        return None
    return {
        "section": "candidates.market_context", "null_markets": null_markets,
        "checked_fields": list(_MARKET_CONTEXT_REGIME_FIELDS),
        "reason": "regime 파생 필드가 전부 None 인데 blank_reason 은 None"
        "(index_history 결손[B]과 상관 가능 — producer 코드는 추적 범위 밖, 관측 사실만)",
    }


def _blank_reason_section_summary(snapshot: dict[str, Any]) -> dict[str, Any]:
    supporting = [
        sec for sec in _TOP_SECTION_EMPTY_PREDICATES
        if isinstance(snapshot.get(sec), dict) and "blank_reason" in snapshot[sec]
    ]
    currently_set = [sec for sec in supporting if snapshot[sec].get("blank_reason") is not None]
    return {
        "sections_supporting_blank_reason": supporting,
        "sections_with_blank_reason_currently_set": currently_set,
    }


def _krx_failures_section(root: Path) -> list[dict[str, Any]]:
    """SH-8.5 가 남긴 ``failures`` envelope(krx_index_history.py:save_cache/load_failures) 소비.
    이전엔 아무도 읽지 않았다(그 작업 보고서 자백: "SH-8.7 이 읽을 예정") — 이 함수가 그 배선이다."""
    out: list[dict[str, Any]] = []
    for idx_name, rel in _INDEX_HISTORY_FILES:
        data = _read_json_dict(root / rel)
        failures = data.get("failures") if isinstance(data, dict) else None
        if isinstance(failures, dict) and failures:
            items = sorted(failures.items())
            out.append({
                "index": idx_name, "path": rel, "n_failures": len(failures),
                "sample": dict(items[-20:]),
            })
    return out


def _dig(payload: Any, dotted: str) -> Any:
    v = payload
    for part in dotted.split("."):
        if not isinstance(v, dict):
            return None
        v = v.get(part)
    return v


def _filled(v: Any) -> bool:
    return v not in (None, "", [], {})


class ProgressReader:
    """계층별 코드/테스트/런타임 실증 + 결함 후보 + 계측 완결성(read-only·60s TTL 캐시)."""

    def __init__(self, root: str | Path, *, ttl_seconds: float = _TTL_SECONDS) -> None:
        self._root = Path(root).resolve()
        self._ttl = ttl_seconds
        self._cache: dict[str, Any] | None = None
        self._cache_at: float = -1.0

    # ------------------------------------------------------------------ public
    def report(self) -> dict[str, Any]:
        now = time.monotonic()
        if self._cache is not None and (now - self._cache_at) < self._ttl:
            return self._cache
        data: dict[str, Any] = {
            "schema_version": "progress.v1",
            "generated_at_epoch": time.time(),
            "data_health": self._data_health_section(),
            "layers": self._layers_section(),
            "defects": self._defects_section(),
            "instrumentation": self._instrumentation_section(),
        }
        self._cache = data
        self._cache_at = now
        return data

    # ------------------------------------------------------------------ SH-8.7 데이터 정직성
    def _data_health_section(self) -> dict[str, Any]:
        now = datetime.now(UTC)
        snapshot = _read_json_dict(self._root / _SURFACE_SNAPSHOT_REL) or {}
        min_run = _history_gap_min_trading_days()

        blank_violations = _top_section_blank_reason_violations(snapshot)
        mc_violation = _market_context_blank_reason_violation(snapshot)
        if mc_violation is not None:
            blank_violations.append(mc_violation)

        return {
            "schema_version": "data_health.v1",
            "checked_at_utc": now.isoformat(),
            "snapshot_path": _SURFACE_SNAPSHOT_REL,
            "snapshot_available": bool(snapshot),
            "freshness_violations": _freshness_violations(snapshot, now),
            "history_gaps": [
                _index_history_gap_report(idx_name, self._root / rel, min_run)
                for idx_name, rel in _INDEX_HISTORY_FILES
            ],
            "blank_reason": {
                "violations": blank_violations,
                **_blank_reason_section_summary(snapshot),
            },
            "krx_failures": _krx_failures_section(self._root),
            "thresholds": {
                "watchlist_eod_close_stale_hours": _WATCHLIST_EOD_STALE_HOURS,
                "us_futures_stale_seconds": _US_FUTURES_STALE_SECONDS,
                "history_gap_min_trading_days": min_run,
                "history_gap_min_trading_days_env": _HISTORY_GAP_MIN_DAYS_ENV,
                "producer_freshness_sections": list(_PRODUCER_FRESHNESS_SECTIONS),
                "undefined": list(_DATA_HEALTH_UNDEFINED_THRESHOLDS),
            },
        }

    # ------------------------------------------------------------------ 섹션 1
    def _code_stats(self, dirs: tuple[str, ...]) -> tuple[int, int]:
        n_files = 0
        n_lines = 0
        for d in dirs:
            base = self._root / d
            if not base.is_dir():
                continue
            for path in base.rglob("*.py"):
                n_files += 1
                try:
                    n_lines += len(path.read_text(encoding="utf-8", errors="replace").splitlines())
                except OSError:
                    continue
        return n_files, n_lines

    def _test_count(self, layer: str) -> int:
        patterns = _LAYER_TEST_PATTERNS[layer]
        tests_dir = self._root / "tests"
        if not tests_dir.is_dir():
            return 0
        count = 0
        for path in tests_dir.rglob("*.py"):
            try:
                text = path.read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            if any(p in text for p in patterns):
                count += 1
        return count

    def _artifact_stats(self, spec: ArtifactSpec) -> dict[str, Any]:
        candidates: list[Path] = []
        for d in spec.dirs:
            base = self._root / d
            if not base.is_dir():
                continue
            candidates.extend(base.glob(spec.glob))
        if not candidates:
            return {"file_count": 0, "latest_file": None, "latest_mtime_epoch": None}
        dated: list[tuple[float, Path]] = []
        for p in candidates:
            try:
                dated.append((p.stat().st_mtime, p))
            except OSError:
                continue
        if not dated:
            return {"file_count": len(candidates), "latest_file": None, "latest_mtime_epoch": None}
        dated.sort(key=lambda x: x[0], reverse=True)
        latest_mtime, latest_path = dated[0]
        return {
            "file_count": len(candidates),
            "latest_file": latest_path.relative_to(self._root).as_posix(),
            "latest_mtime_epoch": latest_mtime,
        }

    def _last_commit(self, dirs: tuple[str, ...]) -> dict[str, str | None] | None:
        try:
            res = run_without_console(
                ["git", "log", "-1", "--date=iso-strict", "--format=%ad|%s", "--", *dirs],
                cwd=self._root, capture_output=True, text=True, timeout=5.0, check=False,
            )
        except (OSError, subprocess.SubprocessError):
            return None
        line = (res.stdout or "").strip()
        if not line or "|" not in line:
            return None
        date, _, subject = line.partition("|")
        return {"date": date, "subject": subject}

    def _verdict(self, spec: ArtifactSpec | None, artifact: dict[str, Any] | None) -> str:
        if spec is None:
            return "매핑 미정의"
        assert artifact is not None
        if artifact["file_count"] == 0:
            return "미가동"
        latest = artifact["latest_mtime_epoch"]
        if latest is None:
            return "미가동"
        age_days = (time.time() - latest) / 86400.0
        return "가동" if age_days <= _FRESH_DAYS else "정체"

    def _layers_section(self) -> list[dict[str, Any]]:
        rows: list[dict[str, Any]] = []
        for layer in _LAYER_ORDER:
            code_dirs = _LAYER_CODE_DIRS[layer]
            n_files, n_lines = self._code_stats(code_dirs)
            spec = _LAYER_ARTIFACTS.get(layer)
            artifact = self._artifact_stats(spec) if spec is not None else None
            rows.append({
                "layer": layer,
                "code_dirs": list(code_dirs),
                "code_files": n_files,
                "code_lines": n_lines,
                "test_files_referencing": self._test_count(layer),
                "artifact": {
                    "spec_dirs": list(spec.dirs) if spec is not None else None,
                    "spec_glob": spec.glob if spec is not None else None,
                    "evidence": spec.evidence if spec is not None else None,
                    **(artifact or {"file_count": None, "latest_file": None, "latest_mtime_epoch": None}),
                },
                "last_commit": self._last_commit(code_dirs),
                "verdict": self._verdict(spec, artifact),
            })
        return rows

    # ------------------------------------------------------------------ 섹션 2
    def _corpus_token_counts(self) -> Counter[str]:
        counter: Counter[str] = Counter()
        for d in _CORPUS_DIRS:
            base = self._root / d
            if not base.is_dir():
                continue
            for path in base.rglob("*.py"):
                try:
                    text = path.read_text(encoding="utf-8", errors="replace")
                except OSError:
                    continue
                counter.update(_TOKEN_RE.findall(text))
        return counter

    def _zero_reference_candidates(self) -> list[dict[str, Any]]:
        """stockbot/**/*.py 의 top-level(비-private) def/class 중, 프로덕션 코드 전체(테스트 제외)에서
        이름 참조가 정의 줄 자기자신뿐(<=1)인 것 — 단순 word-count 기반(grep 동형). 오탐 가능 후보."""
        counter = self._corpus_token_counts()
        base = self._root / "stockbot"
        candidates: list[dict[str, Any]] = []
        if not base.is_dir():
            return candidates
        for path in sorted(base.rglob("*.py")):
            try:
                lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
            except OSError:
                continue
            rel = path.relative_to(self._root).as_posix()
            for i, line in enumerate(lines, start=1):
                m = _TOP_LEVEL_DEF_RE.match(line)
                if not m:
                    continue
                name = m.group(1)
                if name.startswith("_"):
                    continue
                if counter.get(name, 0) <= 1:
                    candidates.append({"name": name, "file": rel, "line": i})
        return candidates

    def _self_confessed_dead_code(self) -> list[dict[str, Any]]:
        """소스 줄에 dead-code 자백 키워드가 있는 줄 — 파일:라인. 'deferred' 는 정상 설계 용어
        (예: deferred-fill)와도 광범위 매치되는 알려진 오탐원(후보 라벨 필수·필터링하지 않고 그대로 노출)."""
        hits: list[dict[str, Any]] = []
        for d in _CORPUS_DIRS:
            base = self._root / d
            if not base.is_dir():
                continue
            for path in sorted(base.rglob("*.py")):
                try:
                    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
                except OSError:
                    continue
                rel = path.relative_to(self._root).as_posix()
                for i, line in enumerate(lines, start=1):
                    if any(kw in line for kw in _CONFESSION_KEYWORDS):
                        hits.append({"file": rel, "line": i, "text": line.strip()[:240]})
        return hits

    def _defects_section(self) -> dict[str, Any]:
        return {
            "zero_reference_candidates": self._zero_reference_candidates(),
            "self_confessed_dead_code": self._self_confessed_dead_code(),
            "confession_keywords": list(_CONFESSION_KEYWORDS),
        }

    # ------------------------------------------------------------------ 섹션 3
    def _instrumentation_section(self) -> dict[str, Any]:
        ledger_dir = self._root / "data" / "ledger" / "counterfactual"
        try:
            paths = sorted(ledger_dir.glob("trade_events-*.jsonl"))
        except OSError:
            paths = []
        partitions: list[dict[str, Any]] = []
        for path in paths:
            date = path.stem.removeprefix("trade_events-")
            entries: list[dict[str, Any]] = []
            closed: list[dict[str, Any]] = []
            malformed = 0
            try:
                raw_lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
            except OSError:
                continue
            for raw in raw_lines:
                if not raw.strip():
                    continue
                try:
                    rec = json.loads(raw)
                except ValueError:
                    malformed += 1
                    continue
                if not isinstance(rec, dict):
                    malformed += 1
                    continue
                payload = rec.get("payload")
                payload = payload if isinstance(payload, dict) else {}
                et = rec.get("event_type")
                if et == "ENTRY_SNAPSHOT":
                    entries.append(payload)
                elif et == "TRADE_CLOSED":
                    closed.append(payload)
            entry_fill = {
                label: sum(1 for p in entries if _filled(_dig(p, dotted)))
                for dotted, label in _ENTRY_FIELDS
            }
            closed_fill = {
                label: sum(1 for p in closed if _filled(_dig(p, dotted)))
                for dotted, label in _CLOSED_FIELDS
            }
            partitions.append({
                "date": date,
                "n_entry_snapshot": len(entries),
                "n_trade_closed": len(closed),
                "malformed_lines": malformed,
                "entry_fields_filled": entry_fill,
                "closed_fields_filled": closed_fill,
            })
        return {
            "source_dir": str(ledger_dir.relative_to(self._root)),
            "entry_field_paths": [d for d, _ in _ENTRY_FIELDS],
            "closed_field_paths": [d for d, _ in _CLOSED_FIELDS],
            "partitions": partitions,
        }


__all__ = ["ArtifactSpec", "ProgressReader"]
