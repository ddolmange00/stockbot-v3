"""운영표면 read-only 리더 — 봇이 export 한 단일 스냅샷 ``surface_snapshot.json`` 을 직독한다.

통점 e: 대시보드가 트레이딩 루프의 in-tick 스냅샷(``shared/state/dashboard.json``)이나 candidate 파일 glob
대신, 트레이드 러너가 주기적으로 durable 소스에서 조립해 쓴 **단일 표면 스냅샷**(``surface_snapshot.v1``,
생산자 = ``trade.infra.surface_export``)을 읽는다. 이로써 봇이 OFF 여도 마지막 스냅샷이 렌더된다(별도
프로세스의 export 를 파일로만 읽어 코어 import 0).

honest-blank vs broken-blank(통점 e 구분)
  · 스냅샷 파일 부재            → data_status="offline", 각 섹션 blank_reason("봇 export 전")
  · 스냅샷 파일 손상/구스키마   → data_status="broken", 각 섹션 error(사문 유실 방지)
  · 정상                       → data_status="live", 생산자가 실은 섹션(각 섹션이 자체 blank_reason/error 보유)

각 섹션(생산자가 이미 honest-blank/broken 을 필드로 구분)을 그대로 투영하되, symbol 행에 한글명을 조인한다
(name_resolver·부재 시 코드 그대로 fail-soft). 부재/손상 → 절대 raise 안 함·날조 안 함.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from trade.shared.utils.atomic_json import read_json_or_none

SURFACE_DASHBOARD_SCHEMA = "surface_snapshot.v1"

# 생산자 스키마 마커(trade.infra.surface_export.SURFACE_SNAPSHOT_SCHEMA). 구스키마 파일은 broken 처리.
_EXPECTED_SCHEMA = "surface_snapshot.v1"

_SECTION_KEYS = (
    "system", "performance", "positions", "scenarios", "watchlist", "candidates", "sector_rs",
    "intake_funnel", "us_market", "kr_earnings", "interpretation", "kr_index_live",
)


def _offline_section(reason: str) -> dict[str, Any]:
    return {"blank_reason": reason, "error": None}


def _broken_section(err: str) -> dict[str, Any]:
    return {"blank_reason": None, "error": err}


def _offline_snapshot(*, data_status: str, reason: str, error: str | None) -> dict[str, Any]:
    """스냅샷 부재/손상 시의 표면(각 섹션이 자체 blank_reason 또는 error 로 사유를 갖는다)."""
    section = _broken_section(error) if error else _offline_section(reason)
    snap: dict[str, Any] = {
        "schema_version": SURFACE_DASHBOARD_SCHEMA,
        "generated_at_utc": None,
        "data_status": data_status,
        "system": {
            "loop_running": False,
            "loops": {},
            "kill_switch_active": False,
            "kill_switch_reason": None,
            "mode": None,
            "env": None,
            "error": error,
        },
        "performance": {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "book_source": None,
            "pnl_basis": None,
            **section,
        },
        "positions": {"rows": [], "book_source": None, **section},
        "scenarios": {"watching": [], "entered": [], **section},
        "watchlist": {"rows": [], **section},
        "candidates": {
            "latest_file": None,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "items": [],
            "strategy_vocab": [],
            "trading_date": None,
            "scan_mode": None,
            "expires_at": None,
            "age_minutes": None,
            "freshness": "unknown",
            "top_score": None,
            "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
            "provenance": {"git_sha": None, "generator": None, "run_id": None},
            **section,
        },
        # 해석 브리핑(owner 2026-07-19): producer _read_interpretation blank 형상 미러.
        "interpretation": {
            "market_thesis": None, "us_impact_on_kr": None, "news_notes": [],
            "kr_news_notes": [], "caveats": None, "model": None,
            "generated_at_utc": None, "kst_date": None,
            **section,
        },
        # 전일 미국장(owner 2026-07-19): producer _read_us_market blank 형상 미러(§6 drift 가드).
        "us_market": {
            "quotes": [],
            "news": [],
            "sectors": [],
            "earnings": [],
            "econ_calendar": [],
            "kst_date": None,
            "fetched_at_utc": None,
            **section,
        },
        # KR-EC(2026-07-19): producer _read_kr_earnings blank 형상 미러(§6 drift 가드).
        "kr_earnings": {
            "rows": [],
            "kst_date": None,
            **section,
        },
        # KR 실시간 지수(2026-07-22 SH-8.12): producer _kr_index_live blank 형상 미러(§6 drift 가드).
        # 세 하위 블록 각각이 자기 rows/fetched_at_utc/blank_reason 을 갖는다 — 값과 관측시각은
        # 항상 같이 간다(하나만 있으면 화면이 나이를 모른다).
        "kr_index_live": {
            "index": {"rows": [], "fetched_at_utc": None, "source": "kis", **section},
            "kosdaq": {"rows": [], "fetched_at_utc": None, "source": "kis", **section},
            "sectors": {"rows": [], "fetched_at_utc": None, "source": "kis", **section},
            **section,
        },
        "sector_rs": {
            "sectors": [],
            "market": None,
            "ref_date": None,
            "asof": None,
            "age_minutes": None,
            "freshness": "unknown",
            **section,
        },
        "intake_funnel": {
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
            **section,
        },
    }
    return snap


class SurfaceReader:
    """표면 스냅샷을 read-only 로 읽어 섹션별 투영. 부재/손상 → honest offline/broken(무raise·무날조)."""

    def __init__(self, snapshot_path: str | Path, name_resolver: Any = None) -> None:
        self._path = Path(snapshot_path)
        # name_resolver: 코드→한글명(TickerNameResolver). None 이면 미해결(테스트=네트워크 회피, name=코드).
        self._names = name_resolver

    def state(self) -> dict[str, Any]:
        """표면 스냅샷 전체(섹션별 name 조인). 부재=offline·손상/구스키마=broken."""
        try:
            raw = read_json_or_none(self._path)
        except (ValueError, OSError) as exc:
            return _offline_snapshot(
                data_status="broken",
                reason="",
                error=f"표면 스냅샷 손상: {exc}"[:300],
            )
        if raw is None:
            return _offline_snapshot(
                data_status="offline",
                reason="표면 스냅샷 없음(정상 — 봇 export 전).",
                error=None,
            )
        if not isinstance(raw, dict) or raw.get("schema_version") != _EXPECTED_SCHEMA:
            return _offline_snapshot(
                data_status="broken",
                reason="",
                error="표면 스냅샷 스키마 불일치(구/미지원 버전).",
            )
        raw["data_status"] = "live"
        self._enrich_names(raw)
        return raw

    # ── 섹션 접근자(app.py 라우트가 호출) ─────────────────────────────────────────
    def section(self, key: str) -> dict[str, Any]:
        return self.state().get(key, {})

    # ── 코드→한글명 조인(부재 시 코드 그대로 fail-soft) ────────────────────────────
    def _enrich_names(self, snap: dict[str, Any]) -> None:
        if self._names is None:
            return
        symbols: set[str] = set()
        for row in _rows(snap.get("positions"), "rows"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("watchlist"), "rows"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("candidates"), "top"):
            _add_symbol(symbols, row)
        for row in _rows(snap.get("candidates"), "items"):
            _add_symbol(symbols, row)
        for key in ("watching", "entered"):
            for row in _rows(snap.get("scenarios"), key):
                _add_symbol(symbols, row)
        if not symbols:
            return
        nm = self._names.name_map(sorted(symbols))
        for sec_key, row_key in (
            ("positions", "rows"), ("watchlist", "rows"), ("candidates", "top"),
            ("candidates", "items"),
            ("scenarios", "watching"), ("scenarios", "entered"),
        ):
            for row in _rows(snap.get(sec_key), row_key):
                sym = row.get("symbol") if isinstance(row, dict) else None
                if isinstance(sym, str) and sym:
                    row["name"] = nm.get(sym, sym)


def _rows(section: Any, key: str) -> list[Any]:
    if not isinstance(section, dict):
        return []
    rows = section.get(key)
    return rows if isinstance(rows, list) else []


def _add_symbol(acc: set[str], row: Any) -> None:
    if isinstance(row, dict):
        sym = row.get("symbol")
        if isinstance(sym, str) and sym:
            acc.add(sym)
