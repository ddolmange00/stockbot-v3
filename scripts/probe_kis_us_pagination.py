"""KIS 해외(US) read-only probe — P-U2-1 KEYB 커서 semantics + P-U2-2 rate-limit 합산 여부.

US 일봉 pagination 의 두 미확인 항목(페이지 경계·정렬)을 실측으로 닫는다(원칙 A — 사실로 박기 전 실측).
주문은 전혀 내지 않는다(read-only 시세 TR 3종만). KIS 키는 미출력. 가격은 공개정보.

  P-U2-1 (KEYB): 일봉 HHDFS76240000·분봉 HHDFS76950200 의 KEYB 연속조회 커서가
    ①어느 시각 축인지(현지 ET=xymd/xhms vs KST=kymd/khms) ②경계 포함/제외(off-by-one·중복행)
    ③백필 도달 범위(몇 페이지나 소급되는지)를 관측한다.
  P-U2-2 (rate): 해외 시세 콜이 국내 시세 콜과 같은 rate-limit 버킷(계좌/앱키 단위 합산)으로
    카운트되는지 — US-only 버스트 vs KR+US 교차 버스트의 거절(EGW00201류) 발생 양상을 비교.

⚠️ 휴장/주말에도 유효(이력 데이터·gateway rate 는 세션 무관). 단 rate 버스트는 짧게(각 ≤3초).

실행: .venv/bin/python -m scripts.probe_kis_us_pagination [--skip-rate] [--env-file PATH] [SYMBOL]
기본 종목: AAPL(NAS — 유동성 최상, 이력 결측 없음). env 기본 = env/trade.env(부재 시 --env-file 지정).
"""
from __future__ import annotations

import os
import sys
import time

import httpx

from stockbot.markets.us.sources.kis_us_quote_feed import (
    US_DAILY_PATH,
    US_DAILY_TR_ID,
    US_MINUTE_PATH,
    US_MINUTE_TR_ID,
    build_us_quote_client,
    fetch_us_daily_bars,
    fetch_us_minute_bars,
)
from stockbot.shared.kis.auth import KisTokenManager, token_cache_path
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import from_quote_settings, from_trader_quote_settings
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.paths import DATA_STATE_DIR
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_KR_PRICE_TR = "FHKST01010100"  # 국내 현재가 (stockbot/shared/kis/config.py tr_ids 와 동일 계열)
_KR_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_KR_BURST_SYMBOL = "005930"  # 삼성전자 — KR 버스트용 유동 대형주


def _probe_daily_keyb(client, symbol: str) -> None:
    """일봉 KEYB: 1페이지 조회 → 최고(最古) 행 이전으로 이어붙는 커서 후보를 순차 시도."""
    print(f"\n── P-U2-1a 일봉 KEYB ({symbol}) " + "─" * 40)
    page1 = fetch_us_daily_bars(client, symbol, end_yyyymmdd="")
    if not page1:
        print("  page1 빈 응답 — probe 불가")
        return
    print(f"  page1(BYMD=공백): {len(page1)}행 {page1[0].date}..{page1[-1].date}")

    # 후보 A: BYMD = 최고행 일자 (V2 관행 — BYMD 자체가 기준일 커서)
    oldest = page1[0].date
    page2 = fetch_us_daily_bars(client, symbol, end_yyyymmdd=oldest)
    if page2:
        overlap = {b.date for b in page1} & {b.date for b in page2}
        print(
            f"  page2(BYMD={oldest}): {len(page2)}행 {page2[0].date}..{page2[-1].date} "
            f"중복 {len(overlap)}행({sorted(overlap)[:3]}{'…' if len(overlap) > 3 else ''})"
        )
    else:
        print(f"  page2(BYMD={oldest}): 빈 응답")

    # 후보 B: 원시 KEYB 파라미터 (envelope output1 next/keyb 류 관측)
    envelope = client.query(
        tr_id=US_DAILY_TR_ID,
        path=US_DAILY_PATH,
        params={
            "AUTH": "", "EXCD": "NAS", "SYMB": symbol, "GUBN": "0",
            "BYMD": "", "MODP": "1", "KEYB": "",
        },
    )
    o1 = envelope.get("output1")
    print(f"  envelope output1 keys = {sorted(o1.keys()) if isinstance(o1, dict) else type(o1).__name__}")
    if isinstance(o1, dict):
        # 연속조회 힌트 필드가 있으면 값(비밀 아님 — 시세 메타)을 그대로 관측
        for k in sorted(o1.keys()):
            print(f"    output1.{k} = {o1[k]!r}")


def _probe_minute_keyb(client, symbol: str) -> None:
    """분봉 KEYB: 페이지1(무커서) → 최고행 시각을 KEYB 로 → 축(ET/KST)·경계·중복 관측."""
    print(f"\n── P-U2-1b 분봉 KEYB ({symbol}) " + "─" * 40)
    page1 = fetch_us_minute_bars(client, symbol, nmin=1, include_prev_day=True)
    if not page1:
        print("  page1 빈 응답 — probe 불가")
        return
    p1_keys = [(b.date, b.time) for b in page1]
    print(f"  page1: {len(page1)}행 {p1_keys[0]}..{p1_keys[-1]} (ET축 xymd/xhms)")

    oldest = page1[0]
    # 후보 A: KEYB = 최고행의 ET 시각 (YYYYMMDDHHMMSS)
    for label, cursor in (
        ("ET(xymd+xhms)", oldest.date + oldest.time),
    ):
        page2 = fetch_us_minute_bars(client, symbol, nmin=1, include_prev_day=True, keyb=cursor)
        if not page2:
            print(f"  page2(KEYB={cursor} {label}): 빈 응답")
            continue
        p2_keys = {(b.date, b.time) for b in page2}
        overlap = set(p1_keys) & p2_keys
        newer_than_cursor = [k for k in sorted(p2_keys) if k > (oldest.date, oldest.time)]
        print(
            f"  page2(KEYB={cursor} {label}): {len(page2)}행 "
            f"{min(p2_keys)}..{max(p2_keys)} 중복 {len(overlap)}행 "
            f"커서이후행 {len(newer_than_cursor)}개"
        )
    # 원시 envelope 의 output1 (next/more/nrec — 연속조회 메타)
    envelope = client.query(
        tr_id=US_MINUTE_TR_ID,
        path=US_MINUTE_PATH,
        params={
            "AUTH": "", "EXCD": "NAS", "SYMB": symbol, "NMIN": "1",
            "PINC": "1", "NEXT": "", "NREC": "120", "FILL": "", "KEYB": "",
        },
    )
    o1 = envelope.get("output1")
    if isinstance(o1, dict):
        for k in ("stim", "etim", "next", "more", "nrec"):
            if k in o1:
                print(f"    output1.{k} = {o1[k]!r}")


def _burst(client, calls: list[tuple[str, str, dict]], label: str) -> None:
    """버스트 실행 — per-call 소요/거절 관측. 로컬 limiter 는 호출측에서 이미 무력화."""
    ok = 0
    rejected: list[str] = []
    t0 = time.monotonic()
    for i, (tr_id, path, params) in enumerate(calls):
        try:
            client.query(tr_id=tr_id, path=path, params=params)
            ok += 1
        except KisApiError as exc:
            rejected.append(f"call#{i}: {exc}")
    dt = time.monotonic() - t0
    print(f"  [{label}] {ok}/{len(calls)} OK in {dt:.2f}s ({len(calls) / dt:.1f} calls/s)")
    for r in rejected[:5]:
        print(f"    ⚠️ {r}")
    if len(rejected) > 5:
        print(f"    … 외 {len(rejected) - 5}건")


def _build_burst_client(settings) -> KisReadOnlyClient:
    """rate 관측 전용 클라이언트 — 로컬 proactive cap 없음·재시도 0(거절을 가리지 않게).

    ``build_us_quote_client`` 와 동일 자격증명 해석(KIS_QUOTE_* split 우선)·동일 토큰 캐시 —
    단 rate_limiter=None + max_retries=0 으로 서버 거동만 그대로 드러낸다.
    """
    config = from_trader_quote_settings(settings) or from_quote_settings(settings)
    http = httpx.Client(timeout=15.0)
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, http, cache_path=token_cache)
    return KisReadOnlyClient(config, token_manager, http, max_retries=0, rate_limiter=None)


def _probe_rate_shared(client: KisReadOnlyClient, symbol: str) -> None:
    """P-U2-2: US-only vs KR+US 교차 버스트 — 같은 버킷이면 교차도 동일하게 조여진다."""
    print("\n── P-U2-2 rate-limit 합산 여부 " + "─" * 40)
    us_call = (
        "HHDFS00000300",
        "/uapi/overseas-price/v1/quotations/price",
        {"AUTH": "", "EXCD": "NAS", "SYMB": symbol},
    )
    kr_call = (
        _KR_PRICE_TR,
        _KR_PRICE_PATH,
        {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": _KR_BURST_SYMBOL},
    )
    n = 30
    _burst(client, [us_call] * n, f"US-only x{n}")
    time.sleep(2.0)  # 버킷 리셋 여유
    mixed = [us_call if i % 2 == 0 else kr_call for i in range(n)]
    _burst(client, mixed, f"KR/US 교차 x{n}")


def _resolve_env_file(argv: list[str]) -> tuple[str, list[str]]:
    """--env-file 인자 우선, 없으면 env/trade.env → env/trader.paper.env 순 실존 폴백."""
    if "--env-file" in argv:
        i = argv.index("--env-file")
        return argv[i + 1], argv[:i] + argv[i + 2:]
    for candidate in ("env/trade.env", "env/trader.paper.env"):
        if os.path.exists(candidate):
            return candidate, argv
    return "env/trade.env", argv  # 부재 — load_env 가 fail-loud


def main() -> int:
    env_file, argv = _resolve_env_file(sys.argv[1:])
    args = [a for a in argv if not a.startswith("--")]
    skip_rate = "--skip-rate" in argv
    symbol = (args[0] if args else "AAPL").upper()

    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_us_quote_client(settings)

    print(f"[us-pagination-probe] symbol={symbol} read-only·주문 없음·키 미출력")
    _probe_daily_keyb(client, symbol)
    _probe_minute_keyb(client, symbol)
    if not skip_rate:
        _probe_rate_shared(_build_burst_client(settings), symbol)
    print("\n[done] 관측치를 stockbot/shared/README.md 에 기록할 것 (probe 는 기록 안 하면 안 한 것)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
