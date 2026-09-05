"""KrxMarketBreadthProvider — live data source for market breadth (V2 breadth_engine port).

Wires the PURE breadth math in :mod:`trade.observe.market_context.market_breadth`
(``compute_market_breadth``) to a live KRX data source. Computes ONE MarketBreadthSnapshot per
scan over the WHOLE-market completed-session snapshot — the MarketBreadthProvider seam in
``signal_enrichment`` (``get_market_breadth``, no symbol arg). scan_orchestrator reads it ONCE per
scan and logs it as scan-level CONTEXT (it is NOT a per-candidate engine_vote).

Data-sourcing decisions:

- **whole market, not the tradeable subset**: breadth measures the ENTIRE tape (advance/decline
  across all names, top-N cap concentration), so it self-sources the full per-ticker snapshot via
  ``krx_ohlcv.fetch_ohlcv_by_ticker`` (one call per submarket → open/close/market_cap for every
  listed name) rather than the cap-filtered scanner universe. This is the correct breadth scope
  (a narrow rally is precisely "the index rises while most of the ~2700 names fall"). Since DK-18
  S8-b that snapshot is KRX Open API first, local archive second — no KRX login, no pykrx.
- **source provenance is reported, not hidden**: ``MarketBreadthSnapshot.health`` is a 4-value
  regime enum (STRONG/NORMAL/WEAK/DETERIORATING) consumed as a label, so the data source must NOT
  be smuggled into it. Instead the provider exposes ``source_provenance`` (per-submarket source +
  archive as-of + stale flag) and logs it with the built snapshot, so a scan that ran on a stale
  EOD archive is visibly different from one that ran on the live API.
- **look-ahead gate**: anchored to ``latest_completed_date`` (a COMPLETED session). The snapshot is
  the latest completed session's open/close — no forming bar.
- **fail-soft**: a fetch raising / empty for any submarket → snapshot None (breadth tag omitted for
  the whole scan, honest — never a fabricated regime). Sub-min-members → None (market_breadth).
  A confirmed non-trading day also yields an empty snapshot → None; that is correct (there is no
  tape to measure) and it stays distinguishable in the provenance (``NON_TRADING_DAY``).
- **lazy build-once**: computed on the FIRST lookup and cached for the provider's lifetime (one
  scan run). Self-sourcing like ``build_sector_rs_provider``.

Role boundary: this module only produces the snapshot. It has ZERO ranking weight and
is NOT a per-candidate tag — a market-wide regime would otherwise be auto-promoted by the per-tag
verdict/improvement loop as a per-stock selection edge (it's market TIMING, day-clustered). So
scan_orchestrator consumes it ONCE per scan and logs ``snapshot.health`` as scan-level CONTEXT only.

Pure-ish: depends only on engine/shared/ + scanner siblings + the injected fetch callable. No network at
import; the fetch accepts an injected function so unit tests run with no I/O. The live default
fetcher needs no session — only the Open API key configured once at boot
(``krx_ohlcv.configure_daily_source``), and it degrades to the local archive without one.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass

from trade.observe.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    MarketBreadthSnapshot,
    compute_market_breadth,
)
from trade.observe.providers.krx_ohlcv import (
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_by_ticker_with_source,
)
from trade.shared.contracts.candidate_schema import GradeMeasurementContract
from trade.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from trade.shared.quant.breadth_internals import (
    BreadthInternalsAccumulator,
    BreadthInternalsParams,
    BreadthInternalsSnapshot,
)
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

# candidate-schema market → 하위시장 (다른 provider와 동형).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# Snapshot fetch callable: (date_yyyymmdd, submarket) -> {ticker: OhlcvSnapshotRow}.
SnapshotFetch = Callable[[str, str], dict[str, OhlcvSnapshotRow]]


@dataclass(frozen=True)
class BreadthSourceProvenance:
    """이 breadth 스냅샷이 어떤 소스에서 나왔는지 — health(4값 enum)를 오염시키지 않는 별도 축.

    ``sources`` = 하위시장별 출처(``KRX_OPENAPI``/``LOCAL_ARCHIVE``/``NON_TRADING_DAY``/``INJECTED``/
    ``LOCAL_CACHE``). ``LOCAL_CACHE`` = W6-e 스캔-비의존 경로가 per-date 전시장 OHLCV 캐시
    (``MarketOhlcvCache``)만으로 만든 스냅샷이다(네트워크 0 — 신규 fetch 를 하지 않는다).
    ``asof`` = 소스가 보고한 as-of 중 **가장 오래된** 것. Open API 분기는 요청 날짜 자체이고,
    **아카이브 분기는 아카이브 수집 커버리지의 끝**이다(요청 날짜가 아니다 — 그 행들은 요청 날짜의
    행이고, 이 값은 '이 소스가 어디까지 수집돼 있나'라는 신선도 축이다).
    ``stale`` = 하나라도 라이브 1차가 아니면 True(운영 화면·로그가 '어제 데이터로 판정했다'를 볼 수 있게).
    ``blank_reason`` = 스냅샷을 못 만든 사유(None = 정상). breadth 가 omit 됐을 때 **왜** 가 남는다.
    """

    sources: tuple[str, ...]
    asof: str | None
    stale: bool
    blank_reason: str | None = None


def _submarkets(market: str) -> tuple[str, ...]:
    subs = _MARKET_MAP.get(market)
    if subs is None:
        raise ValueError(
            f"KrxMarketBreadthProvider: unsupported market {market!r} "
            f"(supported: {sorted(_MARKET_MAP)})"
        )
    return subs


class KrxMarketBreadthProvider:
    """Market-wide breadth regime, computed ONCE per scan (scan-level context, no symbol arg).

    Implements MarketBreadthProvider (``get_market_breadth``). Builds the snapshot lazily on the
    first call from the whole-market completed-session OHLC + market-cap, then caches it. A fetch
    failure / sub-min-members → None (breadth omitted, honest).
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        params: MarketBreadthParams | None = None,
        market: str = "KR",
        snapshot_fetch: SnapshotFetch | None = None,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor)."""
        if not (isinstance(latest_completed_date, str) and len(latest_completed_date) == 8
                and latest_completed_date.isdigit()):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        self._latest = latest_completed_date
        self._params = params or MarketBreadthParams()
        self._submarkets = _submarkets(market)
        self._snapshot_fetch: SnapshotFetch = (
            snapshot_fetch if snapshot_fetch is not None else fetch_ohlcv_by_ticker
        )
        self._injected_fetch = snapshot_fetch is not None
        self._snapshot: MarketBreadthSnapshot | None = None
        self._provenance: BreadthSourceProvenance | None = None
        self._built = False

    def get_market_breadth(self) -> MarketBreadthSnapshot | None:
        if not self._built:
            self._snapshot = self._build()
            self._built = True
        return self._snapshot

    @property
    def source_provenance(self) -> BreadthSourceProvenance | None:
        """마지막 build 의 소스 출처. **build 전에만** None(build 후에는 실패해도 계보가 남는다).

        소비자(스캔 로그·소스 헬스 카드·후보 파일 evidence)가 "라이브 API 로 판정했나, 어제
        아카이브로 판정했나, 아예 못 만들었나"를 구분할 수 있게 하는 유일한 축이다 —
        ``MarketBreadthSnapshot.health`` 는 regime 라벨이라 여기에 출처를 섞으면 그 enum 을
        소비하는 쪽이 전부 깨진다.
        """
        return self._provenance

    def source_evidence(self) -> SourceEvidence:
        """후보 파일 ``scan_run_evidence.providers`` 로 나가는 breadth 계보(옵트인 seam).

        ``_collect_provider_evidence``(scan_orchestrator)가 이 이름의 메서드를 노출한 provider 만
        모은다 — RS/factor/bar provider 와 같은 계약이다. build 전이면 EMPTY(아직 안 읽음),
        stale 소스면 STALE, 못 만들었으면 BROKEN 이고 사유가 ``blank_reason`` 에 그대로 실린다.
        """
        prov = self._provenance
        if prov is None:
            health = EvidenceHealth.EMPTY
            reason = "breadth not built in this scan"
        elif prov.blank_reason is not None:
            health = EvidenceHealth.BROKEN
            reason = prov.blank_reason
        elif prov.stale:
            health = EvidenceHealth.STALE
            reason = f"non-live source ({'+'.join(prov.sources)})"
        else:
            health = EvidenceHealth.LIVE
            reason = None
        return SourceEvidence(
            source="market_breadth",
            revision=f"breadth:{'+'.join(prov.sources) if prov else 'unbuilt'}@{self._latest}",
            # 계약상 as_of 는 타임스탬프인데 이 축이 아는 사실은 **완료 세션 날짜**뿐이다 —
            # 없는 시각을 지어내지 않고 그 날짜의 KST 자정으로 정규화한다(정확한 값은 revision).
            as_of=(
                f"{self._latest[:4]}-{self._latest[4:6]}-{self._latest[6:8]}T00:00:00+09:00"
            ),
            health=health,
            coverage=1.0 if health is EvidenceHealth.LIVE else 0.0,
            blank_reason=reason,
            error_code=(
                prov.blank_reason.split(":")[0]
                if prov is not None and prov.blank_reason is not None
                else None
            ),
        )

    def _build(self) -> MarketBreadthSnapshot | None:
        """Whole-market completed snapshot → MarketBreadthSnapshot. Fetch failure / any-submarket-empty → None.

        ``_provenance`` 는 **모든 반환 경로 전에** 확정한다(S8-e·quant S2): 구 구현은 할당이
        마지막 성공 경로에만 있어서, 휴장(``NON_TRADING_DAY``)·부분시장 결손처럼 **omit 사유를
        가장 알고 싶은 경우에 계보가 항상 None** 이었다(도달 불가 분기).
        """
        rows: dict[str, OhlcvSnapshotRow] = {}
        sources: list[str] = []
        asofs: list[str] = []
        stale = False

        def _seal(reason: str | None) -> None:
            self._provenance = BreadthSourceProvenance(
                sources=tuple(sources),
                asof=min(asofs) if asofs else None,
                stale=stale,
                blank_reason=reason,
            )

        for sub in self._submarkets:
            try:
                if self._injected_fetch:
                    sub_rows = self._snapshot_fetch(self._latest, sub)
                    sources.append("INJECTED")
                else:
                    fetched = fetch_ohlcv_by_ticker_with_source(self._latest, sub)
                    sub_rows = fetched.rows
                    sources.append(fetched.source)
                    stale = stale or fetched.stale
                    if fetched.asof:
                        asofs.append(fetched.asof)
            except Exception as exc:
                _seal(f"SNAPSHOT_FETCH_FAILED:{sub}:{type(exc).__name__}")
                log.warning(
                    "market_breadth: snapshot fetch failed for %s@%s: %s — breadth tag omitted",
                    sub, self._latest, exc,
                )
                return None
            # 부분시장 결손 가드: 한 submarket이라도 빈 응답이면 None(KOSPI-only breadth가 KR-wide로 둔갑 방지).
            # 확인된 휴장(NON_TRADING_DAY)도 여기로 온다 — 계보가 그 사유를 들고 나간다.
            if not sub_rows:
                _seal(f"EMPTY_SNAPSHOT:{sub}:{sources[-1]}")
                log.warning(
                    "market_breadth: empty snapshot for submarket %s@%s (source=%s) "
                    "— breadth tag omitted",
                    sub, self._latest, sources[-1],
                )
                return None
            rows.update(sub_rows)
        _seal(None)

        members = [
            BreadthMember(
                symbol=ticker,
                open=row.open,
                close=row.close,
                market_cap_krw=row.market_cap_krw,
            )
            for ticker, row in rows.items()
        ]
        snapshot = compute_market_breadth(members, self._params)
        if snapshot is None:
            _seal(f"SUB_MIN_MEMBERS:{len(members)}")
            log.warning(
                "market_breadth: too few usable members for %s — breadth tag omitted", self._latest
            )
            return None
        log.info(
            "market_breadth_built",
            extra={
                "latest_completed": self._latest,
                "members": snapshot.member_count,
                "ad_ratio": snapshot.advance_decline_ratio,
                "concentration_pct": snapshot.top_n_concentration_pct,
                "health": snapshot.health,
                # 소스 출처는 health 와 **분리된 필드**로 남긴다(라벨 오염 금지·§3-O 조용한 폴백 방지).
                "source": "+".join(self._provenance.sources) if self._provenance else None,
                "source_asof": self._provenance.asof if self._provenance else None,
                "source_stale": self._provenance.stale if self._provenance else None,
            },
        )
        return snapshot


# ── W6-e 캐시-백드 breadth + 시장 내부지표 (스캔 비의존·네트워크 0) ────────────────────────
# 위 :class:`KrxMarketBreadthProvider` 는 스캔 안에서만 산다 — anchor 스냅샷을 **새로 fetch** 하기
# 때문이다. 그래서 스캔이 안 돌면(러너 정지·야간) ``market_context_fallback`` 은 breadth 축을 통째로
# 비운 채(``breadth_state``/``advance_decline_ratio``/``above_ma200_pct`` = null) 굳었다: 계산할
# 데이터는 디스크에 있는데 아무도 계산을 안 시킨 SH-8.9 와 같은 병이다.
#
# **계산은 이 모듈이 소유하지 않는다**: 이력 축(이평 상회 비율·52주 신고/신저·평활 A/D)의 산식 SSOT 는
# KR/US 공용 커널 :mod:`trade.shared.quant.breadth_internals` 이고, 하루 스냅샷 축(4값 health 라벨·
# 상위 N 집중도)의 SSOT 는 계속 :func:`compute_market_breadth` 다. 이 함수는 **두 SSOT 에 로컬 재료를
# 먹이는 어댑터**이며, 미장 자매(``us_trade.observe.providers.us_breadth_provider.UsBreadthProvider``)와
# 같은 규약이다(스캔당 1회 · 실패는 사유를 든 None · 출처는 라벨에 안 섞음).
#
# 재료는 둘 다 이미 디스크에 있다(신규 콜 0):
#   * 봉 = per-date 전시장 OHLCV 캐시(``MarketOhlcvCache.history_fetch`` — 판독 전용 진입점)
#   * 보드(KOSPI/KOSDAQ) 소속·시총 = ``kis_value_master.json``(``krx_universe`` 와 같은 소스)
# 캐시 파일에는 보드 표시가 없다(KR 파일은 두 시장을 티커로 병합). 멤버십이 없으면 보드를 추측하지
# 않고 사유를 남긴다(원칙 A).

#: 내부지표 창 기본값 — 52주(252 세션) + anchor 1 세션.
BREADTH_INTERNALS_LOOKBACK_SESSIONS = 253

BREADTH_CACHE_EMPTY_WINDOW = "CACHE_WINDOW_EMPTY"
BREADTH_CACHE_MEMBERSHIP_UNAVAILABLE = "MEMBERSHIP_UNAVAILABLE"
BREADTH_CACHE_NO_ANCHOR_BARS = "NO_ANCHOR_BARS"
BREADTH_CACHE_SOURCE = "LOCAL_CACHE"

# 결과를 보기 전에 고정한 DAY_LEVEL 판정 계약 — 미장 자매
# (``us_breadth_provider.US_BREADTH_MEASUREMENT_CONTRACT``)와 **필드값이 같다**. 한 객체를 공유하지
# 않는 이유는 계층 경계다: ``trade.observe`` 는 ``us_trade`` 를 import 하지 않는다(단방향). 두 시장이
# 각자 자기 계약 인스턴스를 소유하는 것은 ``candidate_grade_forward`` 가 시장별로 동결 계약을 읽는
# 규약과 같다. 값이 갈리면 ``tests/unit/test_krx_breadth_provider.py`` 의 파리티 락이 잡는다.
KR_BREADTH_MEASUREMENT_CONTRACT = GradeMeasurementContract(
    metric="spearman_ic_vs_forward_market_return",
    horizon_days=1,
    basis="NEXT_OPEN_TO_CLOSE",
    observation_unit="DAY",
    min_observations=250,
    min_abs_t=2.0,
)


def kr_corporate_action_jump(series) -> bool:
    """``(YYYYMMDD, 종가)`` 창에 KR 일일제한(±30%)으로 설명 불가한 인접 점프가 있나.

    커널이 요구하는 ``CaJump`` 시그니처(미장 ``has_corporate_action_jump`` 와 동형)에 맞춘
    KR 어댑터다. **임계 사본을 만들지 않는다** — 비율 상수는
    :mod:`trade.observe.providers.krx_ohlcv_cache` 가 소유하고 여기서는 그 값을 읽어 쓴다
    (그 모듈의 ``_has_corporate_action_gap`` 은 ``DailyBar`` 시퀀스를 받아 시그니처가 다르다).
    """
    from trade.observe.providers.krx_ohlcv_cache import (
        _KR_DAILY_LIMIT_DOWN_RATIO,
        _KR_DAILY_LIMIT_UP_RATIO,
    )

    previous: float | None = None
    for _date, close in series:
        if close <= 0:
            previous = None
            continue
        if previous is not None:
            ratio = close / previous
            if ratio > _KR_DAILY_LIMIT_UP_RATIO or ratio < _KR_DAILY_LIMIT_DOWN_RATIO:
                return True
        previous = close
    return False


@dataclass(frozen=True)
class CachedBreadthBuild:
    """캐시 한 번 순회의 산출 — KR 통합 스냅샷 + 보드별 내부지표 + 쏠림 + 계보."""

    requested_anchor: str
    effective_anchor: str       # 캐시에 실제로 있는 최신 완료 세션(요청과 다르면 stale)
    window_sessions: int
    snapshot: MarketBreadthSnapshot | None
    internals: dict[str, BreadthInternalsSnapshot]
    concentration_hhi: dict[str, float | None]   # 보드별 시총 HHI(1/HHI = 유효 종목수)
    provenance: BreadthSourceProvenance
    symbols_scanned: int
    symbols_with_anchor_bar: int


def _cache_cap(cache, anchor: str, code: str, value_row) -> float:
    """그 세션 공식 시총(1차) → 밸류 마스터 시총(2차) → NaN. ``krx_universe`` 와 같은 우선순위."""
    import math as _math

    _turnover, cap = cache.official_values(anchor, code)
    if isinstance(cap, float) and _math.isfinite(cap) and cap > 0:
        return cap
    cap_100m = getattr(value_row, "market_cap_100m", None)
    if isinstance(cap_100m, int) and not isinstance(cap_100m, bool) and cap_100m > 0:
        return float(cap_100m) * 1e8  # 억원 → 원
    return _math.nan


def _hhi(caps) -> float | None:
    """시총 허핀달 지수 = sum(share^2). 쓸 수 있는 시총이 없으면 None(0.0 = '완전 분산' 위조 금지)."""
    import math as _math

    usable = [float(c) for c in caps if isinstance(c, float) and _math.isfinite(c) and c > 0]
    total = sum(usable)
    if not usable or total <= 0:
        return None
    return round(sum((cap / total) ** 2 for cap in usable), 6)


def build_breadth_from_cache(
    requested_anchor: str,
    *,
    state_dir=None,
    cache=None,
    params: MarketBreadthParams | None = None,
    internals_params: BreadthInternalsParams | None = None,
    lookback_sessions: int | None = None,
    boards: tuple[str, ...] = ("KOSPI", "KOSDAQ"),
) -> CachedBreadthBuild:
    """per-date 전시장 캐시(+ 밸류 마스터 멤버십) → breadth 스냅샷 + 보드별 내부지표. 네트워크 0.

    실패는 예외가 아니라 ``provenance.blank_reason`` 이다(데몬 fail-soft 계약) — 스냅샷/내부지표가
    비어도 **왜** 비었는지가 항상 남는다. 요청 anchor 가 캐시에 아직 없으면 캐시의 최신 완료 세션을
    쓰고 ``stale=True`` 로 각인한다(어제 데이터로 판정했다는 사실을 숨기지 않는다).

    심볼은 한 번에 하나씩 커널 누산기에 접어 넣는다 — 전 유니버스 x 253 세션을 동시에 들면
    ``DailyBar`` 가 수십만 개가 된다(미장 자매의 청크 판독과 같은 이유).
    """
    from trade.observe.providers.kis_sector_master import load_value_master_cache
    from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache
    from trade.shared.paths import kis_value_master_cache_path, market_ohlcv_cache_dir

    ip = internals_params or BreadthInternalsParams()
    lookback = lookback_sessions or max(
        BREADTH_INTERNALS_LOOKBACK_SESSIONS, ip.required_sessions
    )
    if cache is None:
        cache = MarketOhlcvCache(market_ohlcv_cache_dir(state_dir), ("KR",), prefix="KR")

    def _blank(reason: str, effective: str, window: int) -> CachedBreadthBuild:
        return CachedBreadthBuild(
            requested_anchor=requested_anchor,
            effective_anchor=effective,
            window_sessions=window,
            snapshot=None,
            internals={},
            concentration_hhi={},
            provenance=BreadthSourceProvenance(
                sources=(BREADTH_CACHE_SOURCE,),
                asof=effective or None,
                stale=effective != requested_anchor,
                blank_reason=reason,
            ),
            symbols_scanned=0,
            symbols_with_anchor_bar=0,
        )

    window = cache.load_cached_trading_days(end_date=requested_anchor, limit=max(2, lookback))
    if len(window) < 2:
        log.warning(
            "breadth_cache: 캐시 창이 %d 세션(최소 2) — breadth·내부지표 omit(anchor=%s)",
            len(window), requested_anchor,
        )
        return _blank(
            f"{BREADTH_CACHE_EMPTY_WINDOW}:{requested_anchor}:{len(window)}",
            window[-1] if window else "",
            len(window),
        )
    effective = window[-1]

    master = load_value_master_cache(kis_value_master_cache_path(state_dir))
    if master is None or not master.rows:
        log.warning(
            "breadth_cache: 밸류 마스터 멤버십 부재 — 보드 소속을 추측하지 않고 omit(anchor=%s)",
            effective,
        )
        return _blank(BREADTH_CACHE_MEMBERSHIP_UNAVAILABLE, effective, len(window))

    start = window[0]
    accumulators = {
        board: BreadthInternalsAccumulator(
            window, params=ip, ca_jump=kr_corporate_action_jump
        )
        for board in boards
    }
    caps_by_board: dict[str, list[float]] = {board: [] for board in boards}
    members: list[BreadthMember] = []
    scanned = 0
    with_anchor = 0
    for code, row in master.rows.items():
        scanned += 1
        accumulator = accumulators.get(row.market)
        bars = cache.history_fetch(start, effective, code)
        # 조정기준 혼합·corporate-action 갭 series 는 history_fetch 가 이미 ()로 omit 한다.
        if accumulator is not None:
            accumulator.add(code, bars)
        if not bars or bars[-1].date != effective:
            continue  # anchor 세션 봉이 없는 종목(거래정지·상장폐지)은 그날 시장에 없다
        with_anchor += 1
        cap = _cache_cap(cache, effective, code, row)
        anchor_bar = bars[-1]
        members.append(
            BreadthMember(
                symbol=code, open=anchor_bar.open, close=anchor_bar.close, market_cap_krw=cap
            )
        )
        if row.market in caps_by_board:
            caps_by_board[row.market].append(cap)

    if not members:
        log.warning(
            "breadth_cache: anchor(%s) 세션 봉을 가진 종목 0 — breadth·내부지표 omit", effective
        )
        return _blank(f"{BREADTH_CACHE_NO_ANCHOR_BARS}:{effective}", effective, len(window))

    snapshot = compute_market_breadth(members, params)
    internals = {
        board: snap
        for board, accumulator in accumulators.items()
        if (snap := accumulator.snapshot()) is not None
    }
    missing = sorted(set(boards) - set(internals))
    provenance = BreadthSourceProvenance(
        sources=(BREADTH_CACHE_SOURCE,),
        asof=effective,
        stale=effective != requested_anchor,
        blank_reason=(
            f"SUB_MIN_MEMBERS:{len(members)}" if snapshot is None
            else (f"INTERNALS_SUB_MIN_MEMBERS:{'+'.join(missing)}" if missing else None)
        ),
    )
    log.info(
        "breadth_cache_built",
        extra={
            "requested_anchor": requested_anchor,
            "effective_anchor": effective,
            "window_sessions": len(window),
            "symbols_scanned": scanned,
            "symbols_with_anchor_bar": with_anchor,
            "health": snapshot.health if snapshot is not None else None,
            "above_ma200_pct": {
                board: above_ma_pct(snap, 200) for board, snap in internals.items()
            },
            "stale": provenance.stale,
        },
    )
    return CachedBreadthBuild(
        requested_anchor=requested_anchor,
        effective_anchor=effective,
        window_sessions=len(window),
        snapshot=snapshot,
        internals=internals,
        concentration_hhi={board: _hhi(caps) for board, caps in caps_by_board.items()},
        provenance=provenance,
        symbols_scanned=scanned,
        symbols_with_anchor_bar=with_anchor,
    )


def above_ma_pct(snapshot: BreadthInternalsSnapshot, window: int) -> float | None:
    """스냅샷에서 그 이평 창의 상회 비율(없으면 None). 커널 tuple 을 호출부마다 뒤지지 않게."""
    return next((ma.pct for ma in snapshot.moving_average if ma.window == window), None)


def latest_cached_breadth_session(
    requested_anchor: str, *, state_dir=None, cache=None
) -> str | None:
    """캐시에 있는 최신 완료 세션 1개(<= anchor). 값싼 fingerprint 축 — 전 종목 순회 없음.

    :func:`build_breadth_from_cache` 는 2,700 종목 시계열을 조립하므로(실측 수 초) 매 폴마다
    돌리면 안 된다. 호출부는 이 값을 fingerprint 에 넣어 **캐시가 실제로 전진했을 때만** 재계산한다.
    """
    from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache
    from trade.shared.paths import market_ohlcv_cache_dir

    if cache is None:
        cache = MarketOhlcvCache(market_ohlcv_cache_dir(state_dir), ("KR",), prefix="KR")
    days = cache.load_cached_trading_days(end_date=requested_anchor, limit=1)
    return days[-1] if days else None


__all__ = [
    "BREADTH_CACHE_EMPTY_WINDOW",
    "BREADTH_CACHE_MEMBERSHIP_UNAVAILABLE",
    "BREADTH_CACHE_NO_ANCHOR_BARS",
    "BREADTH_CACHE_SOURCE",
    "BREADTH_INTERNALS_LOOKBACK_SESSIONS",
    "KR_BREADTH_MEASUREMENT_CONTRACT",
    "BreadthSourceProvenance",
    "CachedBreadthBuild",
    "KrxMarketBreadthProvider",
    "above_ma_pct",
    "build_breadth_from_cache",
    "kr_corporate_action_jump",
    "latest_cached_breadth_session",
]
