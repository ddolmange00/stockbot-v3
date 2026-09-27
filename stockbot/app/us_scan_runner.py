"""US scan runner — manual one-shot CLI for the full-universe scanner (read-only, no order path).

Usage:
    .venv/bin/python -m stockbot.app.us_scan_runner [--env-file PATH] [--slot HHMM] [--dry-run]

전면교체 (U3b): the universe is the NASDAQ Symbol Directory files and daily bars come from
yfinance in bulk. U7-a adds a bounded REGULAR-session enrichment: only the shortlist ranked by the
completed-daily 일중 잠재력 prior (U-A, ``us_scan._intraday_shortlist`` — 구 context_score 순은
저변동 상위에게 분봉 예산을 줘 S01/S04 임계 도달이 0 이었다) uses the account-less KIS minute
quotation client. It remains read-only and fail-soft.
env is loaded (US_SCAN_* knobs + data root) and TraderEnvGuard asserts an order-disabled posture.

Scan knobs (env-tunable, sourced defaults — us_flow/observe/plan.md U3b):
  US_SCAN_MIN_PRICE_USD  default 1.0    (NYSE/Nasdaq $1 continued-listing rule)
  US_SCAN_MIN_ADV_USD    default 1e7    (20d average dollar-volume liquidity floor — the durable cut)
  US_SCAN_TOP_N          default 25     (candidate pass width — 슬리브 합집합의 최종 상한)
  US_SCAN_SWING_TOP_N    default 20     (EOD 스윙 슬리브 상한 — 실측상 **실제 바인딩 컷**)
  US_SCAN_EVENT_TOP_N    default 5      (완료세션 이벤트 지속 슬리브 상한)
  US_SCAN_EXCLUDE_ETF    default true   (개별주 셋업 시스템 — hard ETF flag from the listing files)
  US_SCAN_YF_PERIOD      default 2y     (history depth — >=252 sessions for 12-1 momentum)
  US_SCAN_YF_BATCH       default 200    (yfinance tickers per download call — probe-measured ~8s/200)
  US_SCAN_INTRADAY_PROBE_TOP_N default 10 (KIS minute enrichment call budget PER SLOT)
  US_SCAN_INTRADAY_TOP_N default 5        (intraday cohort output cap)
  US_SCAN_FACTOR_TOP_N   default 500    (역행 강도 잔차 모멘텀 횡단면 폭 — ADV 상위 N)
  US_SCAN_FACTOR_HISTORY_DAYS default 700 (그 축의 창 달력일수 — 필요 401 세션 + 여유)
PREMARKET one-shot 의 스케줄 권위는 **trade 러너의 21:00 KST 슬롯**(``stockbot/app/runner.py``
``_SCAN_SLOTS`` 의 ``us_premarket``)이고, 분석 워커는 그 창이 지나도 산출이 없을 때만 같은 one-shot
을 띄우는 러너-OFF 폴백이다. REGULAR/AFTER 슬롯은 계속 워커가 소유한다. 호출자가 ``--env-file`` 을
주면 그 파일을, 없으면 :func:`resolve_env_file` 의 cwd 상대 기본을 로드한다. CLI 수동 실행도 같은
잠금(``.us_scan.lock``)을 공유한다.

U-D: REGULAR 슬롯은 하루 N회(워커 ``_us_auto_scan_slot`` · env ``US_SCAN_INTRADAY_SLOTS``)라
``--slot HHMM`` 으로 어느 슬롯인지 받아 관측 원장(``<US ledger>/observe/us_intraday_evidence-
<date>.jsonl``)의 행에 각인한다. 인자가 없으면(수동 실행) 슬롯은 ``null`` 로 남는다 — 지어내지
않는다. 후보 파일은 종전대로 덮어쓰므로 러너의 ``_latest_candidate_file`` 은 무영향이고, 슬롯마다
사라지는 관측값은 이 원장에만 남는다. KIS 분봉 예산은 슬롯당 shortlist(기본 10종목)이다.
"""
from __future__ import annotations

import logging
import os
import sys
from datetime import UTC, datetime
from pathlib import Path

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.kis_us_quote_feed import (
    build_us_quote_client,
    fetch_us_minute_history,
)
from stockbot.markets.us.sources.nasdaq_universe import (
    UsUniverseParams,
    load_nasdaq_universe,
)
from stockbot.markets.us.sources.us_breadth_provider import UsBreadthDailyLedger
from stockbot.markets.us.sources.us_edgar_fts import load_us_8k_event_index
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.sources.us_sector_provider import load_us_sectors
from stockbot.markets.us.sources.yf_bar_provider import fetch_yf_daily_bars_bulk
from stockbot.shared.paths import us_breadth_daily_path, us_market_ohlcv_cache_dir
from stockbot.shared.us_paths import US_DATA_LEDGER_DIR, US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
from stockbot.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from stockbot.shared.utils.file_lock import try_lock_exclusive
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.strategies.us_intraday import (
    UsIntradayBuild,
    append_us_intraday_evidence,
    build_us_intraday_evidence,
    build_us_intraday_evidence_record,
)
from stockbot.strategies.us_scan import UsScanConfig, run_us_scan
from stockbot.strategies.us_scout import UsScoutThresholds

logger = logging.getLogger(__name__)


def env_float(settings: Settings, key: str, default: float) -> float:
    raw = settings.get(key)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        return float(str(raw))
    except ValueError as exc:
        raise SystemExit(f"{key} must be numeric, got {raw!r}") from exc


def env_int(settings: Settings, key: str, default: int) -> int:
    return int(env_float(settings, key, float(default)))


def env_bool(settings: Settings, key: str, default: bool) -> bool:
    raw = settings.get(key)
    if raw is None or str(raw).strip() == "":
        return default
    return str(raw).strip().lower() != "false"


def build_config(settings: Settings) -> UsScanConfig:
    return UsScanConfig(
        universe=UsUniverseParams(
            exclude_etf=env_bool(settings, "US_SCAN_EXCLUDE_ETF", True),
        ),
        thresholds=UsScoutThresholds(),
        # 폭 knob 4종은 독립이다: 슬리브별 상한(swing/event/intraday)이 먼저 자르고 top_n 은 그
        # 합집합을 최종 절단한다. 2026-09-02 실측(swing 20/event 5 = 합 25 = top_n)에서는 top_n 이
        # 아니라 **swing 상한이 바인딩**했다 — 폭을 넓히려면 슬리브 상한부터 올려야 한다.
        top_n=env_int(settings, "US_SCAN_TOP_N", 25),
        swing_top_n=env_int(settings, "US_SCAN_SWING_TOP_N", 20),
        event_top_n=env_int(settings, "US_SCAN_EVENT_TOP_N", 5),
        intraday_probe_top_n=env_int(settings, "US_SCAN_INTRADAY_PROBE_TOP_N", 10),
        intraday_top_n=env_int(settings, "US_SCAN_INTRADAY_TOP_N", 5),
        min_adv_usd=env_float(settings, "US_SCAN_MIN_ADV_USD", 10e6),
        min_price_usd=env_float(settings, "US_SCAN_MIN_PRICE_USD", 1.0),
        # 역행 강도 축(S11-g) — 횡단면 폭과 창 길이. 둘 다 UNMEASURED_PRIOR(근거는 UsScanConfig).
        factor_top_n=env_int(settings, "US_SCAN_FACTOR_TOP_N", 500),
        factor_history_calendar_days=env_int(
            settings, "US_SCAN_FACTOR_HISTORY_DAYS", 700
        ),
    )


def resolve_env_file() -> str:
    for candidate in ("env/trade.env", "env/trader.paper.env"):
        if os.path.exists(candidate):
            return candidate
    return "env/trade.env"  # absent — load_env fails loud


def parse_env_file_arg(args: list[str]) -> str | None:
    """``--env-file PATH`` → 경로. 인자 부재 → None(호출자가 :func:`resolve_env_file` 기본을 쓴다).

    러너 슬롯이 자식으로 띄울 때 **자기가 로드한 env 파일**을 그대로 넘겨 기본 해소의 cwd 의존을
    끊는다. 값 부재는 fail-loud(조용히 기본으로 되돌아가면 어떤 env 로 돌았는지 알 수 없다).
    """
    if "--env-file" not in args:
        return None
    index = args.index("--env-file")
    if index + 1 >= len(args) or not args[index + 1].strip():
        raise SystemExit("--env-file requires a path")
    return args[index + 1].strip()


def parse_slot_arg(args: list[str]) -> str | None:
    """``--slot HHMM`` → 슬롯 라벨. 인자 부재 → None. 값 부재/오형식은 fail-loud.

    라벨은 워커 마커(``us_scan.INTRADAY.<date>.<HHMM>.done``)와 **같은 토큰**이라 원장 행과
    마커를 사람이 눈으로 짝지을 수 있다.
    """
    if "--slot" not in args:
        return None
    index = args.index("--slot")
    if index + 1 >= len(args):
        raise SystemExit("--slot requires an HHMM value")
    raw = args[index + 1].strip()
    if len(raw) != 4 or not raw.isdigit() or not (0 <= int(raw[:2]) <= 23) or not (
        0 <= int(raw[2:]) <= 59
    ):
        raise SystemExit(f"--slot must be HHMM ET, got {args[index + 1]!r}")
    return raw


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    dry_run = "--dry-run" in args
    slot = parse_slot_arg(args)
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    settings = load_env(parse_env_file_arg(args) or resolve_env_file())
    TraderEnvGuard.check(settings)
    return run_once(settings, slot=slot, dry_run=dry_run)


def run_once(settings: Settings, *, slot: str | None, dry_run: bool = False) -> int:
    """One scan pass with already-loaded settings (no env loading, no boot guard).

    ``main`` is the legacy CLI: it loads the trader env and runs ``TraderEnvGuard`` (which the
    S8-H fence refuses after the Rust cutover). The display-only data job
    (``scripts/ops/data_jobs/us_scan.py``) calls this directly with a producer view of the
    settings — the pass itself reads only account-less quote credentials and public sources and
    writes the candidate file and its observation ledgers.
    """
    config = build_config(settings)
    calendar = UsTradingCalendar()
    now = datetime.now(tz=UTC)

    observe_root = Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
    state_root = Path(settings.get("US_DATA_STATE_DIR", US_DATA_STATE_DIR) or US_DATA_STATE_DIR)
    state_root.mkdir(parents=True, exist_ok=True)
    # 관측 원장 자리 = US 원장 계층의 observe 파티션(entry_deny 형제 규약 — 경로 SSOT 는
    # stockbot.shared.paths.us_intraday_evidence_log_path, 계층 루트만 여기서 해소).
    evidence_root = Path(
        settings.get("US_DATA_LEDGER_DIR", US_DATA_LEDGER_DIR) or US_DATA_LEDGER_DIR
    ) / "observe"
    lock_handle = (state_root / ".us_scan.lock").open("a+")
    if not try_lock_exclusive(lock_handle, nonblocking=True):
        lock_handle.close()
        print("[us-scan] another scan is already running — skip duplicate")
        return 0
    output_dir = observe_root / "candidates"
    universe_cache = observe_root / "universe"
    trading_date = market_trading_date("US", now)
    today_yyyymmdd = trading_date.replace("-", "")

    yf_period = str(settings.get("US_SCAN_YF_PERIOD") or "2y").strip()
    yf_batch = env_int(settings, "US_SCAN_YF_BATCH", 200)

    def load_universe():
        return load_nasdaq_universe(
            config.universe, cache_dir=universe_cache, today_yyyymmdd=today_yyyymmdd
        )

    def fetch_bars(yf_symbols):
        return fetch_yf_daily_bars_bulk(yf_symbols, period=yf_period, batch_size=yf_batch)

    sector_cache = observe_root / "universe"  # co-located with the listing-file cache

    def load_sectors():
        return load_us_sectors(cache_dir=sector_cache, today_yyyymmdd=today_yyyymmdd)

    # 분봉 예산 선택 근거({symbol: shortlist receipt}) — ``run_us_scan`` 이 load_intraday 호출
    # **전에** 채운다(S11-g). 원장 행이 "왜 이 종목이 분봉을 받았나"를 들고 있어야 임계 판정과
    # 선택 규칙을 따로 검증할 수 있다(요약은 프로세스와 함께 사라진다).
    shortlist_receipt: dict[str, dict] = {}

    def load_intraday(requests):
        """Fetch full current regular-session minute history for the bounded shortlist only.

        U-D: every probed symbol also lands in the observation ledger -- observed or not. The
        scan keeps only what cleared the thresholds, so a silent drop here would erase exactly
        the sample needed to judge whether the thresholds are right.

        S11-g: each row also carries the shortlist receipt (``shortlist_rank``/``intraday_prior``/
        ``low_vol_pctile``) -- additive optional keys, absent -> None (never invented).
        """
        client = build_us_quote_client(settings)
        pit_cutoff = now.isoformat()
        evidence = {}
        for request in requests:
            provider_error = None
            try:
                bars = fetch_us_minute_history(
                    client,
                    request.symbol,
                    nmin=1,
                    target_bars=390,
                    excd=request.excd,
                    include_prev_day=False,
                    max_pages=4,
                )
                build = build_us_intraday_evidence(request, bars, now=now)
            except Exception as exc:  # one bad venue/symbol must not erase the remaining shortlist
                logger.warning("US intraday minute fetch failed for %s: %s", request.symbol, exc)
                build = UsIntradayBuild(None, "PROVIDER_ERROR")
                provider_error = f"PROVIDER_ERROR: {type(exc).__name__}"
            record = build_us_intraday_evidence_record(
                request,
                build,
                thresholds=config.intraday_thresholds,
                trading_date=trading_date,
                slot=slot,
                at_utc=datetime.now(tz=UTC).isoformat(),
                pit_cutoff=pit_cutoff,
                provider_error=provider_error,
            )
            receipt = shortlist_receipt.get(request.symbol) or {}
            record.update({
                "shortlist_rank": receipt.get("rank"),
                "intraday_prior": receipt.get("intraday_prior"),
                "low_vol_pctile": receipt.get("low_vol_pctile"),
            })
            try:
                append_us_intraday_evidence(evidence_root, record)
            except OSError as exc:  # 관측 원장 실패가 스캔을 죽이지 않는다(사유는 크게 남긴다)
                logger.warning(
                    "US intraday evidence append failed for %s: %s", request.symbol, exc,
                )
            if build.evidence is not None:
                evidence[request.symbol] = build.evidence
        return evidence

    if dry_run:
        print(
            f"[us-scan] dry-run: config={config} period={yf_period} batch={yf_batch} "
            f"slot={slot} output_dir={output_dir} evidence_root={evidence_root}"
        )
        return 0

    summary = run_us_scan(
        config,
        now=now,
        output_dir=output_dir,
        load_universe=load_universe,
        fetch_bars=fetch_bars,
        load_sectors=load_sectors,
        load_intraday=load_intraday,
        calendar=calendar,
        # 이번 패스가 이미 받은 벌크 봉을 일자별 원장으로 영속(신규 콜 0·fail-soft —
        # 스코어카드 US 정산·횡단면 스크린·forward 측정의 가격 SSOT).
        history_store=UsMarketOhlcvStore(
            us_market_ohlcv_cache_dir(state_root), calendar=calendar
        ),
        # 시장 내부지표 일 원장(W4-P0c) — 세션 키 불변·append 1회. forward 정산의 유일한 표본
        # 축적 경로이며 재료는 위 원장/벌크라 신규 콜 0.
        breadth_ledger=UsBreadthDailyLedger(us_breadth_daily_path(state_root)),
        # 분봉 예산 영수증 sink(위 load_intraday 클로저가 읽는다).
        shortlist_receipt_out=shortlist_receipt,
        # 8-K 사건유형 색인(W11-A) — **디스크 판독만**(신규 콜 0). 수집은 워커 슬롯
        # ``_run_us_8k_event_index_once`` 소관이고, 여기서는 이미 모인 색인을 후보 파일 관측
        # 축으로 실어 보낸다. 색인이 없으면(슬롯 미가동·첫날) None → 후보 파일은 종전과 동일.
        event_index=load_us_8k_event_index(state_root),
    )
    print(
        f"[us-scan] {summary.trading_date} phase={summary.phase} mode={summary.scan_mode} "
        f"universe={summary.universe_size} bars={summary.bars_fetched} empty={summary.bars_empty} "
        f"quality={summary.quality_passed} liquidity={summary.liquidity_passed} "
        f"typed={summary.typed} written={summary.written} run_id={summary.run_id}"
    )
    if summary.universe_counts:
        print(f"  universe {summary.universe_counts}")
    if summary.sector_counts:
        print(f"  sector {summary.sector_counts}")
    if summary.factor_counts:
        print(f"  residual_momentum {summary.factor_counts}")
    if summary.drop_reasons:
        for reason, count in summary.drop_reasons.most_common():
            print(f"  drop {reason}: {count}")
    if summary.output_path:
        print(f"  -> {summary.output_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
