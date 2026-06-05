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

from common.market_data.market_session import ScanProfile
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
from v3_discord.scanner.kis_intraday_provider import KisIntradayBarsProvider
from v3_discord.scanner.kis_quote_feed import build_quote_client
from v3_discord.scanner.krx_bar_provider import KrxBarProvider
from v3_discord.scanner.krx_sector import (
    build_sector_members,
    fetch_sector_classifications,
)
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
from v3_discord.scanner.scan_profile import (
    CAP_MINUTE_BARS,
    ScanProfilePolicy,
    ensure_runnable,
    policy_for,
)
from v3_discord.scanner.sector_rs import SectorRsLookup
from v3_discord.scanner.signal_enrichment import (
    IntradayBarsProvider,
    NewsVelocityProvider,
    SectorRsProvider,
    ShortInterestProvider,
    SupplyFlowProvider,
)

log = get_logger(__name__)

_KST = ZoneInfo("Asia/Seoul")

# Intraday fetch headroom above the writer's top_n. candidate_writer takes the first top_n
# VALID ranked candidates, skipping (quarantining) any schema-invalid one and backfilling from
# lower ranks (candidate_writer.py per-candidate quarantine). So a written candidate can sit at
# rank > top_n. Intraday tags don't affect a candidate's validity (free engine_votes strings),
# so the written set is independent of intraday enrichment — we just need to fetch a few ranks
# deeper than top_n to cover realistic quarantine backfill. 5 covers up to 5 quarantined
# candidates among the top (top_n+5); deeper quarantine is itself a surfaced producer bug
# (log.error) and would only cost that one candidate its soft intraday tag.
_INTRADAY_FETCH_MARGIN = 5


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


def build_live_intraday_provider(
    settings: Settings, market: str = "KR"
) -> KisIntradayBarsProvider:
    """라이브 KIS 분봉(UN 통합) provider (SCAN-6 슬라이스4, INTRADAY_HOT 전용).

    discord.env의 읽기전용 KIS 앱키로 quote 클라이언트를 빌드(계좌 없음 — DiscordEnvGuard가
    KIS_ACCOUNT_NO 차단 → 주문/잔고 구조적 불가). 자격증명 부재 시 build_quote_client가
    KisConfigError로 fail-loud(원칙 D: half-built 금지 — INTRADAY_HOT은 KIS 분봉이 필수이므로
    키 없으면 빈 스캔 대신 실패). scout 통과분에만 분봉 fetch(rate-limit).
    """
    client = build_quote_client(settings)
    return KisIntradayBarsProvider(client, market=market)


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


def build_sector_rs_provider(
    ref_date_yyyymmdd: str, market: str = "KR"
) -> SectorRsLookup | None:
    """라이브 KRX 섹터 RS provider(1일 sector RS, SCAN-9). ref_date 세션의 업종 분류(등락률)로
    cross-section RS 맵을 1회 구성 → 종목→자기섹터 RS 룩업. authed KRX 선행(build_live_provider).

    KR=KOSPI+KOSDAQ 분류 머지. **전 market 성공 필수**(Codex MAJOR): 한쪽 fetch 실패 시 RS의
    benchmark universe가 KR전체→KOSPI-only로 바뀌는데 SECTOR_LEADING/LAGGING 태그·Track2 cohort엔
    그 차이가 안 남아 측정 데이터가 오염된다. partial 시 None→sector 태그 전체 omit(data-honest).
    멤버 0(데이터 없음)도 None.
    """
    pykrx_markets = ["KOSPI", "KOSDAQ"] if market == "KR" else [market]
    rows = {}
    for mkt in pykrx_markets:
        try:
            rows.update(fetch_sector_classifications(ref_date_yyyymmdd, mkt))
        except Exception as exc:
            log.warning(
                "sector_rs: classification fetch failed for %s@%s: %s — omitting all sector "
                "tags (partial universe would contaminate the RS benchmark)",
                mkt, ref_date_yyyymmdd, exc,
            )
            return None
    members = build_sector_members(rows)
    if not members:
        log.warning("sector_rs: no members for %s — sector tags omitted", ref_date_yyyymmdd)
        return None
    return SectorRsLookup(members)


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
    expires_hours_from_open: float = 7.0,
    scan_profile: str | None = None,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    daily_history_provider: DailyHistoryProvider | None = None,
    expected_bar_date: str | None = None,
    news_provider: NewsVelocityProvider | None = None,
    news_now: datetime | None = None,
    intraday_provider: IntradayBarsProvider | None = None,
    intraday_top_n: int | None = None,
    sector_rs_provider: SectorRsProvider | None = None,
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
        expires_hours_from_open=expires_hours_from_open,
        scan_profile=scan_profile,
        now_iso=now_iso,
        reject_sink=build_jsonl_reject_sink(reject_path),
        supply_provider=supply_provider,
        short_provider=short_provider,
        daily_history_provider=daily_history_provider,
        expected_bar_date=expected_bar_date,
        news_provider=news_provider,
        news_now=news_now,
        intraday_provider=intraday_provider,
        intraday_top_n=intraday_top_n,
        sector_rs_provider=sector_rs_provider,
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
    parser.add_argument("--scan-mode", default="PREMARKET", help="(legacy) candidate.v1 scan_mode")
    parser.add_argument(
        "--profile",
        default="premarket_daily",
        choices=[str(p) for p in ScanProfile],
        help="ScanProfile (SCAN-2). 스케줄은 명시 profile 사용(시각 auto-resolve 금지). "
        "premarket_daily/close_review/intraday_hot 실행 가능; nxt_pre/nxt_after는 "
        "signal funnel 미배선(slice B) fail-loud, off는 비실행.",
    )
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


# legacy /scan mode(또는 시각) → 현재 실행 가능한 daily ScanProfile. 분봉 부재로 INTRADAY_HOT은
# 못 돌리므로 CLOSE_REVIEW(최신 완료 일봉="현재까지의 강세"의 honest best-effort)로 degrade한다
# — 더 이상 일봉 펀넬을 "INTRADAY"로 mislabel하지 않는다(SCAN-2b, Codex MEDIUM 해소). 진짜
# 장중 hot 스캔은 SCAN-6(분봉)에서 INTRADAY_HOT을 runnable로 만든 뒤 이 매핑을 갱신한다.
_LEGACY_MODE_TO_RUNNABLE_PROFILE: dict[str, ScanProfile] = {
    "PREMARKET": ScanProfile.PREMARKET_DAILY,
    "CLOSE": ScanProfile.CLOSE_REVIEW,
    "INTRADAY": ScanProfile.CLOSE_REVIEW,  # 분봉 미배선 → daily로 degrade(honest)
}


def resolve_runnable_daily_profile(
    mode: str | None = None, now: datetime | None = None
) -> ScanProfile:
    """/scan 라이브 refresh가 쓸 실행 가능한 daily ScanProfile.

    explicit mode(legacy 라벨) 우선, 없으면 시각 기준(current_scan_mode). 어느 경우든 현재
    가용한 daily 데이터로 돌릴 수 있는 profile만 반환(INTRADAY 요청은 CLOSE_REVIEW로 degrade)
    → 라이브 스캔 파일이 INTRADAY로 mislabel되지 않고 게이트도 항상 통과.
    """
    resolved = mode or current_scan_mode(now)
    return _LEGACY_MODE_TO_RUNNABLE_PROFILE.get(resolved, ScanProfile.CLOSE_REVIEW)


def execute_live_scan(
    settings: Settings,
    *,
    market: str = "KR",
    scan_mode: str = "PREMARKET",
    profile: ScanProfile | None = None,
    top_n: int = 10,
    capture_rejects: bool = True,
    now_iso: str | None = None,
) -> ScanReport:
    """라이브 KRX provider 조립 + 1회 스캔. launchd main()·봇 /scan refresh가 공유.

    SCAN-2 profile(additive): profile 주입 시 provider 조립 후 `ensure_runnable`로 capability
    게이트 — KRX provider는 daily_bars만 advertise하므로 PREMARKET_DAILY/CLOSE_REVIEW만 통과,
    INTRADAY_HOT/NXT_*는 ScanProfileUnavailable로 fail-loud(빈 스캔 날조 금지, 원칙 D). 통과 시
    policy의 legacy_scan_mode(candidate.v1)·만료·profile 식별자를 펀넬에 주입. profile 미주입
    (legacy /scan 경로): scan_mode 문자열 그대로·게이트 없음·기본 만료(기존 호환, 무회귀).

    capture_rejects=True(launchd 스케줄): reject jsonl 영속(Track2 forward verdict 데이터).
    False(on-demand /scan): candidate만 생산, reject_sink 생략 → reject 영속 안 함. 같은 날
    봇이 여러 번 재스캔해도 reject_records cohort(baseline)를 오염시키지 않는다 — Track2는
    launchd 1회 스캔의 reject만 측정 대상으로 본다(원칙: 측정 데이터 무결성).
    """
    trading_date = market_trading_date(market)
    now_iso = now_iso or utc_now_iso()
    run_id = new_run_id()

    # runnable=False(NXT signal funnel 미배선·OFF)는 **어떤 부작용(dir 생성·라이브 provider
    # 조립[KRX 인증·KIS quote])보다도 먼저** fail-fast한다 — NXT가 이제 minute_bars를 요구하므로
    # 아래 경로를 타면 "slice B 미배선"이 아니라 KRX/KIS 인프라 오류가 먼저 날 수 있다.
    # ensure_runnable을 빈 capability로 선호출해 not_runnable_reason을 정직하게 표면화(원칙 B).
    # frozenset() OK: runnable 체크가 capability 체크보다 앞이라 미사용.
    if profile is not None and not policy_for(profile).runnable:
        ensure_runnable(policy_for(profile), frozenset())

    output_dir = Path(settings.get("SHARED_CANDIDATES_DIR", "shared/candidates"))
    output_dir.mkdir(parents=True, exist_ok=True)

    provider = build_live_provider(settings, market)

    intraday_provider: IntradayBarsProvider | None = None
    scan_profile: str | None = None
    expires = 7.0  # legacy 기본(profile 미주입 시)
    if profile is not None:
        policy: ScanProfilePolicy = policy_for(profile)
        # capability 게이트: KRX provider(daily_bars/daily_history)에 더해, profile이 분봉을
        # 요구하면(INTRADAY_HOT) KIS 분봉 provider를 조립해 능력을 합집합으로 평가. 미배선
        # 데이터(NXT 등)로 가는 profile은 여전히 fail-loud(빈 스캔 날조 금지, 원칙 D).
        available = provider.capabilities
        if CAP_MINUTE_BARS in policy.required_capabilities:
            intraday_provider = build_live_intraday_provider(settings, market)
            available = available | intraday_provider.capabilities
        ensure_runnable(policy, available)
        scan_mode = policy.legacy_scan_mode
        scan_profile = str(policy.profile)
        expires = policy.expires_hours_from_open
    # Cap intraday minute-bar fetch to the written-candidate set + quarantine headroom. The top
    # (top_n + margin) scouts by scout_score are a superset of the written top_n even after the
    # writer backfills past quarantined candidates (see _INTRADAY_FETCH_MARGIN), so every emitted
    # candidate is enriched while the long tail of quota-rejects skips the expensive pagination.
    intraday_top_n = (
        top_n + _INTRADAY_FETCH_MARGIN if intraday_provider is not None else None
    )

    news_provider = build_news_provider(settings)
    news_now = datetime.fromisoformat(now_iso) if news_provider is not None else None

    # sector RS(SCAN-9): 최신 완료 세션의 업종 분류로 cross-section 1일 RS 맵 1회 구성.
    # 종목→자기섹터 RS soft 태그(family 비움). 데이터 부재→None→omit.
    sector_rs_provider = build_sector_rs_provider(
        provider.latest_completed_date.replace("-", ""), market
    )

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
            expires_hours_from_open=expires,
            scan_profile=scan_profile,
            daily_history_provider=provider,
            expected_bar_date=provider.latest_completed_date,
            news_provider=news_provider,
            news_now=news_now,
            intraday_provider=intraday_provider,
            intraday_top_n=intraday_top_n,
            sector_rs_provider=sector_rs_provider,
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
        expires_hours_from_open=expires,
        scan_profile=scan_profile,
        now_iso=now_iso,
        reject_sink=None,
        daily_history_provider=provider,
        expected_bar_date=provider.latest_completed_date,
        news_provider=news_provider,
        news_now=news_now,
        intraday_provider=intraday_provider,
        intraday_top_n=intraday_top_n,
        sector_rs_provider=sector_rs_provider,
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
    profile = ScanProfile(args.profile)
    log.info(
        "scan_runner booting",
        extra={"market": args.market, "profile": str(profile)},
    )
    # 스케줄은 명시 profile 사용(시각 auto-resolve 금지). 08:30 launchd가 NXT_PRE(08:00-08:50)로
    # 잘못 떨어져 runnable=False fail-loud 되는 것을 방지(GPT structure 지적). premarket_daily는
    # daily_bars만 요구 → KRX provider로 통과.
    execute_live_scan(
        settings,
        market=args.market,
        profile=profile,
        top_n=args.top_n,
        capture_rejects=True,  # launchd 스케줄 = Track2 reject 데이터 영속
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
