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
from pathlib import Path

from common.utils.atomic_json import append_jsonl
from common.utils.env_loader import DiscordEnvGuard, Settings, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.provenance import new_run_id
from common.utils.time_utils import market_trading_date, utc_now_iso
from v3_discord.scanner.reject_tracker.models import RejectRecord
from v3_discord.scanner.scan_orchestrator import (
    BarProvider,
    RejectSink,
    ScanReport,
    run_scan,
)
from v3_discord.scanner.signal_enrichment import (
    ShortInterestProvider,
    SupplyFlowProvider,
)

log = get_logger(__name__)


def build_jsonl_reject_sink(path: str | Path) -> RejectSink:
    """RejectRecord → jsonl append(영속). 복원(from_dict)은 forward verdict 작업서(월요일)."""

    def sink(rec: RejectRecord) -> None:
        append_jsonl(path, rec.to_dict())

    return sink


def build_live_provider(settings: Settings) -> BarProvider:
    """라이브 KIS universe-bar provider. 월요일 KIS probe 후 배선.

    읽기전용 KIS 스택 common 승격(KisDataFeed 기반 일봉+지표→BarData) 전제. 그 전엔
    fail-loud — 데이터 없는 빈 스캔 자동화는 dangling(원칙 D). settings는 배선 시 소비.
    """
    raise NotImplementedError(
        "라이브 BarProvider 미배선: 월요일 KIS probe 후 universe-bar 어댑터 배선 필요 "
        "(읽기전용 KIS 스택 common 승격과 묶음)"
    )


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
) -> ScanReport:
    """provider 주입형 1회 스캔(네트워크 격리 테스트 가능).

    candidate 파일은 output_dir(writer가 명명), reject jsonl은 reject_dir/<market>_<date>.jsonl.
    reject 0건이면 jsonl 미생성(빈 파일 안 만듦 — sink 미호출).

    supply/short provider 주입 시 scout 통과분에 수급/공매도 soft 태그 부착(랭킹 무영향).
    라이브 KRX authed provider는 월요일 BarProvider와 함께 build_live_provider 계열서 조립.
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

    # 월요일 provider 배선 전엔 NotImplementedError 전파(빈 스캔 자동화 금지). 배선 후 정상 작동.
    provider = build_live_provider(settings)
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
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
