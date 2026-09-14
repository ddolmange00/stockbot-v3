"""전 상장 유니버스 검색(read-only) — 스캔 후보가 아니라 전 종목을 검색·분석 대상으로.

소스 2개, 둘 다 **디스크 캐시 직독**이다(대시보드는 keyless·네트워크 0 프로세스라 어떤 소스도
직접 부르지 않는다 — 경계 유지):

  · KR = ``data/state/kis_sector_master.json``(KIS 종목 마스터 일 캐시, 무인증 다운로드분)
  · US = ``data/state/us_universe_master.json``(NASDAQ 심볼 디렉터리 파생 · SU-1)
    producer = 분석 워커(``scripts/ops/stock_analysis_worker.py`` → ``refresh_us_universe_master``).
    ``us_trade`` 를 import 하지 않는 이유는 KR 과 같다 — 표면 소비 허용 범위는 ``trade.shared`` 뿐.

파일이 갱신되면 mtime 으로 자동 재적재한다. 값을 지어내지 않는다 — 파일 부재/손상이면 그 축은
빈 결과 + 사유(다른 축은 그대로 살아 있다).
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from stockbot.shared.paths import (
    kis_sector_master_cache_path,
    us_universe_master_cache_path,
)

_MAX_LIMIT = 50


class UniverseReader:
    def __init__(self, state_dir: str | Path) -> None:
        self._path = Path(kis_sector_master_cache_path(state_dir))
        self._us_path = Path(us_universe_master_cache_path(state_dir))
        self._index: list[dict[str, str]] = []
        self._mtime: float | None = None
        self._blank_reason: str | None = None
        self._us_index: list[dict[str, str]] = []
        self._us_mtime: float | None = None
        self._us_blank_reason: str | None = None

    def _load(self) -> None:
        try:
            mtime = self._path.stat().st_mtime
        except OSError:
            self._index, self._mtime = [], None
            self._blank_reason = "종목 마스터 캐시 없음(kis_sector_master.json — 스캔/앱 최초 기동 후 생성)."
            return
        if self._mtime == mtime and self._index:
            return
        try:
            doc = json.loads(self._path.read_text(encoding="utf-8"))
            markets = doc.get("markets", {}) if isinstance(doc, dict) else {}
        except (OSError, ValueError) as exc:
            self._index, self._mtime = [], None
            self._blank_reason = f"종목 마스터 손상: {exc}"[:200]
            return
        index: list[dict[str, str]] = []
        for market, rows in markets.items() if isinstance(markets, dict) else []:
            if not isinstance(rows, dict):
                continue
            for code, row in rows.items():
                name = row[0] if isinstance(row, list) and row else ""
                if not isinstance(code, str) or not name:
                    continue
                index.append({
                    "code": code, "name": str(name), "market": str(market),
                    "analysis_market": "KR",
                })
        self._index = index
        self._mtime = mtime
        self._blank_reason = None if index else "종목 마스터가 비어 있음."

    def _load_us(self) -> None:
        """미장 마스터 적재(KR 과 같은 규약). 부재는 오류가 아니라 '아직 준비 안 됨' 사실이다."""
        try:
            mtime = self._us_path.stat().st_mtime
        except OSError:
            self._us_index, self._us_mtime = [], None
            self._us_blank_reason = (
                "미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성)."
            )
            return
        if self._us_mtime == mtime and self._us_index:
            return
        try:
            doc = json.loads(self._us_path.read_text(encoding="utf-8"))
            rows = doc.get("symbols") if isinstance(doc, dict) else None
        except (OSError, ValueError) as exc:
            self._us_index, self._us_mtime = [], None
            self._us_blank_reason = f"미장 유니버스 마스터 손상: {exc}"[:200]
            return
        index: list[dict[str, str]] = []
        for row in rows if isinstance(rows, list) else []:
            if not isinstance(row, dict):
                continue
            symbol = str(row.get("symbol") or "").strip().upper()
            source_name = str(row.get("name") or "").strip()
            name_ko = str(row.get("name_ko") or "").strip()
            name_en = str(row.get("name_en") or source_name).strip()
            if not symbol:
                continue
            index.append({
                "code": symbol,
                "name": name_ko or source_name or symbol,
                "name_ko": name_ko,
                "name_en": name_en,
                "market": str(row.get("exchange") or "US"),
                "analysis_market": "US",
            })
        self._us_index = index
        self._us_mtime = mtime
        self._us_blank_reason = None if index else "미장 유니버스 마스터가 비어 있음."

    def count(self) -> int:
        self._load()
        self._load_us()
        return len(self._index) + len(self._us_index)

    def names(self) -> dict[str, str]:
        """KR 전 종목 code→종목명 맵(브리핑·워치 등 코드→이름 해소). keyless 마스터 직독.

        미장은 넣지 않는다 — 이 맵의 소비자(``TickerNameResolver``)는 KR 6자리 코드 원장을
        읽는 표면이고, 티커 문자열을 섞으면 그 캐시 파일의 의미가 흐려진다.
        """
        self._load()
        return {item["code"]: item["name"] for item in self._index}

    def search(self, query: str, limit: int = 30) -> dict[str, Any]:
        """코드/종목명으로 KR+US 유니버스 검색. 랭킹: 정확코드 > 코드접두 > 이름시작 > 이름포함.

        같은 순위 안에서는 KR 을 먼저 둔다(현 운용의 주 시장). 각 행의 ``analysis_market`` 이
        분석 요청 시 시장 축이 되므로 표면은 그것을 그대로 실어 보낸다(추측 금지).
        """
        self._load()
        self._load_us()
        q = (query or "").strip()
        limit = max(1, min(limit, _MAX_LIMIT))
        universe_count = len(self._index) + len(self._us_index)
        blank_reasons = [
            reason for reason in (self._blank_reason, self._us_blank_reason) if reason
        ]
        if not q:
            return {"query": q, "results": [], "universe_count": universe_count,
                    "blank_reason": "; ".join(blank_reasons) or None}
        ql = q.lower()
        qu = q.upper()
        exact_code, code_pfx, name_start, name_has = [], [], [], []
        for item in (*self._index, *self._us_index):
            code = item["code"]
            search_names = tuple(
                value.lower()
                for value in (item.get("name"), item.get("name_ko"), item.get("name_en"))
                if isinstance(value, str) and value
            )
            cu = code.upper()
            if cu == qu:
                exact_code.append(item)
            elif cu.startswith(qu):
                code_pfx.append(item)
            elif any(name.startswith(ql) for name in search_names):
                name_start.append(item)
            elif any(ql in name for name in search_names):
                name_has.append(item)
        ranked = (exact_code + code_pfx + name_start + name_has)[:limit]
        return {"query": q, "results": ranked, "universe_count": universe_count,
                "blank_reason": None if ranked else "; ".join(
                    [*blank_reasons, f"'{q}' 일치 종목 없음"]
                )}


__all__ = ["UniverseReader"]
