"""미장(US) 후보 read-only 리더 — U3 스캐너가 쓴 최신 ``US_*.json``(candidate.v1) 직독.

국장과 달리 미장은 아직 상주 러너/표면 export 가 없다(U4 shadow 이후) — U3 의 수동 스캔 산출물
(``data/us/observe/candidates/US_<mode>_<date>.json``)이 유일한 durable 소스라 이 리더가 그 파일을
직접 읽는다. US 표면 export 가 생기면(us_flow/plan.md §5 열린 결정) 이 리더는 국장 SurfaceReader
동형으로 스냅샷 직독으로 갈아탄다(라우트 계약은 유지).

원칙: read-only·재계산 0(화이트리스트 투영만)·부재=offline·손상=broken(무raise·무날조).
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from trade.shared.utils.atomic_json import read_json_or_none

# U3 산출 루트(us_trade/paths.py US_DATA_OBSERVE_DIR 와 동일 리터럴 — 대시보드는 us_trade 를 import
# 하지 않는다: 표면 소비 허용 범위는 trade.shared 뿐이라 값만 미러·env US_DASHBOARD_CANDIDATES_DIR 오버라이드).
DEFAULT_US_CANDIDATES_DIR = "data/us/observe/candidates"

_ITEM_FIELDS_NUMERIC = ("context_score", "intraday_potential_score", "swing_context_score")


def _offline(reason: str | None, error: str | None) -> dict[str, Any]:
    return {
        "available": False,
        "latest_file": None,
        "trading_date": None,
        "scan_mode": None,
        "created_at_utc": None,
        "age_minutes": None,
        "count": 0,
        "items": [],
        "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
        "provenance": {"run_id": None, "generator": None},
        "blank_reason": reason,
        "error": error,
    }


class UsObserveReader:
    """최신 US candidate 파일 1개를 whitelist 투영으로 서빙(파일명 정렬 = 최신)."""

    def __init__(self, candidates_dir: str | Path = DEFAULT_US_CANDIDATES_DIR) -> None:
        self._dir = Path(candidates_dir)

    def state(self) -> dict[str, Any]:
        try:
            files = sorted(
                (p for p in self._dir.glob("US_*.json") if p.is_file()),
                key=lambda p: p.stat().st_mtime,
                reverse=True,
            )
        except OSError as exc:
            return _offline(None, f"US 후보 디렉토리 접근 실패: {exc}"[:300])
        if not files:
            return _offline("US 후보 파일 없음(정상 — 미장 스캔 전·U3 수동 러너).", None)
        latest = files[0]
        try:
            doc = read_json_or_none(latest)
        except (OSError, ValueError) as exc:
            return _offline(None, f"US 후보 파일 손상: {exc}"[:300])
        if not isinstance(doc, dict):
            return _offline(None, "US 후보 파일이 JSON 객체가 아님.")

        raw = doc.get("candidates")
        items: list[dict[str, Any]] = []
        for c in raw if isinstance(raw, list) else []:
            if not isinstance(c, dict):
                continue
            types = c.get("candidate_types")
            votes = c.get("engine_votes")
            levels = c.get("key_levels") if isinstance(c.get("key_levels"), dict) else {}
            item: dict[str, Any] = {
                "rank": c.get("rank"),
                "symbol": str(c.get("symbol") or ""),
                "candidate_types": [t for t in types if isinstance(t, str)]
                if isinstance(types, list) else [],
                "capture_price": c.get("capture_price"),
                "prior_high": levels.get("prior_high"),
                "resistance": levels.get("resistance"),
                # US scout 는 vote 를 {engine, family, pctile, raw} dict 로 싣는다 — 표시용 투영만.
                "votes": [
                    {"engine": v.get("engine"), "pctile": v.get("pctile")}
                    for v in (votes if isinstance(votes, list) else [])
                    if isinstance(v, dict)
                ],
            }
            for f in _ITEM_FIELDS_NUMERIC:
                item[f] = c.get(f)
            items.append(item)

        dq = doc.get("data_quality") if isinstance(doc.get("data_quality"), dict) else {}
        prov = doc.get("provenance") if isinstance(doc.get("provenance"), dict) else {}
        stale = dq.get("stale_symbols")
        return {
            "available": True,
            "latest_file": latest.name,
            "trading_date": doc.get("trading_date"),
            "scan_mode": doc.get("scan_mode"),
            "created_at_utc": doc.get("created_at_utc"),
            "age_minutes": _age_minutes(doc.get("created_at_utc")),
            "count": len(items),
            "items": items,
            "data_quality": {
                "status": dq.get("status"),
                "provider": dq.get("provider"),
                "stale_symbol_count": len(stale) if isinstance(stale, list) else 0,
            },
            "provenance": {"run_id": prov.get("run_id"), "generator": prov.get("generator")},
            "blank_reason": None if items else "최신 US 스캔 결과 후보 0건.",
            "error": None,
        }


def _age_minutes(created_iso: Any) -> float | None:
    if not isinstance(created_iso, str) or not created_iso:
        return None
    raw = created_iso.strip()
    if raw.endswith("Z"):
        raw = raw[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(raw)
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=UTC)
    return round((datetime.now(tz=UTC) - dt).total_seconds() / 60.0, 1)
