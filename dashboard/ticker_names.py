"""KR 종목코드 → 한글 종목명 resolver (대시보드 표시용 · read-only 보조).

소스 = **KIS 종목 마스터 캐시**(`data/state/kis_sector_master.json`) 하나다(RD-8.9). 전에는
pykrx ``get_market_ticker_name`` 을 백그라운드 스레드로 호출했는데, KRX 공지(2026-06-01)가 비공식
사설 라이브러리 이용을 금지했고 그 경로는 네트워크·MDC 로그인에도 의존했다. 같은 프로세스의
``UniverseReader`` 가 이미 같은 마스터 파일로 전 종목 이름을 서빙하므로 소스를 그쪽으로 통일한다
(이원화 0 · 네트워크 0 · 스레드 0).

계약(변경 없음):
  · ``name_map(symbols)`` → ``{코드: 한글명 or 코드}``. 미해결은 코드 그대로(fail-soft).
  · 디스크 캐시 파일(``dashboard_cache/ticker_names.json``)은 그대로 유지한다 — 마스터에 없는
    코드(상장폐지·과거 체결 원장에만 남은 종목)의 이름을 계속 보여주기 위한 영속층이다.
    마스터에서 새로 해소한 이름은 이 캐시에 병합·영속한다.
  · 마스터 부재/손상이면 캐시만으로 응답하고 미해결은 코드 그대로 반환한다(값 날조 없음).
"""
from __future__ import annotations

import json
import threading
from pathlib import Path
from typing import Any


class TickerNameResolver:
    def __init__(self, cache_path: str | Path, master: Any = None) -> None:
        # master: ``names() -> {코드: 종목명}`` 을 제공하는 마스터 판독기(UniverseReader).
        # None 이면 디스크 캐시만으로 동작한다(테스트·마스터 미구성 환경).
        self._cache_path = Path(cache_path)
        self._master = master
        self._cache: dict[str, str] = {}
        self._lock = threading.Lock()
        self._load_disk()

    # --- 디스크 캐시 (best-effort, 절대 raise 안 함 — boot 경로라 broad fail-soft) ---
    def _load_disk(self) -> None:
        try:
            raw = json.loads(self._cache_path.read_text(encoding="utf-8"))
            if isinstance(raw, dict):
                self._cache = {str(k): str(v) for k, v in raw.items() if isinstance(v, str) and v.strip()}
        except Exception:
            self._cache = {}

    def _persist(self, snapshot: dict[str, str]) -> None:
        """주어진 snapshot을 디스크에 기록 — 락 밖에서 호출(I/O 동안 name_map 블로킹 방지)."""
        try:
            self._cache_path.parent.mkdir(parents=True, exist_ok=True)
            tmp = self._cache_path.with_suffix(".tmp")
            tmp.write_text(json.dumps(snapshot, ensure_ascii=False), encoding="utf-8")
            tmp.replace(self._cache_path)
        except OSError:
            pass  # 캐시 쓰기 실패는 무시 — 메모리 캐시로 계속 동작

    def _master_names(self) -> dict[str, str]:
        """마스터 전체 code→종목명(mtime 기반 재적재는 판독기 소관). 실패 = 빈 맵(fail-soft)."""
        if self._master is None:
            return {}
        try:
            names = self._master.names()
        except Exception:
            return {}
        return names if isinstance(names, dict) else {}

    # --- 조회 ---
    def name_map(self, symbols: list[str]) -> dict[str, str]:
        """{코드: 한글명 or 코드}. 마스터 우선, 없으면 캐시, 그래도 없으면 코드 그대로(fail-soft)."""
        master = self._master_names()
        out: dict[str, str] = {}
        learned: dict[str, str] = {}
        for s in symbols:
            code = str(s or "").strip()
            if not code:
                continue
            name = master.get(code)
            if isinstance(name, str) and name.strip():
                name = name.strip()
                if self._cache.get(code) != name:
                    learned[code] = name
            else:
                name = self._cache.get(code)
            out[code] = name if name else code
        if not learned:
            return out
        with self._lock:
            self._cache.update(learned)
            snapshot = dict(self._cache)  # 락 안에서 snapshot만, write는 락 밖
        self._persist(snapshot)
        return out
