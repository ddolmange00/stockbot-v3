"""KR 종목코드 → 한글 종목명 resolver (대시보드 표시용 · read-only 보조).

스캐너(naver_news.py)가 코드→한글명을 pykrx ``get_market_ticker_name``으로 변환한다 — 대시보드도
**같은 소스**를 써서 일관성을 맞춘다(추정 금지: 별도 매핑 날조 안 함). candidate.v1 파일엔 코드만
있으므로 여기서 이름을 붙인다.

설계 (대시보드 응답을 절대 막지 않음):
  · 메모리 캐시(프로세스 수명) + 디스크 캐시(재시작 내구성, best-effort). 이름은 거의 안 변하므로
    한 번 풀면 끝.
  · 미해결 코드는 **백그라운드 daemon 스레드**에서 pykrx로 풀어 캐시에 채운다. 요청 경로는 캐시만
    읽고 미해결은 코드 그대로 반환(fail-soft) → pykrx가 느리거나 죽어도 대시보드는 안 막힌다.
    다음 갱신(10s)에 이름이 채워져 보인다.
  · pykrx import/조회 전체 try (fail-soft). 인-플라이트 중복 조회 방지(_inflight). 영구 실패 코드는
    cooldown으로 매 갱신 thread churn 방지(Codex 검수 반영). 디스크 write는 락 밖에서(I/O-under-lock 회피).
"""
from __future__ import annotations

import json
import threading
import time
from pathlib import Path

# 코드 형태(6자리 숫자)만 조회 대상 — 그 외(ETF/지수/오타)는 코드 그대로.
_CODE_LEN = 6
# 미해결 코드 재시도 쿨다운(초) — pykrx가 계속 실패해도 매 갱신마다 스레드를 다시 띄우지 않음.
_FAIL_COOLDOWN_S = 300.0


class TickerNameResolver:
    def __init__(self, cache_path: str | Path) -> None:
        self._cache_path = Path(cache_path)
        self._cache: dict[str, str] = {}
        self._inflight: set[str] = set()
        self._failed_at: dict[str, float] = {}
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

    # --- 조회 ---
    def name_map(self, symbols: list[str]) -> dict[str, str]:
        """{코드: 한글명 or 코드}. 미해결은 코드 그대로(fail-soft) + 백그라운드 조회 트리거(논블로킹)."""
        out: dict[str, str] = {}
        to_fetch: list[str] = []
        now = time.monotonic()
        with self._lock:
            for s in symbols:
                code = str(s or "").strip()
                if not code:
                    continue
                if code in self._cache:
                    out[code] = self._cache[code]
                    continue
                out[code] = code  # fallback = 코드 그대로
                # 6자리 숫자 코드만, 인-플라이트 아님, 쿨다운 경과한 것만 조회 대상
                if (len(code) == _CODE_LEN and code.isdigit() and code not in self._inflight
                        and now - self._failed_at.get(code, -1e18) > _FAIL_COOLDOWN_S):
                    self._inflight.add(code)
                    to_fetch.append(code)
        if to_fetch:
            try:
                threading.Thread(target=self._resolve_bg, args=(to_fetch,), daemon=True).start()
            except RuntimeError:
                # 스레드 생성 실패(OS 한도 등) → inflight 해제(해당 코드 영구 stuck 방지)
                with self._lock:
                    self._inflight.difference_update(to_fetch)
        return out

    def _resolve_bg(self, codes: list[str]) -> None:
        """백그라운드에서 pykrx로 이름 해결 → 캐시 갱신·영속. 요청 경로 밖이라 느려도 무방."""
        resolved: dict[str, str] = {}
        try:
            from pykrx import stock  # lazy: pykrx import 자체가 느릴 수 있어 백그라운드에서만
        except Exception:
            with self._lock:
                self._inflight.difference_update(codes)
                t = time.monotonic()
                for c in codes:
                    self._failed_at[c] = t
            return
        for code in codes:
            try:
                nm = stock.get_market_ticker_name(code)
            except Exception:
                nm = None
            if isinstance(nm, str) and nm.strip():
                resolved[code] = nm.strip()
        snapshot: dict[str, str] | None = None
        with self._lock:
            if resolved:
                self._cache.update(resolved)
                snapshot = dict(self._cache)  # 락 안에서 snapshot만, write는 락 밖
            t = time.monotonic()
            for c in codes:
                if c not in resolved:
                    self._failed_at[c] = t  # 미해결 = 쿨다운 기록(churn 방지, 다음 갱신엔 재시도 안 함)
            self._inflight.difference_update(codes)  # 성공/실패 모두 해제
        if snapshot is not None:
            self._persist(snapshot)
