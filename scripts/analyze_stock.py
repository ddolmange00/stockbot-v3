#!/usr/bin/env python3
"""Produce one durable stock analysis (KR or US) for the Desk without order capability.

This command is the explicit network worker behind ``ANALYZE_SYMBOL`` requests.  KR analysis uses
official DART data plus an account-less ``KIS_QUOTE_*`` client; US analysis (SU-1) uses the same
account-less credential against the KIS overseas quote TRs plus keyless NASDAQ listing/screener
caches.  Both persist the exact analysis/chart revisions and refresh the Desk snapshot from durable
stores with network enrichment disabled.  Neither imports an order client, balance API, runner, or
bot control path.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import logging
import sys
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx

# httpx 는 요청 라인을 INFO 로 찍는데 OpenDART URL 의 쿼리스트링에 ``crtfc_key`` 가 그대로
# 들어간다. 저장소 로깅이 INFO 싱크를 켜므로 그대로 두면 **DART API 키가 워커 로그에 남는다**
# (실측 2026-08-02: `HTTP Request: GET .../list.json?crtfc_key=...`). 분석 1건이 DART 를 10+회
# 부르므로 노출 면이 넓다. stockbot/surface/telegram/notifier.py 의 봇 토큰 처방과 같은 조치다.
logging.getLogger("httpx").setLevel(logging.WARNING)

_REPO = Path(__file__).resolve().parent.parent
for _path in (_REPO, _REPO / "python"):
    if str(_path) not in sys.path:
        sys.path.insert(0, str(_path))

from stockbot.analysis.analyze_symbol_jobs import (  # noqa: E402
    SHADOW_PREMARKET_ACTOR,
    AnalyzeSymbolJob,
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    CandidateAnalysisPin,
    validate_analysis_symbol,
)
from stockbot.analysis.chart_series_store import ChartSeriesStore  # noqa: E402
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore  # noqa: E402
from stockbot.analysis.daily_analysis_basis import completed_daily_series  # noqa: E402
from stockbot.analysis.discover_broker_reports import (  # noqa: E402
    discover_and_intake_naver_reports,
)
from stockbot.analysis.produce_company_analysis import (  # noqa: E402
    CompanyAnalysisRequest,
    SectionLoad,
    SectionUnavailable,
)
from stockbot.markets.kr.analysis.produce_kr_company_analysis import (  # noqa: E402
    PreferredShareNotAnalyzed,
    preferred_issuer_code,
    produce_kr_company_analysis,
)
from stockbot.markets.kr.market_context.krx_index_history import (  # noqa: E402
    cache_to_bars,
    load_cache,
)
from stockbot.markets.kr.sources.dart_client import load_dart_corp_code_map  # noqa: E402
from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client  # noqa: E402
from stockbot.markets.kr.sources.kis_sector_master import (  # noqa: E402
    KisSectorTaxonomy,
    KisValueSnapshot,
    load_cached_taxonomy,
    load_value_master_cache,
)
from stockbot.markets.kr.sources.krx_short_balance_inbox import (  # noqa: E402
    UNSUPPORTED_REASON,
    build_short_balance_provider,
)
from stockbot.markets.us.analysis.produce_us_company_analysis import (  # noqa: E402
    produce_us_company_analysis,
)
from stockbot.markets.us.sources.finnhub_client import FinnhubClient  # noqa: E402
from stockbot.markets.us.sources.finra_short import FinraShortClient  # noqa: E402
from stockbot.markets.us.sources.kis_us_quote_feed import (  # noqa: E402
    build_us_quote_client,
)
from stockbot.markets.us.sources.nasdaq_universe import (  # noqa: E402
    refresh_us_universe_master,
)
from stockbot.markets.us.sources.official_sector_data import OfficialSectorDataClient  # noqa: E402
from stockbot.markets.us.sources.sec_13f import Sec13FCacheClient  # noqa: E402
from stockbot.markets.us.sources.sec_company_filing import (  # noqa: E402
    SecCompanyFilingClient,
)
from stockbot.markets.us.sources.sec_document_cache import (  # noqa: E402
    CACHE_FILENAME as SEC_DOCUMENT_CACHE_FILENAME,
)
from stockbot.markets.us.sources.sec_edgar_client import (  # noqa: E402
    SecEdgarClient,
    configure_document_cache,
)
from stockbot.markets.us.sources.sec_form4 import SecForm4Client  # noqa: E402
from stockbot.markets.us.sources.sec_ftd import SecFtdCacheClient  # noqa: E402
from stockbot.markets.us.sources.sec_nport import NportHoldersClient  # noqa: E402
from stockbot.markets.us.sources.sec_schedule13 import SecSchedule13Client  # noqa: E402
from stockbot.markets.us.sources.sec_submissions import SecSubmissionsClient  # noqa: E402
from stockbot.markets.us.sources.us_sector_provider import load_us_sectors  # noqa: E402
from stockbot.markets.us.us_index_history import (  # noqa: E402
    load_us_benchmark,
    refresh_us_index_history,
)
from stockbot.shared.contracts.company_analysis import (  # noqa: E402
    CandidateAnalysisSource,
    MarketSnapshot,
)
from stockbot.shared.contracts.instrument_evidence import (  # noqa: E402
    EvidenceHealth,
    SourceEvidence,
)
from stockbot.shared.kis.config import from_trader_quote_settings  # noqa: E402
from stockbot.shared.market_freshness import MARK_STALE_AFTER_SECONDS  # noqa: E402
from stockbot.shared.paths import (  # noqa: E402
    analysis_lake_dir,
    index_history_cache_path,
    kis_value_master_cache_path,
    resolve_inbox_dir,
    resolve_observe_dir,
    resolve_state_dir,
    surface_snapshot_path,
    us_cik_map_cache_path,
    us_universe_master_cache_path,
)
from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR  # noqa: E402
from stockbot.shared.utils.env_loader import (  # noqa: E402
    Settings,
    TraderEnvGuard,
    load_env,
)
from stockbot.shared.utils.time_utils import market_trading_date  # noqa: E402

_KST = ZoneInfo("Asia/Seoul")
_GENERATOR_REVISION = "stock_analyze_once.v3.candidate_input_receipt"
_AUTO_SHORT_PROVIDER = object()


def export_surface_snapshot(
    settings: Any,
    *,
    now: datetime | None = None,
    allow_network_enrichment: bool = False,
) -> Path:
    """Retired projection step (2026-10-04): returns the legacy export path, writes nothing.

    An analysis used to rebuild the whole legacy ``surface_snapshot.json`` (``surface_export``,
    the legacy trading graph) so the FastAPI desk could see the job and its summary row. The
    Rust desk reads the durable stores this script writes (``company_analysis/<M>_<S>.json`` and
    the analysis job store) directly, and the export itself is retired
    (``scripts/ops/data_jobs/surface_refresh.py``), so nothing is projected here any more. The
    function stays as the one seam ``analyze_once``/``run_job_once`` call after the durable
    receipt.
    """
    del now, allow_network_enrichment
    return surface_snapshot_path(resolve_observe_dir(settings))


class _SettingsOverlay:
    """Read-only Settings overlay used to isolate analysis artifacts from runtime data."""

    def __init__(self, base: Settings, overrides: dict[str, str]) -> None:
        self._base = base
        self._overrides = dict(overrides)
        self.source = f"{base.source} (analysis overlay)"

    def require(self, key: str) -> str:
        if key in self._overrides:
            return self._overrides[key]
        return self._base.require(key)

    def get(self, key: str, default: str | None = None) -> str | None:
        if key in self._overrides:
            return self._overrides[key]
        return self._base.get(key, default)


def _isolated_settings(settings: Settings, output_dir: str | Path) -> _SettingsOverlay:
    root = Path(output_dir)
    return _SettingsOverlay(
        settings,
        {
            "DATA_STATE_DIR": str(root / "state"),
            "DATA_LEDGER_DIR": str(root / "ledger"),
            "DATA_OBSERVE_DIR": str(root / "observe"),
            "DATA_INBOX_DIR": str(root / "inbox"),
            "DATA_LEARNING_DIR": str(root / "learning"),
        },
    )


def _listed_issuer(
    settings: Settings | _SettingsOverlay, symbol: str, now: datetime
) -> str | None:
    """우선주·종류주의 발행사 보통주 단축코드(대표님 결정 2026-10-06: 우선주는 유니버스에 두고 발행사 공시로 본다).

    연결 = KRX 상장 이력(``<state>/symbol_master/kr_listing_history.json``)의 ISIN 발행체 — acc_inputs 와 같은 규칙
    (``stockbot_io.jobs.ingest_acc_inputs.issuer_links``), 단축코드 모양으로 추정하지 않는다. 문서가 없거나 읽을 수
    없거나 연결이 하나로 정해지지 않으면 None(분석하지 않고 사유를 남긴다).
    """
    from stockbot_io.jobs.ingest_acc_inputs import issuer_links

    path = resolve_state_dir(settings) / "symbol_master" / "kr_listing_history.json"
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
        links, _unlinked, _base, _revision = issuer_links(doc, now.astimezone(_KST).date())
    except (OSError, ValueError):
        return None
    return links.get(symbol)


def _load_cached_sector_taxonomy(
    settings: Settings | _SettingsOverlay,
) -> KisSectorTaxonomy | None:
    """Read the scanner's last-good taxonomy without downloads, KIS calls, or cache writes."""
    return load_cached_taxonomy(resolve_state_dir(settings))


def _load_cached_value_snapshot(
    settings: Settings | _SettingsOverlay,
) -> KisValueSnapshot | None:
    """SC-1② 밸류 마스터를 **디스크에서만** 읽는다(동종 시총 순위 모집단 · 조회 0콜).

    스캐너가 업종 마스터와 **같은 zip 한 번의 다운로드**로 채워 두는 파일이라 분석 워커는
    읽기만 한다. 없으면 None → 순위만 사유와 함께 비고 분석 나머지는 그대로 나온다.
    """
    return load_value_master_cache(kis_value_master_cache_path(resolve_state_dir(settings)))


def _benchmark_for_symbol(
    settings: Settings | _SettingsOverlay,
    taxonomy: KisSectorTaxonomy | None,
    symbol: str,
    *,
    market: str = "KR",
) -> tuple[str | None, dict[str, float] | None]:
    """종목 시장의 벤치마크 지수 일봉을 **디스크 캐시에서** 읽는다(조회 0콜).

    베타·잔차변동성의 벤치마크이며 **시장 선택의 단일 지점**이다(KR/US 둘 다 여기서 고른다 —
    호출부마다 다른 지수를 붙이면 시장이 섞인다). 캐시는 읽기만 하고 이 함수는 네트워크·
    재기록을 하지 않는다(분석 워커의 무주문·무증설 경계 유지).

    KR = 종목이 속한 보드(KOSPI/KOSDAQ)의 ``*_index_history.json``(러너/warmup 이 채운다).
    소속 보드를 모르면(유니버스 마스터 미주입) 임의로 코스피를 붙이지 않고 None 을 돌려준다 —
    코스닥 종목을 코스피에 회귀시킨 베타는 틀린 값이지 근사가 아니다.

    US = S&P500 대용 ETF(SPY) 일봉 캐시(``trade.application.us_index_history`` producer).
    **상장 거래소(NASDAQ/NYSE/AMEX)로 다시 나누지 않는다** — 국장의 보드 분기는 코스피/코스닥이
    서로 다른 벤치마크라서 필요한 것이고, 미장 3거래소는 같은 S&P500 에 회귀하는 것이 관례다.
    거래소는 프로필 캐시가 차가우면 비는 값이라, 그걸 게이트로 쓰면 벤치마크 타당성과 무관한
    사유로 베타가 빈다.
    """
    if market == "US":
        return load_us_benchmark(resolve_state_dir(settings))
    row = taxonomy.rows.get(symbol) if taxonomy is not None else None
    board = (row.market or "").strip().upper() if row is not None else ""
    if board not in {"KOSPI", "KOSDAQ"}:
        return None, None
    bars = cache_to_bars(load_cache(index_history_cache_path(board, resolve_state_dir(settings))))
    if not bars:
        return None, None
    return board, {bar.date: bar.close for bar in bars}


def _refresh_us_benchmark_history(
    settings: Settings | _SettingsOverlay,
    quote_client: Any,
    *,
    now: datetime,
) -> None:
    """미장 벤치마크(SPY) 일봉 캐시를 마지막 완료 세션까지 채운다 — 이 분석의 베타 입력 producer.

    국장은 러너/warmup 이 지수 캐시를 채우지만 미장에는 그 상주 producer 가 없다. 분석이 이미
    들고 있는 **계정 없는** quote 클라이언트로 여기서 채운다(콜드 6콜·같은 날 재실행 0콜·
    하루 지나면 1콜). 실패는 이 축만 비우고 분석 전체를 죽이지 않는다 — 베타는 보조축이고,
    사유는 stderr 영수증으로 남는다(조용한 빈 값 금지).
    """
    try:
        result = refresh_us_index_history(
            quote_client, state_dir=resolve_state_dir(settings), now=now
        )
    except Exception as exc:
        print(f"us benchmark history refresh failed: {type(exc).__name__}", file=sys.stderr)
        return
    if result.reason is not None:
        print(
            f"us benchmark history not extended: {result.reason} (bars={result.bars})",
            file=sys.stderr,
        )


def _symbol(value: str, market: str = "KR") -> str:
    """시장 문법으로 정규화·검증한 심볼(계약과 같은 함수 — CLI 전용 문법 분기 금지)."""
    return validate_analysis_symbol(market, value)


def _us_universe_cache_dir(settings: Settings | _SettingsOverlay) -> Path:
    """미장 무키 캐시(NASDAQ 심볼 디렉터리·스크리너) 디렉토리 — US 스캔과 **같은 자리**를 쓴다.

    한 파일을 두 소비자가 공유하므로 하루 다운로드가 1회로 유지된다(스캔이 먼저 받으면 분석은
    디스크만 읽는다).
    """
    root = settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR
    return Path(root) / "universe"


def _us_profile(
    settings: Settings | _SettingsOverlay, symbol: str, *, now: datetime
) -> dict[str, Any]:
    """회사명·거래소·섹터·업종·시총(USD) — 키 없는 공개 캐시에서만 읽는다(KIS 콜 0).

    두 소스 모두 축별 fail-soft 다: 실패하면 그 축만 비고(사유는 producer 영수증이 남긴다) 분석
    자체는 진행한다 — 시세·기술지표는 이 축들과 독립이다.
    """
    from stockbot.markets.us.sources import us_open_reference as uo
    from stockbot.shared.utils.atomic_json import read_json_or_none

    today_et = market_trading_date("US", now).replace("-", "")
    cache_dir = _us_universe_cache_dir(settings)
    # T4.12: under the switch the master is the KIS-built one the dictionary job wrote and the
    # sectors and caps the day cache of SEC SIC x KIS close — no screener or directory call.
    open_reference = uo.us_reference_is_open()
    profile: dict[str, Any] = {"profile_asof": None, "profile_source": uo.identity_source()}
    try:
        master_path = us_universe_master_cache_path(resolve_state_dir(settings))
        master = (read_json_or_none(master_path) or {}) if open_reference else refresh_us_universe_master(
            master_path,
            cache_dir=cache_dir,
            today_yyyymmdd=today_et,
            now=now,
        )
        row = next(
            (
                item for item in master.get("symbols") or []
                if isinstance(item, dict) and str(item.get("symbol", "")).upper() == symbol
            ),
            None,
        )
        if row is not None:
            profile["company_name"] = str(row.get("name") or "").strip() or None
            profile["exchange"] = str(row.get("exchange") or "").strip() or None
        profile["profile_asof"] = master.get("source_date")
    except Exception as exc:
        print(f"us universe master unavailable: {type(exc).__name__}", file=sys.stderr)
    try:
        sectors = (uo.load_open_us_sectors(cache_dir, today_yyyymmdd=today_et) if open_reference
                   else load_us_sectors(cache_dir=cache_dir, today_yyyymmdd=today_et))
        sector_row = sectors.rows.get(symbol)
        if sector_row is not None:
            profile["sector"] = sector_row.sector or None
            profile["industry"] = sector_row.industry or None
            profile["market_cap_usd"] = sector_row.market_cap_usd
            profile["profile_asof"] = profile.get("profile_asof") or today_et
    except Exception as exc:
        print(f"us sector snapshot unavailable: {type(exc).__name__}", file=sys.stderr)
    return profile


def _required_secret(settings: Settings | _SettingsOverlay, key: str) -> str:
    value = settings.require(key).strip()
    if not value:
        raise RuntimeError(f"{key} is required")
    return value


def _require_accountless_quote_client(client: Any) -> None:
    config = getattr(client, "config", None)
    if config is None or any(
        hasattr(config, field)
        for field in ("account_no", "account_pd", "enable_trading", "confirm_live")
    ):
        raise RuntimeError("stock analysis requires an account-less quote-only client")


# 공매도 **잔고**(short interest)의 유일한 정본은 KRX MDC ``[33001]`` 이고 그 화면은 로그인 세션이
# 있어야 열려 자동 수집이 불가하다(DK-18 S8-c 에서 계정 폐기 → provider 삭제). 대체 소스 부재도
# 실측이다: KIS 는 공매도 **거래량**(FHPST04830000)만 주고 잔고 TR 이 없으며 KRX Open API 도 잔고를
# 주지 않는다. 거래량·대차잔고는 대용재가 아니므로 이름만 바꿔 채우지 않는다.
# W11-C(2026-09-06)로 그 축을 **사람 손 수집**으로 되살렸다 — owner/lead 가 MDC 세션으로 받은 CSV 를
# 인박스에 넣으면 원장이 되고(``krx_short_balance_inbox``), 종목분석은 그 원장을 읽는다. 원장이
# 아직 없을 때만 아래 sentinel 로 UNSUPPORTED + 사유를 남긴다(§D 강등 금지).
_KR_SHORT_UNSUPPORTED_REASON = UNSUPPORTED_REASON


class _KrShortInterestUnavailable:
    """공매도 잔고 축을 **사유와 함께** 비우는 sentinel provider(원장 부재 전용).

    ``short_provider=None`` 로 넘기면 계약이 "provider not configured"(설정 누락)로 기록돼 사실과
    다르다 — 설정 문제가 아니라 **수집된 원장이 없다**. ``SectionUnavailable`` 를 던지면
    ``produce_company_analysis`` 가 그 문자열을 그대로 담아 ``short`` 섹션을 UNSUPPORTED 로
    영속한다(``EvidenceHealth.UNSUPPORTED`` + ``blank_reason``).
    """

    def get_short_balances(self, symbol: str, trading_date: str):
        raise SectionUnavailable(_KR_SHORT_UNSUPPORTED_REASON)


def _kr_short_provider(settings: Any, trading_date: str) -> Any:
    """종목분석용 공매도 잔고 provider — 원장이 있으면 실 provider, 없으면 사유 sentinel.

    **STALE 원장도 그대로 넘긴다**(스캔과 다른 점). 스캔은 오래된 잔고로 신호를 발화하면 과거
    변화를 오늘 판단으로 파는 셈이라 STALE 에서 축을 끊지만, 종목분석은 사람이 읽는 표면이라
    "마지막 공표일이 언제인 값"을 보여 주는 편이 비우는 것보다 정직하다 — 섹션 health 가
    ``STALE`` 로 그 사실을 말한다(``produce_kr_company_analysis.short_loader``).
    """
    try:
        provider = build_short_balance_provider(resolve_state_dir(settings))
        if provider.latest_published_for(trading_date) is None:
            return _KrShortInterestUnavailable()
        return provider
    except Exception:  # 원장 판독 실패도 축 부재로 정직하게 강등(분석 전체를 죽이지 않는다)
        return _KrShortInterestUnavailable()


def _candidate_market_loader(
    pin: CandidateAnalysisPin,
    *,
    chart_store: ChartSeriesStore,
    symbol: str,
    now: datetime,
):
    series = chart_store.load_by_id(pin.bar_revision)
    if series is None:
        raise LookupError(f"candidate pinned chart revision missing: {pin.bar_revision}")
    if series.symbol != symbol or series.market != "KR":
        raise RuntimeError("candidate pinned chart identity does not match analysis symbol")
    price_at = datetime.fromisoformat(pin.current_price_asof.replace("Z", "+00:00"))
    age_seconds = (now - price_at.astimezone(UTC)).total_seconds()
    if age_seconds < 0:
        raise RuntimeError("candidate current price timestamp is in the future")
    series_at = datetime.fromisoformat(series.as_of.replace("Z", "+00:00"))
    if series_at > price_at:
        raise RuntimeError("candidate chart availability follows its pinned price observation")
    if series_at > datetime.fromisoformat(pin.candidate_pit_cutoff.replace("Z", "+00:00")):
        raise RuntimeError("candidate chart availability follows its original candidate cutoff")
    completed, basis = completed_daily_series(series)
    input_document = json.dumps(
        pin.to_dict(), sort_keys=True, ensure_ascii=False, separators=(",", ":")
    )
    input_revision = "candidate_pin_" + hashlib.sha256(input_document.encode()).hexdigest()[:24]
    source = CandidateAnalysisSource(
        candidate_id=pin.candidate_id, scan_run_id=pin.scan_run_id,
        candidate_pit_cutoff=pin.candidate_pit_cutoff, input_revision=input_revision,
        schema_version="candidate_analysis_source.v2", input_document=input_document,
    )
    snapshot = MarketSnapshot(
        price=float(pin.current_price), price_as_of=pin.current_price_asof,
        bar_revision=completed.bar_set_id if completed is not None else series.bar_set_id,
        daily_basis=basis, candidate_source=source,
    )
    if completed is not None:
        chart_store.archive_many((completed,))
    health = (
        EvidenceHealth.LIVE
        if age_seconds <= MARK_STALE_AFTER_SECONDS
        else EvidenceHealth.STALE
    )
    revision = "candidate_market_" + hashlib.sha256(
        f"{input_revision}|{basis.revision}".encode()
    ).hexdigest()[:24]

    def load(inner: CompanyAnalysisRequest) -> SectionLoad[MarketSnapshot]:
        if inner.symbol != symbol or inner.market != "KR":
            raise RuntimeError("candidate market loader symbol mismatch")
        if datetime.fromisoformat(inner.pit_cutoff.replace("Z", "+00:00")) < price_at:
            raise RuntimeError("candidate price observation follows analysis cutoff")
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pinned_chart_and_mark",
                section="price_bars",
                revision=revision,
                member_revisions=tuple(dict.fromkeys((
                    pin.bar_revision, snapshot.bar_revision, basis.calendar_revision, basis.revision,
                    input_revision, pin.candidate_id, pin.scan_run_id,
                ))),
                as_of=pin.current_price_asof,
                health=health,
                coverage=1.0,
                blank_reason=basis.blank_reason,
            ),
            payload=snapshot,
            chart_series=completed,
        )

    return load


def analyze_once(
    settings: Settings | _SettingsOverlay,
    *,
    symbol: str,
    fallback_name: str,
    quote_client: Any | None,
    dart_get_bytes: Any,
    dart_get_json: Any,
    now: datetime | None = None,
    candidate_pin: CandidateAnalysisPin | None = None,
    short_provider: Any = _AUTO_SHORT_PROVIDER,
    project_surface: bool = True,
    report_discovery_fn: Any | None = None,
) -> dict[str, object]:
    """Fetch, persist, and project one symbol through the formal CompanyAnalysis contract."""
    normalized_symbol = _symbol(symbol)
    current = (now or datetime.now(UTC)).astimezone(UTC)
    if current.tzinfo is None or current.utcoffset() is None:
        raise ValueError("now must include timezone")
    if candidate_pin is None:
        _require_accountless_quote_client(quote_client)
    dart_api_key = _required_secret(settings, "DART_API_KEY")
    observe_dir = resolve_observe_dir(settings)
    cache_dir = observe_dir / "dart_analysis_cache"
    chart_store = ChartSeriesStore(observe_dir)
    pinned_market_loader = (
        _candidate_market_loader(
            candidate_pin,
            chart_store=chart_store,
            symbol=normalized_symbol,
            now=current,
        )
        if candidate_pin is not None
        else None
    )
    corp_map = load_dart_corp_code_map(
        dart_get_bytes,
        dart_api_key,
        cache_dir / "corp_codes.json",
        current.astimezone(_KST).strftime("%Y%m%d"),
    )
    corp_code = corp_map.get(normalized_symbol)
    # 대표님 결정 2026-10-06: OpenDART 는 보통주 코드에만 붙으므로 우선주는 상장 이력의 ISIN 발행체로 이은 발행사
    # 보통주의 고유번호로 공시·재무를 읽는다(시세·차트는 우선주 자신의 것).
    filings_issuer: str | None = None
    if corp_code is None:
        filings_issuer = _listed_issuer(settings, normalized_symbol, current)
        if filings_issuer is not None:
            corp_code = corp_map.get(filings_issuer)
    if corp_code is None:
        if filings_issuer is None:
            taxonomy = _load_cached_sector_taxonomy(settings)
            filings_issuer = (
                preferred_issuer_code(taxonomy.rows, normalized_symbol) if taxonomy else None
            )
        if filings_issuer is not None:
            raise PreferredShareNotAnalyzed(normalized_symbol, filings_issuer)
        raise LookupError(f"OpenDART listed-company mapping has no symbol {normalized_symbol}")

    request = CompanyAnalysisRequest(
        symbol=normalized_symbol,
        market="KR",
        fallback_name=fallback_name.strip() or normalized_symbol,
        pit_cutoff=current.isoformat(),
        generator_revision=_GENERATOR_REVISION,
    )
    sector_taxonomy = _load_cached_sector_taxonomy(settings)
    benchmark_label, benchmark_closes = _benchmark_for_symbol(
        settings, sector_taxonomy, normalized_symbol
    )
    effective_short_provider = (
        _kr_short_provider(settings, current.astimezone(_KST).strftime("%Y%m%d"))
        if short_provider is _AUTO_SHORT_PROVIDER
        else short_provider
    )
    # 과거 세션 1분봉의 canonical lake(분봉 백필이 채운 ``bars/market=KR/tf=M1``) — 데이터 루트
    # (``<data>/observe`` 의 부모, analysis_requests 의 data_root 와 같은 규약) 아래. 없으면 전부 KIS.
    lake_root = observe_dir.parent / "lake" / "canonical"
    analysis = produce_kr_company_analysis(
        request,
        company_store=CompanyAnalysisStore(observe_dir),
        chart_store=chart_store,
        quote_client=quote_client,
        dart_get_json=dart_get_json,
        dart_get_bytes=dart_get_bytes,
        dart_api_key=dart_api_key,
        corp_code=corp_code,
        cache_dir=cache_dir,
        now=current,
        market_loader=pinned_market_loader,
        naver_client_id=settings.get("NAVER_CLIENT_ID") or None,
        naver_client_secret=settings.get("NAVER_CLIENT_SECRET") or None,
        fnspace_api_key=settings.get("FNSPACE_API_KEY") or None,
        sector_taxonomy=sector_taxonomy,
        value_snapshot=_load_cached_value_snapshot(settings),
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
        pinned_market_cap=(
            (
                candidate_pin.market_cap_krw,
                f"candidate_market_cap:{candidate_pin.candidate_id}:{candidate_pin.bar_revision}",
            )
            if candidate_pin is not None and candidate_pin.market_cap_krw is not None
            else None
        ),
        pinned_supply=(candidate_pin.supply_snapshot if candidate_pin is not None else None),
        short_provider=effective_short_provider,
        lake_root=lake_root if lake_root.is_dir() else None,
    )
    snapshot = (
        export_surface_snapshot(
            settings,
            now=current,
            allow_network_enrichment=False,
        )
        if project_surface
        else surface_snapshot_path(observe_dir)
    )
    discovery_receipt: dict[str, object] | None = None
    consensus_evidence = next(
        (section for section in analysis.evidence.sections if section.section == "consensus"), None
    )
    kis_empty = consensus_evidence is not None and (
        consensus_evidence.health is EvidenceHealth.EMPTY
        or "FnGuide FnSpace" in consensus_evidence.source
    )
    if kis_empty and report_discovery_fn is not None:
        try:
            outcomes = report_discovery_fn(normalized_symbol, analysis.identity.name)
            discovery_receipt = {
                "status": "SUCCEEDED",
                "found": len(outcomes),
                "registered": sum(item.status == "REGISTERED" for item in outcomes),
                "duplicates": sum(item.status == "DUPLICATE" for item in outcomes),
            }
        except Exception as exc:
            # PDF 발견은 별도 advisory 축이다. 장애가 이미 영속된 공식 분석을 실패로 뒤집지 않는다.
            discovery_receipt = {"status": "FAILED", "reason": type(exc).__name__}
    section_health = {
        section.section: section.health.value for section in analysis.evidence.sections
    }
    receipt = {
        "schema_version": "stock_analysis_receipt.v1",
        "status": "SUCCEEDED",
        "symbol": normalized_symbol,
        "corp_code": corp_code,
        # 우선주: 공시·재무를 읽은 발행사 보통주(그 외 None).
        "filings_issuer": filings_issuer,
        "analysis_id": analysis.analysis_id,
        "analysis_revision": analysis.revision,
        "evidence_set_id": analysis.evidence.evidence_set_id,
        "pit_cutoff": analysis.pit_cutoff,
        "section_health": section_health,
        "missing_capabilities": list(analysis.missing_capabilities),
        "surface_snapshot": str(snapshot),
        "order_calls": 0,
    }
    if discovery_receipt is not None:
        receipt["broker_report_discovery"] = discovery_receipt
    return receipt


def analyze_us_once(
    settings: Settings | _SettingsOverlay,
    *,
    symbol: str,
    fallback_name: str,
    quote_client: Any,
    now: datetime | None = None,
    project_surface: bool = True,
) -> dict[str, object]:
    """SU-1 미장 1종목 분석 — 계정 없는 KIS 해외 시세 + 무키 NASDAQ 캐시. 주문 경로 무접촉."""
    normalized_symbol = _symbol(symbol, "US")
    current = (now or datetime.now(UTC)).astimezone(UTC)
    _require_accountless_quote_client(quote_client)
    observe_dir = resolve_observe_dir(settings)
    # 한 번 제출된 SEC filing 문서(본문·첨부·인덱스·Form 4·13D/G)는 불변 — 영구 캐시에서 먼저 찾는다
    # (재분석·다른 종목·공시 해석 작업이 같은 파일을 공유).
    configure_document_cache(observe_dir / SEC_DOCUMENT_CACHE_FILENAME)
    request = CompanyAnalysisRequest(
        symbol=normalized_symbol,
        market="US",
        fallback_name=fallback_name.strip() or normalized_symbol,
        pit_cutoff=current.isoformat(),
        generator_revision=_GENERATOR_REVISION,
    )
    # SEC EDGAR 정본 재무(SU-3) — 무키·UA 필수·read-only. CIK 맵은 state 캐시(일 1회)에서 읽는다.
    sec_client = SecEdgarClient(
        cik_map_path=us_cik_map_cache_path(resolve_state_dir(settings)), now=current,
    )
    # SU-4b 미국식 수급 — 둘 다 공개 read-only 원천이며 계정·주문 능력이 없다. FINRA는
    # 반월 short interest + 일별 RegSHO, SEC Form 4는 공개시장 P/S 내부자 거래만 정규화한다.
    finra_client = FinraShortClient()
    submissions_client = SecSubmissionsClient()
    form4_client = SecForm4Client(submissions_client=submissions_client)
    schedule13_client = SecSchedule13Client(submissions_client=submissions_client)
    sec_filing_client = SecCompanyFilingClient(submissions_client)
    # 13F·FTD = Rust 생산자(stock-filings sec-13f · sec-ftd)의 분석 lake — 옛 수동 SQLite 색인(08-13·09-16 고정) 아님.
    sec13f_client = Sec13FCacheClient(analysis_lake_dir(observe_dir))
    sec_ftd_client = SecFtdCacheClient(analysis_lake_dir(observe_dir))
    # 등록 펀드 보유 = Rust N-PORT 생산자의 lake(nport_contributions.v1) — 옛 수동 SQLite 색인(2026q2 고정) 아님.
    sec_nport_client = NportHoldersClient(
        observe_dir.parent / "lake" / "canonical", analysis_lake_dir(observe_dir),
    )
    official_sector_client = OfficialSectorDataClient()
    # Finnhub 무료 티어(SU-2) — 뉴스·사업(프로필)·컨센서스(의견 집계) + SEC 부재 시 재무/PBR 폴백.
    # 키 부재 = None(fail-soft, 그 축들은 사유 있는 UNSUPPORTED). httpx INFO 는 모듈 상단에서 음소거해
    # query 토큰이 로그에 남지 않는다(finnhub_client 는 token 을 query 로 보냄).
    finnhub_api_key = (settings.get("FINNHUB_API_KEY") or "").strip()
    finnhub_client = FinnhubClient(finnhub_api_key) if finnhub_api_key else None
    _refresh_us_benchmark_history(settings, quote_client, now=current)
    benchmark_label, benchmark_closes = _benchmark_for_symbol(
        settings, None, normalized_symbol, market="US"
    )
    analysis = produce_us_company_analysis(
        request,
        company_store=CompanyAnalysisStore(observe_dir),
        chart_store=ChartSeriesStore(observe_dir),
        quote_client=quote_client,
        sec_client=sec_client,
        finnhub_client=finnhub_client,
        finra_client=finra_client,
        form4_client=form4_client,
        schedule13_client=schedule13_client,
        sec13f_client=sec13f_client,
        sec_filing_client=sec_filing_client,
        sec_submissions_client=submissions_client,
        sec_ftd_client=sec_ftd_client,
        sec_nport_client=sec_nport_client,
        official_sector_client=official_sector_client,
        now=current,
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
        **_us_profile(settings, normalized_symbol, now=current),
    )
    snapshot = (
        export_surface_snapshot(settings, now=current, allow_network_enrichment=False)
        if project_surface
        else surface_snapshot_path(observe_dir)
    )
    return {
        "schema_version": "stock_analysis_receipt.v1",
        "status": "SUCCEEDED",
        "market": "US",
        "symbol": normalized_symbol,
        "analysis_id": analysis.analysis_id,
        "analysis_revision": analysis.revision,
        "evidence_set_id": analysis.evidence.evidence_set_id,
        "pit_cutoff": analysis.pit_cutoff,
        "section_health": {
            section.section: section.health.value for section in analysis.evidence.sections
        },
        "missing_capabilities": list(analysis.missing_capabilities),
        "surface_snapshot": str(snapshot),
        "order_calls": 0,
    }


def run_job_once(
    settings: Settings | _SettingsOverlay,
    *,
    request_id: str,
    quote_client: Any | None,
    dart_get_bytes: Any,
    dart_get_json: Any,
    now: datetime | None = None,
    report_discovery_fn: Any | None = None,
    project: bool = True,
) -> AnalyzeSymbolJob:
    """Consume one durable job and close its receipt around the same one-shot producer.

    ``project=False`` closes the receipt without rebuilding the Surface after the job — for a
    batch caller (``scripts/ops/data_jobs/company_analysis.py``) whose periodic surface refresh
    publishes the job states once instead of once per job.
    """
    current = (now or datetime.now(UTC)).astimezone(UTC)
    store = AnalyzeSymbolJobStore(resolve_state_dir(settings))
    job = store.load(request_id)
    if job is None:
        raise LookupError(f"analyze-symbol job not found: {request_id}")
    if job.status is AnalyzeSymbolJobStatus.SUCCEEDED:
        return job
    if job.status is AnalyzeSymbolJobStatus.FAILED:
        raise RuntimeError(f"analyze-symbol job is terminal FAILED: {request_id}")
    store.start(request_id, started_at=current.isoformat())
    # Premarket auto-analysis arrives in batches of hundreds.  Rebuilding the whole Surface after
    # each one serializes the queue behind the cross-process snapshot writer lock, so those jobs
    # only close their durable receipt; the shadow evaluator reads CompanyAnalysisStore directly
    # and the worker/runner periodic export publishes the job state.  Desk requests still project
    # immediately because the Desk poll waits for this job's status/analysis_id in the snapshot.
    project_now = project and job.actor != SHADOW_PREMARKET_ACTOR
    try:
        # 시장별 producer 라우팅 — 계약·저장소·표면은 같고 loader 조합만 다르다(SU-1).
        if job.market == "US":
            receipt = analyze_us_once(
                settings,
                symbol=job.symbol,
                fallback_name=job.fallback_name,
                quote_client=quote_client,
                now=current,
                project_surface=False,
            )
        else:
            receipt = analyze_once(
                settings,
                symbol=job.symbol,
                fallback_name=job.fallback_name,
                quote_client=quote_client,
                dart_get_bytes=dart_get_bytes,
                dart_get_json=dart_get_json,
                now=current,
                candidate_pin=job.candidate_pin,
                project_surface=False,
                report_discovery_fn=report_discovery_fn,
            )
    except Exception as exc:
        store.fail(
            request_id,
            completed_at=datetime.now(UTC).isoformat(),
            # Only our own preferred-share reason carries its message: a provider error's text can
            # hold a request URL with its key, so the others keep the type name alone.
            detail=(
                f"ANALYSIS_FAILED: {type(exc).__name__}; {exc}"
                if isinstance(exc, PreferredShareNotAnalyzed)
                else f"ANALYSIS_FAILED: {type(exc).__name__}; "
                "analysis generation or persistence stopped before completion"
            ),
        )
        if not project_now:
            raise
        try:
            export_surface_snapshot(
                settings,
                now=current,
                allow_network_enrichment=False,
            )
        except Exception as refresh_exc:
            print(
                f"analysis failure receipt saved, but surface refresh failed: "
                f"{type(refresh_exc).__name__}",
                file=sys.stderr,
            )
        raise
    succeeded = store.succeed(
        request_id,
        completed_at=datetime.now(UTC).isoformat(),
        analysis_id=str(receipt["analysis_id"]),
        analysis_revision=str(receipt["analysis_revision"]),
        evidence_set_id=str(receipt["evidence_set_id"]),
        surface_snapshot=str(receipt["surface_snapshot"]),
    )
    if not project_now:
        return succeeded
    # Project exactly once, after the durable terminal receipt.  Projection is a view refresh,
    # not an analysis provider: a transient writer/disk failure must not rewrite a successfully
    # persisted CompanyAnalysis as a failed analysis job.  The worker's periodic refresh retries
    # this projection from durable stores.
    try:
        export_surface_snapshot(
            settings,
            now=current,
            allow_network_enrichment=False,
        )
    except Exception as refresh_exc:
        print(
            f"analysis receipt SUCCEEDED, but surface projection failed: "
            f"{type(refresh_exc).__name__}",
            file=sys.stderr,
        )
    return succeeded


def _job_requires_quote_client(job: AnalyzeSymbolJob) -> bool:
    """A candidate-pinned or terminal job must not authenticate to KIS."""
    if job.status in {AnalyzeSymbolJobStatus.SUCCEEDED, AnalyzeSymbolJobStatus.FAILED}:
        return False
    return job.candidate_pin is None


def _naver_report_discovery(settings: Settings | _SettingsOverlay):
    client_id = settings.get("NAVER_CLIENT_ID") or ""
    client_secret = settings.get("NAVER_CLIENT_SECRET") or ""
    if not client_id or not client_secret:
        return None

    def discover(symbol: str, company_name: str):
        return discover_and_intake_naver_reports(
            symbol,
            company_name,
            client_id=client_id,
            client_secret=client_secret,
            inbox_dir=resolve_inbox_dir(settings),
            observe_dir=resolve_observe_dir(settings),
            master_names={symbol: company_name},
        )

    return discover


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="DART + account-less KIS one-symbol STOCK DESK analysis (KR or US)"
    )
    parser.add_argument("--env-file", default="env/trade.env")
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument("--symbol")
    target.add_argument("--request-id")
    target.add_argument(
        "--next-pending",
        action="store_true",
        help="consume the oldest pending Desk ANALYZE_SYMBOL job once",
    )
    parser.add_argument("--name", default="")
    parser.add_argument(
        "--market",
        default="KR",
        choices=["KR", "US"],
        help="market of --symbol (job runs use the market stored on the job)",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        help="isolate state/ledger/observe/learning artifacts under this directory",
    )
    args = parser.parse_args(argv)

    if args.output_dir and not args.symbol:
        parser.error("--output-dir is only valid with direct --symbol analysis")
    market = args.market
    symbol = _symbol(args.symbol, market) if args.symbol else None
    settings = load_env(args.env_file)
    TraderEnvGuard.check(settings)
    analysis_settings = (
        _isolated_settings(settings, args.output_dir) if args.output_dir else settings
    )
    report_discovery = _naver_report_discovery(analysis_settings)
    request_id = args.request_id
    selected_job: AnalyzeSymbolJob | None = None
    if args.next_pending:
        pending = AnalyzeSymbolJobStore(resolve_state_dir(settings)).pending()
        if not pending:
            print(json.dumps({
                "schema_version": "stock_analysis_worker.v1",
                "status": "EMPTY",
                "detail": "no pending ANALYZE_SYMBOL jobs",
                "order_calls": 0,
            }, ensure_ascii=False, sort_keys=True))
            return 0
        selected_job = min(pending, key=lambda item: (item.requested_at, item.request_id))
        request_id = selected_job.request_id
    elif request_id is not None:
        selected_job = AnalyzeSymbolJobStore(resolve_state_dir(settings)).load(request_id)

    quote_required = symbol is not None or (
        selected_job is not None and _job_requires_quote_client(selected_job)
    )
    if quote_required and from_trader_quote_settings(settings) is None:
        raise RuntimeError(
            "KIS_QUOTE_* split is required; main account credential fallback refused"
        )

    with httpx.Client(timeout=30.0) as http:
        def get_bytes(url: str, params: dict[str, str]) -> bytes:
            response = http.get(url, params=params)
            response.raise_for_status()
            return response.content

        def get_json(url: str, params: dict[str, str]) -> dict[str, Any]:
            response = http.get(url, params=params)
            response.raise_for_status()
            payload = response.json()
            if not isinstance(payload, dict):
                raise RuntimeError("OpenDART response is not an object")
            return payload

        # 실행할 시장 = job 이 있으면 job 에 각인된 것(요청자가 고른 시장이 권위), 없으면 --market.
        effective_market = selected_job.market if selected_job is not None else market
        # 자격증명 해석은 두 빌더가 같다(KIS_QUOTE_* split → 계정 없는 read-only). 빌더를 시장별로
        # 나눠 부르는 이유는 소유 계층을 코드에 남기기 위함이다 — 해외 전용 페이싱·토큰 규칙이
        # 생기면 US 경로만 그 빌더를 따라간다.
        build_client = (
            build_us_quote_client if effective_market == "US" else build_quote_client
        )
        quote_client = (
            build_client(settings, http=http, probe_auth=True) if quote_required else None
        )
        if request_id is not None:
            result: object = run_job_once(
                settings,
                request_id=request_id,
                quote_client=quote_client,
                dart_get_bytes=get_bytes,
                dart_get_json=get_json,
                report_discovery_fn=report_discovery,
            ).to_dict()
        elif effective_market == "US":
            assert symbol is not None
            result = analyze_us_once(
                analysis_settings,
                symbol=symbol,
                fallback_name=args.name or symbol,
                quote_client=quote_client,
            )
        else:
            assert symbol is not None
            result = analyze_once(
                analysis_settings,
                symbol=symbol,
                fallback_name=args.name or symbol,
                quote_client=quote_client,
                dart_get_bytes=get_bytes,
                dart_get_json=get_json,
                report_discovery_fn=report_discovery,
            )
    print(json.dumps(result, ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())


__all__ = ["analyze_once", "analyze_us_once", "main", "run_job_once"]
