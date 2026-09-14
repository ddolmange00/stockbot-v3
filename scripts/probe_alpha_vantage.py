"""Alpha Vantage 라이브 probe — 무료 키 유효성 + 2축 응답 형상 실측(원칙 A).

read-only(공개 GET · 주문 0).  목적 = ``us_trade/observe/providers/alpha_vantage.py`` 파서가 가정한
형상이 실제 응답과 일치하는지, 그리고 owner 키가 실제로 유효한지 확인.

⚠️ **키는 절대 출력하지 않는다**(``_mask`` 는 present/MISSING 만 찍는다 — ``scripts/probe_dart.py``
동형).  발행처는 키를 쿼리 파라미터로 받으므로 요청 URL 도 찍지 않는다.

⚠️ **콜 예산**: 무료 티어는 하루 25콜이다(발행처 support 페이지 원문 = provider 모듈 docstring).
이 스크립트는 기본 2콜(NEWS_SENTIMENT 1 + HISTORICAL_PUT_CALL_RATIO 1)만 쓰고, provider 의 예산
원장을 그대로 통과하므로 상한을 넘기면 콜 없이 ``BUDGET_EXHAUSTED`` 를 낸다.

⚠️ 문서 예제 질의(``NEWS_SENTIMENT&tickers=AAPL``)는 **키 유효성의 증거가 되지 않는다** — 2026-09-06
실측에서 엉터리 키로도 정상 피드가 왔다(발행처가 예제 질의를 키와 무관하게 서빙).  그래서 이
probe 는 예제 밖 질의(시장 전체 피드·SPY put/call)만 쓴다.

실행(예산 원장·관측 파일이 쓰일 디렉터리를 반드시 명시한다 — 실 ``data/`` 를 기본값으로 두지 않는다)::

    .venv/Scripts/python.exe scripts/probe_alpha_vantage.py --state-dir /c/tmp/av_probe
"""
from __future__ import annotations

import argparse
import json
import logging
import sys
from datetime import UTC, datetime
from pathlib import Path

from stockbot.markets.us.sources.alpha_vantage import (
    ALPHA_VANTAGE_KEY_ENV,
    AlphaVantageConfig,
    read_budget,
    refresh_news_sentiment,
    refresh_put_call_ratio,
)
from stockbot.shared.utils.env_loader import load_env


def _mask(present: bool) -> str:
    return "present" if present else "MISSING"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--state-dir", required=True,
        help="예산 원장·관측 파일을 쓸 디렉터리(실 data/us/state 를 쓰려면 명시적으로 넘긴다)",
    )
    parser.add_argument("--env-file", default="env/trade.env")
    parser.add_argument("--put-call-symbol", default="SPY")
    parser.add_argument("--news-limit", type=int, default=50)
    parser.add_argument(
        "--daily-cap", type=int, default=3,
        help="이 probe 가 쓸 자체 상한(무료 25/일 아래 — 기본 3)",
    )
    parser.add_argument("--force", action="store_true", help="같은 날 캐시를 무시하고 재수집")
    args = parser.parse_args(argv)

    # httpx INFO 싱크는 요청 URL(=키 포함)을 찍는다 — provider docstring 의 제약을 여기서 강제한다.
    logging.getLogger("httpx").setLevel(logging.WARNING)
    logging.basicConfig(level=logging.WARNING)

    settings = load_env(args.env_file)
    key = (settings.get(ALPHA_VANTAGE_KEY_ENV, "") or "").strip()
    print(f"[env] {ALPHA_VANTAGE_KEY_ENV}: {_mask(bool(key))} (len={len(key)})")
    if not key:
        print(f"{ALPHA_VANTAGE_KEY_ENV} 미설정 — probe 불가")
        return 1

    state_dir = Path(args.state_dir)
    state_dir.mkdir(parents=True, exist_ok=True)
    now = datetime.now(UTC)
    config = AlphaVantageConfig(
        api_key=key,
        news_limit=args.news_limit,
        put_call_symbols=(args.put_call_symbol,),
        daily_cap=args.daily_cap,
    )

    print(f"[budget] before = {json.dumps(_budget_view(state_dir, now), ensure_ascii=False)}")

    news = refresh_news_sentiment(state_dir, config=config, now=now, force=args.force)
    print(f"[NEWS_SENTIMENT] {json.dumps(news, ensure_ascii=False)}")

    put_call = refresh_put_call_ratio(state_dir, config=config, now=now, force=args.force)
    print(f"[HISTORICAL_PUT_CALL_RATIO] {json.dumps(put_call, ensure_ascii=False)}")

    print(f"[budget] after = {json.dumps(_budget_view(state_dir, now), ensure_ascii=False)}")

    ok = news.get("status") == "OK" and put_call.get("status") in ("OK", "PARTIAL")
    print(f"[verdict] {'OK' if ok else 'CHECK ABOVE REASONS'}")
    return 0 if ok else 2


def _budget_view(state_dir: Path, now: datetime) -> dict[str, object]:
    budget = read_budget(state_dir, now=now)
    return {k: budget[k] for k in ("utc_date", "used", "cap", "remaining", "free_daily_limit")}


if __name__ == "__main__":
    sys.exit(main())
