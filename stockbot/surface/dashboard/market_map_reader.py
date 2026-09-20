"""데스크 v2 시장 맵 판독기(read-only) — 전 상장 종목을 섹터→종목 2레벨로 투영한다.

소스 3개, 전부 **디스크 캐시 직독**(대시보드는 keyless·네트워크 0 — ``universe_reader`` 와 같은 경계):

  · KR 분류 = ``kis_sector_master.json`` + ``kis_sector_names.json``(``load_cached_taxonomy``)
  · KR 시총 = ``kis_value_master.json``(``load_value_master_cache`` → ``market_cap_100m``)
  · US 멤버십 = ``us_universe_master.json``(거래소만 — 섹터·시총은 아직 수집되지 않는다)

정직성 규약(``ARCHITECTURE.md`` §2-c · handoff quality 상태): 값이 없는 축은 ``null`` + ``quality``
``MISSING`` 으로 그대로 내보낸다. US 섹터를 "기타"로 채우거나 시총 0 으로 강등하지 않는다.
파일이 갱신되면 mtime 으로 자동 재적재하고, 부재·손상은 그 축만 비우고 ``blank_reasons`` 에 사유를
남긴다(다른 축은 그대로 살아 있다).
"""
from __future__ import annotations

import json
import threading
from pathlib import Path
from typing import Any

from stockbot.markets.kr.sources.kis_sector_master import (
    load_cached_taxonomy,
    load_value_master_cache,
)
from stockbot.shared.paths import (
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
    us_universe_master_cache_path,
)

SCHEMA_VERSION = "market_map.v1"
_KR_UNCLASSIFIED_SECTOR = "0000"
_US_UNIVERSE_SCHEMA = "us_universe_master.v1"


def _mtime(path: Path) -> float | None:
    try:
        return path.stat().st_mtime
    except OSError:
        return None


class MarketMapReader:
    def __init__(self, state_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)
        self._watched = (
            Path(kis_sector_master_cache_path(state_dir)),
            Path(kis_sector_names_cache_path(state_dir)),
            Path(kis_value_master_cache_path(state_dir)),
            Path(us_universe_master_cache_path(state_dir)),
        )
        self._stamp: tuple[float | None, ...] | None = None
        self._payload: dict[str, Any] | None = None
        self._lock = threading.Lock()

    # ── 적재 ────────────────────────────────────────────────────────────────
    def _build(self) -> dict[str, Any]:
        blank_reasons: list[str] = []
        nodes: list[dict[str, Any]] = []
        sectors: dict[str, dict[str, Any]] = {}
        asof: dict[str, str | None] = {"kr_sector": None, "kr_value": None, "us_universe": None}

        # KR 분류 + 시총
        taxonomy = load_cached_taxonomy(self._state_dir)
        if taxonomy is None:
            # 로더는 부재·구버전·손상을 전부 None 으로 접는다 — 화면 사유는 둘을 갈라 말한다
            # (손상 파일을 "아직 생성 전"으로 읽으면 운영자가 영원히 기다린다).
            if self._watched[0].exists():
                blank_reasons.append(
                    "KR 종목 마스터 캐시 손상 또는 구버전(kis_sector_master.json) — 스캔 재실행으로 재생성."
                )
            else:
                blank_reasons.append(
                    "KR 종목 마스터 캐시 없음(kis_sector_master.json — 스캔/앱 최초 기동 후 생성)."
                )
        else:
            if taxonomy.unresolved_sector_codes:
                codes = ", ".join(taxonomy.unresolved_sector_codes[:8])
                more = len(taxonomy.unresolved_sector_codes) - 8
                blank_reasons.append(
                    f"KR 업종명 미해석 코드 {len(taxonomy.unresolved_sector_codes)}건"
                    f"({codes}{f' 외 {more}' if more > 0 else ''}) — 코드값이 섹터 이름 자리에 그대로 보인다."
                )
            asof["kr_sector"] = taxonomy.asof
            values = load_value_master_cache(kis_value_master_cache_path(self._state_dir))
            if values is None:
                blank_reasons.append("KR 밸류 마스터 없음(kis_value_master.json) — KR 시총 전부 MISSING.")
            else:
                asof["kr_value"] = values.asof
            for code, row in taxonomy.rows.items():
                sector_code = row.sector_code or _KR_UNCLASSIFIED_SECTOR
                sector_id = f"KR:{sector_code}"
                # 생산자 규약: 업종명을 못 받은 행은 sector=<코드값>(truthy) + blank_reason. truthy 만 보고
                # HEALTHY 로 각인하면 "1010 · 1" 같은 코드값 섹터가 정상으로 뜬다 — 사유가 있으면 미해석.
                if not row.sector:
                    sector_name, sector_quality = "미분류", "MISSING"
                elif row.blank_reason:
                    sector_name, sector_quality = f"{row.sector} (업종명 미해석)", "NAME_UNRESOLVED"
                else:
                    sector_name, sector_quality = row.sector, "HEALTHY"
                mcap: int | None = None
                if values is not None:
                    value_row = values.rows.get(code)
                    if value_row is not None:
                        mcap = value_row.market_cap_100m
                nodes.append({
                    "id": f"KR:{code}",
                    "symbol": code,
                    "name": row.name,
                    "market": row.market,
                    "analysis_market": "KR",
                    "sector_id": sector_id,
                    "sector_quality": sector_quality,
                    "mcap_100m": mcap,
                    "mcap_quality": "HEALTHY" if mcap is not None else "MISSING",
                })
                bucket = sectors.setdefault(sector_id, {
                    "id": sector_id, "market": "KR", "code": sector_code, "name": sector_name,
                    "count": 0, "mcap_100m": 0, "mcap_known": 0,
                })
                bucket["count"] += 1
                if mcap is not None:
                    bucket["mcap_100m"] += mcap
                    bucket["mcap_known"] += 1

        # US 멤버십(섹터·시총 미수집 → MISSING 으로 정직 표기, 거래소 단위 묶음)
        us_path = Path(us_universe_master_cache_path(self._state_dir))
        try:
            doc = json.loads(us_path.read_text(encoding="utf-8"))
        except OSError:
            doc = None
            blank_reasons.append(
                "미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성)."
            )
        except ValueError as exc:
            doc = None
            blank_reasons.append(f"미장 유니버스 마스터 손상: {exc}"[:200])
        us_rows: list[Any] = []
        if doc is not None and not isinstance(doc, dict):
            blank_reasons.append("미장 유니버스 마스터 형식 불일치(문서가 객체가 아님) — US 0건.")
        elif isinstance(doc, dict):
            version = str(doc.get("schema_version") or "")
            if version != _US_UNIVERSE_SCHEMA:
                blank_reasons.append(
                    f"미장 유니버스 마스터 schema_version 불일치({version or '없음'} ≠ {_US_UNIVERSE_SCHEMA}) — US 0건."
                )
            elif not isinstance(doc.get("symbols"), list):
                blank_reasons.append("미장 유니버스 마스터 형식 불일치(symbols 가 배열이 아님) — US 0건.")
            else:
                asof["us_universe"] = str(doc.get("source_date") or "") or None
                us_rows = doc["symbols"]
        for raw in us_rows:
            if not isinstance(raw, dict):
                continue
            symbol = str(raw.get("symbol") or "").strip().upper()
            if not symbol:
                continue
            exchange = str(raw.get("exchange") or "US").strip().upper() or "US"
            sector_id = f"US:{exchange}"
            name_ko = str(raw.get("name_ko") or "").strip()
            name_en = str(raw.get("name_en") or raw.get("name") or symbol).strip()
            nodes.append({
                "id": f"US:{symbol}",
                "symbol": symbol,
                "name": name_ko or name_en,
                "market": exchange,
                "analysis_market": "US",
                "sector_id": sector_id,
                "sector_quality": "MISSING",
                "mcap_100m": None,
                "mcap_quality": "MISSING",
            })
            bucket = sectors.setdefault(sector_id, {
                "id": sector_id, "market": "US", "code": exchange,
                "name": f"{exchange} (섹터 미수집)",
                "count": 0, "mcap_100m": None, "mcap_known": 0,
            })
            bucket["count"] += 1

        for bucket in sectors.values():
            if bucket["mcap_known"] == 0:
                bucket["mcap_100m"] = None
        counts = {
            "nodes": len(nodes),
            "kr": sum(1 for n in nodes if n["analysis_market"] == "KR"),
            "us": sum(1 for n in nodes if n["analysis_market"] == "US"),
            "sectors": len(sectors),
            "mcap_known": sum(1 for n in nodes if n["mcap_100m"] is not None),
        }
        return {
            "schema_version": SCHEMA_VERSION,
            "asof": asof,
            "counts": counts,
            "sectors": sorted(sectors.values(), key=lambda s: (s["market"], -(s["mcap_100m"] or 0), s["name"])),
            "nodes": nodes,
            "blank_reasons": blank_reasons,
        }

    def report(self) -> dict[str, Any]:
        """조립된 페이로드(공유 객체 — 소비자는 변형하지 않는다). 동기 라우트가 스레드풀에서 동시에
        들어와도 스탬프·페이로드가 짝을 잃지 않게 잠근다."""
        with self._lock:
            stamp = tuple(_mtime(p) for p in self._watched)
            if self._payload is None or stamp != self._stamp:
                self._payload = self._build()
                self._stamp = stamp
            return self._payload


__all__ = ["SCHEMA_VERSION", "MarketMapReader"]
