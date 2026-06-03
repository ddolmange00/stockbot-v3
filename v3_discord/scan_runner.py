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
from datetime import time as dtime
from pathlib import Path
from zoneinfo import ZoneInfo

from common.utils.atomic_json import append_jsonl
from common.utils.env_loader import DiscordEnvGuard, Settings, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.provenance import new_run_id
from common.utils.time_utils import (
    is_kr_continuous_session,
    market_trading_date,
    utc_now,
    utc_now_iso,
)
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

_KST = ZoneInfo("Asia/Seoul")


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


def current_scan_mode(now: datetime | None = None) -> str:
    """현재(또는 주어진 tz-aware) 시각 기준 스캔 모드.

    KRX 연속매매(09:00-15:20 KST)=INTRADAY, 개장 전(평일 09:00 이전)=PREMARKET, 그 외
    (장마감 후·주말)=CLOSE. INTRADAY는 분봉 provider(A-2-5) 전까지 일봉 라벨 근사 -
    실제 분봉 차별화는 그 슬라이스에서. naive datetime은 is_kr_continuous_session이 raise.
    """
    if is_kr_continuous_session(now):
        return "INTRADAY"
    base = now if now is not None else utc_now()
    kst = base.astimezone(_KST)
    if kst.weekday() >= 5:  # 주말 = 직전 거래일 마감 조사
        return "CLOSE"
    return "PREMARKET" if kst.time() < dtime(9, 0) else "CLOSE"


def execute_live_scan(
    settings: Settings,
    *,
    market: str = "KR",
    scan_mode: str = "PREMARKET",
    top_n: int = 10,
    capture_rejects: bool = True,
    now_iso: str | None = None,
) -> ScanReport:
    """라이브 KRX provider 조립 + 1회 스캔. launchd main()과 봇 /scan refresh가 공유.

    capture_rejects=True(launchd 스케줄): reject jsonl 영속(Track2 forward verdict 데이터).
    False(on-demand /scan): candidate만 생산, reject_sink 생략 → reject 영속 안 함. 같은 날
    봇이 여러 번 재스캔해도 reject_records cohort(baseline)를 오염시키지 않는다 — Track2는
    launchd 1회 스캔의 reject만 측정 대상으로 본다(원칙: 측정 데이터 무결성).
    """
    trading_date = market_trading_date(market)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()
    output_dir = Path(settings.get("SHARED_CANDIDATES_DIR", "shared/candidates"))
    output_dir.mkdir(parents=True, exist_ok=True)

    provider = build_live_provider(settings, market)
    news_provider = build_news_provider(settings)
    news_now = datetime.fromisoformat(now_iso) if news_provider is not None else None

    if capture_rejects:
        reject_dir = settings.get("SHARED_REJECT_DIR", "shared/reject_records")
        return run_scan_once(
            provider,
            market=market,
            scan_mode=scan_mode,
            trading_date=trading_date,
            now_iso=now_iso,
            output_dir=output_dir,
            reject_dir=reject_dir,
            top_n=top_n,
            run_id=run_id,
            daily_history_provider=provider,
            expected_bar_date=provider.latest_completed_date,
            news_provider=news_provider,
            news_now=news_now,
        )
    # on-demand: reject_sink 생략(영속 안 함). now_iso는 줘도 sink None이면 count만 — jsonl 무기록.
    return run_scan(
        provider,
        market,
        scan_mode,
        trading_date,
        output_dir,
        top_n=top_n,
        run_id=run_id,
        now_iso=now_iso,
        reject_sink=None,
        daily_history_provider=provider,
        expected_bar_date=provider.latest_completed_date,
        news_provider=news_provider,
        news_now=news_now,
    )


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    settings = load_env(args.env_file)

    try:
        DiscordEnvGuard.check(settings)
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        return 1

    configure_logging(level="INFO", json_output=args.log_json)
    log.info(
        "scan_runner booting",
        extra={"market": args.market, "scan_mode": args.scan_mode},
    )
    execute_live_scan(
        settings,
        market=args.market,
        scan_mode=args.scan_mode,
        top_n=args.top_n,
        capture_rejects=True,  # launchd 스케줄 = Track2 reject 데이터 영속
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
