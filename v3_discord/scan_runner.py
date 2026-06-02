"""v3_discord 장전 스캔 진입점 (CLI·launchd가 호출).

Usage:
    python -m v3_discord.scan_runner --env-file env/discord.env

Boot:
    1. load_env(--env-file)
    2. DiscordEnvGuard.check() — KIS 계좌/ENABLE_TRADING 차단(읽기전용 앱키만 허용)
    3. build_live_provider() — 라이브 KIS universe-bar provider
    4. run_scan_once() — 펀넬 1회 + candidate 파일 + reject jsonl 영속

provider(라이브 universe-bar 어댑터)는 월요일 KIS probe + 읽기전용 KIS 스택 common 승격
(KisDataFeed 기반 일봉+지표→BarData) 후 배선된다. 그 전엔 build_live_provider가
NotImplementedError로 fail-loud — 데이터 없는 빈 스캔 자동화는 dangling(원칙 D).
따라서 launchd 스케줄은 provider 배선 후 활성화한다(plist는 비활성으로 동봉).
"""
from __future__ import annotations

import argparse
from datetime import datetime
from pathlib import Path

from common.utils.atomic_json import append_jsonl
from common.utils.env_loader import DiscordEnvGuard, Settings, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.provenance import new_run_id
from common.utils.time_utils import market_trading_date, utc_now_iso
from v3_discord.scanner.krx_bar_provider import KrxBarProvider
from v3_discord.scanner.krx_session import authenticate_krx
from v3_discord.scanner.naver_news import NaverNewsProvider
from v3_discord.scanner.reject_tracker.models import RejectRecord
from v3_discord.scanner.scan_orchestrator import (
    BarProvider,
    DailyHistoryProvider,
    RejectSink,
    ScanReport,
    run_scan,
)
from v3_discord.scanner.signal_enrichment import (
    NewsVelocityProvider,
    ShortInterestProvider,
    SupplyFlowProvider,
)

log = get_logger(__name__)


def build_jsonl_reject_sink(path: str | Path) -> RejectSink:
    """RejectRecord → jsonl append(영속). 복원(from_dict)은 forward verdict 작업서(월요일)."""

    def sink(rec: RejectRecord) -> None:
        append_jsonl(path, rec.to_dict())

    return sink


def build_live_provider(settings: Settings, market: str = "KR") -> KrxBarProvider:
    """라이브 KRX 일봉 universe-bar + 일봉 history provider (A-1, KRX-first).

    KRX authed 세션을 먼저 설치(KRX_ID/KRX_PW, env/discord.env)한 뒤 KrxBarProvider 반환.
    이 provider는 BarProvider(get_universe_bars) + DailyHistoryProvider(get_daily_history)를
    둘 다 구현 → premarket 일봉 스캔 + VCP/oversold/gapdown specialist 일봉 history 공급.

    KIS 키 불요(env/discord.env엔 KRX creds만). intraday VWAP/분봉은 KIS common 승격(A-2-5).
    """
    authenticate_krx(settings)
    return KrxBarProvider(market)


def build_news_provider(settings: Settings) -> NaverNewsProvider | None:
    """NAVER 키가 있으면 라이브 NaverNewsProvider, 없으면 None(뉴스 태그 omit).

    키 부재 = data-honest omit(스캔은 정상, 뉴스 soft 태그만 빠짐). 키 누출 위험 없음
    (분석 키, KIS-scope 아님 — DiscordEnvGuard 허용). 미설정도 정상 운영(원칙 D: dangling
    아님 — provider None이면 enrich_news 자체가 omit).
    """
    cid = settings.get("NAVER_CLIENT_ID", "")
    sec = settings.get("NAVER_CLIENT_SECRET", "")
    if not cid or not sec:
        return None
    return NaverNewsProvider(cid, sec)


def run_scan_once(
    provider: BarProvider,
    *,
    market: str,
    scan_mode: str,
    trading_date: str,
    now_iso: str,
    output_dir: str | Path,
    reject_dir: str | Path,
    top_n: int = 10,
    run_id: str | None = None,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    expected_bar_date: str | None = None,
    news_provider: NewsVelocityProvider | None = None,
    news_now: datetime | None = None,
) -> ScanReport:
    """provider 주입형 1회 스캔(네트워크 격리 테스트 가능).

    candidate 파일은 output_dir(writer가 명명), reject jsonl은 reject_dir/<market>_<date>.jsonl.
    reject 0건이면 jsonl 미생성(빈 파일 안 만듦 — sink 미호출).

    supply/short provider 주입 시 scout 통과분에 수급/공매도 soft 태그 부착(랭킹 무영향).
    daily_history_provider 주입 시 scout 통과분에 완료 일봉 history 부착(VCP/oversold/gapdown
    specialist 평가). expected_bar_date(최신 완료 세션) 주입 시 그보다 오래된 봉만 STALE
    (premarket 주말 갭 안전). 라이브 KRX authed provider/날짜는 build_live_provider 계열서 조립.
    """
    output_dir = Path(output_dir)
    reject_dir = Path(reject_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    reject_dir.mkdir(parents=True, exist_ok=True)
    reject_path = reject_dir / f"{market}_{trading_date}.jsonl"

    report = run_scan(
        provider,
        market,
        scan_mode,
        trading_date,
        output_dir,
        top_n=top_n,
        run_id=run_id,
        now_iso=now_iso,
        reject_sink=build_jsonl_reject_sink(reject_path),
        supply_provider=supply_provider,
        short_provider=short_provider,
        daily_history_provider=daily_history_provider,
        expected_bar_date=expected_bar_date,
        news_provider=news_provider,
        news_now=news_now,
    )
    log.info(
        "scan_runner_done",
        extra={
            "run_id": report.run_id,
            "market": market,
            "trading_date": trading_date,
            "candidates": report.candidate_count,
            "rejects": report.reject_count,
            "data_quality": report.data_quality,
        },
    )
    return report


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_discord 장전 스캔 1회 실행")
    parser.add_argument("--env-file", required=True, help="Path to discord.env")
    parser.add_argument("--market", default="KR")
    parser.add_argument("--scan-mode", default="PREMARKET")
    parser.add_argument("--top-n", type=int, default=10)
    parser.add_argument("--log-json", action="store_true")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    settings = load_env(args.env_file)

    try:
        DiscordEnvGuard.check(settings)
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        return 1

    configure_logging(level="INFO", json_output=args.log_json)

    market = args.market
    trading_date = market_trading_date(market)
    now_iso = utc_now_iso()
    run_id = new_run_id()
    output_dir = settings.get("SHARED_CANDIDATES_DIR", "shared/candidates")
    reject_dir = settings.get("SHARED_REJECT_DIR", "shared/reject_records")

    log.info(
        "scan_runner booting",
        extra={"run_id": run_id, "market": market, "trading_date": trading_date},
    )

    # 라이브 KRX provider(BarProvider + DailyHistoryProvider). authed 세션 설치 포함.
    provider = build_live_provider(settings, market)
    # NAVER 키 있으면 뉴스 velocity soft 태그(없으면 None=omit). news_now=스캔 시각
    # (now_iso는 tz-aware ISO → fromisoformat로 tz-aware datetime, velocity 윈도우 기준점).
    news_provider = build_news_provider(settings)
    news_now = datetime.fromisoformat(now_iso) if news_provider is not None else None
    run_scan_once(
        provider,
        market=market,
        scan_mode=args.scan_mode,
        trading_date=trading_date,
        now_iso=now_iso,
        output_dir=output_dir,
        reject_dir=reject_dir,
        top_n=args.top_n,
        run_id=run_id,
        daily_history_provider=provider,           # 동일 provider가 일봉 history도 공급
        expected_bar_date=provider.latest_completed_date,  # 최신 완료 세션(주말 STALE 방지)
        news_provider=news_provider,
        news_now=news_now,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
