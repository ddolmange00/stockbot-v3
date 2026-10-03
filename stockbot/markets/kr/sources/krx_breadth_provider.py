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

from stockbot.market_data.breadth_internals import (
    BREADTH_MEASUREMENT_CONTRACT,
    BreadthInternalsParams,
    BreadthInternalsSnapshot,
)
from stockbot.market_data.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    MarketBreadthSnapshot,
    compute_market_breadth,
)
from stockbot.markets.kr.sources.krx_ohlcv import (
    OhlcvSnapshotRow,
    fetch_ohlcv_by_ticker,
    fetch_ohlcv_by_ticker_with_source,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.utils.logging import get_logger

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
    ``LAKE_FEATURES``). ``LAKE_FEATURES`` = 스캔-비의존 경로가 lake ``features`` ``MKT:KR`` 의 시장 폭 행
    (``stockbot_io.derive.kr_breadth``)을 읽어 만든 스냅샷이다(네트워크 0 — 계산도 0).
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


# ── 시장 내부지표 = lake features ``MKT:KR`` (CLEAN-5, 2026-10-04) ─────────────────────────────
# 위 :class:`KrxMarketBreadthProvider` 는 스캔 안에서만 산다. 스캔이 안 돌 때의 breadth(데스크 시장 맥락
# 폴백 ``market_context_fallback``)는 2026-10-03 까지 per-date 전시장 OHLCV 원장
# (``data/state/market_ohlcv_history/KR_<date>.json``) + 밸류 마스터를 이 모듈이 데스크 갱신마다 다시
# 순회해 만들었다(실측 ~4.6s). 이제 계산은 하루 한 번 Rust 가 lake 일봉에서 한다
# (``stockbot_io.derive.kr_breadth`` → ``features`` ``MKT:KR`` ``kr_breadth_<board|all>_<field>_close``,
# 작업 ``STOCK Data market_context KR krx``) — 여기서는 그 행을 **읽어** 같은 :class:`CachedBreadthBuild`
# 모양으로 돌려준다(소비자 = ``market_context_builder`` 폴백 · 레거시 스캔의 3축).
#
# 읽기 규칙: 요청 anchor 이하에서 표지 행(``kr_breadth_all_member_count_close``)이 있는 가장 최근 세션,
# 그 순간까지 알려진 행만(``available_at_ns`` ≤ now), 같은 순간의 여러 판본 중 높은 판본. 저장되지 않은
# 것은 지어내지 않는다: 보드별 축 결손 사유(``blank_reasons``)·평활 창의 일별 원자료는 산출 작업 로그에만
# 있다. 4값 라벨(health)은 저장 수치(정수 A/D·반올림 전 쏠림)에서 같은 커널 함수로 다시 판정한다.

#: 계보 라벨(라벨 enum 과 분리된 출처 축).
BREADTH_FEATURES_SOURCE = "LAKE_FEATURES"
#: 요청 anchor 이하에 KR 시장 폭 행이 하나도 없다.
BREADTH_FEATURES_ABSENT = "BREADTH_FEATURES_ABSENT"
#: lake features 를 읽지 못했다(사유가 붙는다).
BREADTH_FEATURES_UNREADABLE = "BREADTH_FEATURES_UNREADABLE"
#: 내부지표 창 기본값 — 52주(252 세션) + anchor 1 세션(산출 작업의 축 길이).
BREADTH_INTERNALS_LOOKBACK_SESSIONS = 253

# 결과를 보기 전에 고정한 DAY_LEVEL 판정 계약 — 미장(Rust ``stock_data::breadth``)과 **같은 값**을
# 공용 커널(``stockbot.market_data.breadth_internals``)에서 import 한다.
KR_BREADTH_MEASUREMENT_CONTRACT = BREADTH_MEASUREMENT_CONTRACT

_FEATURE_PREFIX = "kr_breadth_"
_FEATURE_SUFFIX = "_close"
_ALL = "all"
_BOARDS: tuple[str, ...] = ("KOSPI", "KOSDAQ")
_NS = 1_000_000_000

#: (features root, partition) → (generation, 그 세대의 ``kr_breadth_*_close`` 행). 데스크 갱신은 2분마다
#: 돌지만 세대가 바뀔 때만 파티션을 다시 읽는다.
_PARTITION_ROWS: dict[tuple[str, str], tuple[int, list[dict]]] = {}


@dataclass(frozen=True)
class CachedBreadthBuild:
    """한 세션의 KR 시장 폭 — KR 통합 스냅샷 + 보드별 내부지표 + 쏠림 + 계보."""

    requested_anchor: str
    effective_anchor: str       # 행이 실제로 있는 최신 완료 세션(요청과 다르면 stale)
    window_sessions: int
    snapshot: MarketBreadthSnapshot | None
    internals: dict[str, BreadthInternalsSnapshot]
    concentration_hhi: dict[str, float | None]   # 보드별 시총 HHI(1/HHI = 유효 종목수)
    provenance: BreadthSourceProvenance
    symbols_scanned: int
    symbols_with_anchor_bar: int


def _breadth_rows(features_root, partition: str) -> list[dict]:
    """한 월 파티션의 ``kr_breadth_*_close`` 행(세대가 그대로면 메모리에서)."""
    import stockcore

    root = str(features_root)
    current = stockcore.lake_current_generation(root, "features", partition)
    if current is None:
        return []
    key = (root, partition)
    held = _PARTITION_ROWS.get(key)
    if held is not None and held[0] == current:
        return held[1]
    read = stockcore.lake_read_features(root, partition)
    if read["quarantined"] or read["generation"] != current:
        raise RuntimeError(f"{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
    rows = [
        row for row in read["rows"]
        if isinstance(row.get("feature_id"), str)
        and row["feature_id"].startswith(_FEATURE_PREFIX)
        and row["feature_id"].endswith(_FEATURE_SUFFIX)
    ]
    _PARTITION_ROWS[key] = (current, rows)
    return rows


def _partitions_for(anchor: str) -> list[str]:
    """anchor 의 달과 그 전 달(월 초 anchor 의 최근 세션이 전 달에 있을 수 있다)."""
    from datetime import UTC, datetime

    import stockcore

    day = datetime.strptime(anchor, "%Y%m%d").replace(tzinfo=UTC)
    first = day.replace(day=1)
    previous = (first.replace(year=first.year - 1, month=12) if first.month == 1
                else first.replace(month=first.month - 1))
    return [
        stockcore.market_features_partition("KR", int(month.timestamp()) * _NS)
        for month in (previous, first)
    ]


def _session_of(ts_ns: int) -> str:
    from datetime import UTC, datetime, timedelta

    return (datetime.fromtimestamp(ts_ns / _NS, UTC) + timedelta(hours=9)).strftime("%Y%m%d")


def _value(row: dict) -> float | int | None:
    if row.get("value_kind") in ("RATIO", "STAT", "PROB"):
        value = row.get("value")
        return float(value) if isinstance(value, (int, float)) and not isinstance(value, bool) else None
    raw, scale = row.get("value_raw"), row.get("value_scale")
    if isinstance(raw, int) and not isinstance(raw, bool) and scale == 0:
        return raw
    return None


def breadth_features_by_session(
    requested_anchor: str, *, features_root, now_ns: int | None = None
) -> dict[str, dict[str, float | int]]:
    """세션(YYYYMMDD, ≤ anchor) → ``{feature_id: 값}`` — 그 순간까지 알려진 행, 높은 판본 우선."""
    import time

    now = now_ns if now_ns is not None else time.time_ns()
    best: dict[tuple[str, int], dict] = {}
    for partition in _partitions_for(requested_anchor):
        for row in _breadth_rows(features_root, partition):
            ts, available = row.get("ts_ns"), row.get("available_at_ns")
            if not isinstance(ts, int) or (isinstance(available, int) and available > now):
                continue
            key = (row["feature_id"], ts)
            held = best.get(key)
            if held is None or str(row.get("feature_version") or "") > str(held.get("feature_version") or ""):
                best[key] = row
    out: dict[str, dict[str, float | int]] = {}
    for (feature, ts), row in best.items():
        session = _session_of(ts)
        if session > requested_anchor:
            continue
        value = _value(row)
        if value is not None:
            out.setdefault(session, {})[feature] = value
    return out


def _above(pct: float | int | None, counted: int) -> int:
    """상회 종목 수(저장 안 됨) = 비율 × 분모(소수 3자리 반올림 비율에서 정수가 정확히 돌아온다)."""
    return round(float(pct) * counted / 100.0) if pct is not None else 0


def _fid(scope: str, field: str) -> str:
    return f"{_FEATURE_PREFIX}{scope.lower()}_{field}{_FEATURE_SUFFIX}"


def _board_internals(
    board: str, session: str, values: dict[str, float | int], params: BreadthInternalsParams
) -> BreadthInternalsSnapshot | None:
    """저장된 평면 값 → 커널 스냅샷(저장 안 된 축 결손 사유·평활 창 원자료는 비운다)."""
    from stockbot.market_data.breadth_internals import (
        MovingAverageBreadth,
        NewHighLowBreadth,
        SessionAdvanceDecline,
    )

    def get(field: str):
        return values.get(_fid(board, field))

    def count(field: str) -> int:
        value = get(field)
        return int(value) if isinstance(value, int) else 0

    if get("member_count") is None:
        return None
    advance_decline = SessionAdvanceDecline(
        session=session,
        advances=count("advances"),
        declines=count("declines"),
        unchanged=count("unchanged"),
        net_advance_pct=get("net_advance_pct"),
    )
    return BreadthInternalsSnapshot(
        session=session,
        member_count=count("member_count"),
        advance_decline=advance_decline,
        advance_decline_ratio=get("advance_decline_ratio"),
        net_advance_pct_ma=get("net_advance_pct_ma"),
        smoothing_sessions=params.ad_smoothing_sessions,
        smoothing_sessions_used=count("smoothing_sessions_used"),
        smoothing_blank_reason=None,
        moving_average=tuple(
            MovingAverageBreadth(
                window=window,
                above=_above(get(f"above_ma{window}_pct"), count(f"above_ma{window}_counted")),
                counted=count(f"above_ma{window}_counted"),
                pct=get(f"above_ma{window}_pct"),
            )
            for window in params.ma_windows
        ),
        new_high_low=NewHighLowBreadth(
            window=params.high_low_window,
            new_highs=count("new_high_count"),
            new_lows=count("new_low_count"),
            counted=count("new_high_low_counted"),
            new_high_pct=get("new_high_pct"),
            new_low_pct=get("new_low_pct"),
            net_new_high_pct=get("net_new_high_pct"),
            nh_nl_ratio=get("nh_nl_ratio"),
        ),
        session_advance_decline=(),
        symbols_seen=count("symbols_seen"),
        absent_at_session=count("absent_at_session"),
        ad_missing_prior=count("ad_missing_prior"),
        ad_corporate_action_suspect=count("ad_corporate_action_suspect"),
        corporate_action_suspect=count("corporate_action_suspect"),
    )


def _market_snapshot(
    values: dict[str, float | int], params: MarketBreadthParams
) -> MarketBreadthSnapshot | None:
    """KR 통합 스냅샷 — 라벨은 저장 수치(정수 A/D·반올림 전 쏠림)로 같은 커널 함수가 다시 판정한다."""
    from stockbot.market_data.market_context.market_breadth import _classify_health

    adv = values.get(_fid(_ALL, "advance_count"))
    dec = values.get(_fid(_ALL, "decline_count"))
    unc = values.get(_fid(_ALL, "unchanged_count"))
    members = values.get(_fid(_ALL, "member_count"))
    ratio = values.get(_fid(_ALL, "advance_decline_ratio"))
    if not all(isinstance(v, int) for v in (adv, dec, unc, members)) or ratio is None:
        return None
    exact_ratio = (adv / dec) if dec > 0 else (float(adv) if adv > 0 else 0.0)
    concentration = values.get(_fid(_ALL, "top_n_concentration_pct"))
    health = _classify_health(exact_ratio, concentration, params)
    return MarketBreadthSnapshot(
        advance_count=adv,
        decline_count=dec,
        unchanged_count=unc,
        advance_decline_ratio=float(ratio),
        top_n_concentration_pct=round(concentration, 2) if concentration is not None else None,
        member_count=members,
        health=health,
        is_bullish=health == "STRONG",
        is_bearish=health in ("WEAK", "DETERIORATING"),
    )


def build_breadth_from_features(
    requested_anchor: str,
    *,
    features_root,
    now_ns: int | None = None,
    params: MarketBreadthParams | None = None,
    internals_params: BreadthInternalsParams | None = None,
) -> CachedBreadthBuild:
    """lake features ``MKT:KR`` → breadth 스냅샷 + 보드별 내부지표 + 쏠림(계산 0 · 판독만).

    실패는 예외가 아니라 ``provenance.blank_reason`` 이다(데몬 fail-soft 계약). 요청 anchor 의 행이
    아직 없으면 그 이하의 최신 세션을 쓰고 ``stale=True`` 로 각인한다.
    """
    ip = internals_params or BreadthInternalsParams()

    def _blank(reason: str, effective: str = "") -> CachedBreadthBuild:
        return CachedBreadthBuild(
            requested_anchor=requested_anchor,
            effective_anchor=effective,
            window_sessions=0,
            snapshot=None,
            internals={},
            concentration_hhi={},
            provenance=BreadthSourceProvenance(
                sources=(BREADTH_FEATURES_SOURCE,),
                asof=effective or None,
                stale=effective != requested_anchor,
                blank_reason=reason,
            ),
            symbols_scanned=0,
            symbols_with_anchor_bar=0,
        )

    try:
        by_session = breadth_features_by_session(
            requested_anchor, features_root=features_root, now_ns=now_ns
        )
    except Exception as exc:  # 데몬 무중단 — breadth 축만 비우고 사유를 남긴다
        log.warning("breadth_features: lake 판독 실패(fail-soft): %s", exc)
        return _blank(f"{BREADTH_FEATURES_UNREADABLE}:{type(exc).__name__}")
    marker = _fid(_ALL, "member_count")
    sessions = sorted(s for s, values in by_session.items() if marker in values)
    if not sessions:
        return _blank(f"{BREADTH_FEATURES_ABSENT}:{requested_anchor}")
    effective = sessions[-1]
    values = by_session[effective]
    snapshot = _market_snapshot(values, params or MarketBreadthParams())
    internals = {
        board: snap for board in _BOARDS
        if (snap := _board_internals(board, effective, values, ip)) is not None
    }
    hhi: dict[str, float | None] = {
        board: (float(v) if (v := values.get(_fid(board, "concentration_hhi"))) is not None else None)
        for board in _BOARDS
    }
    missing = sorted(set(_BOARDS) - set(internals))
    provenance = BreadthSourceProvenance(
        sources=(BREADTH_FEATURES_SOURCE,),
        asof=effective,
        stale=effective != requested_anchor,
        blank_reason=(
            "SNAPSHOT_ABSENT" if snapshot is None
            else (f"INTERNALS_ABSENT:{'+'.join(missing)}" if missing else None)
        ),
    )
    scanned = sum(snap.symbols_seen for snap in internals.values())
    return CachedBreadthBuild(
        requested_anchor=requested_anchor,
        effective_anchor=effective,
        window_sessions=BREADTH_INTERNALS_LOOKBACK_SESSIONS,
        snapshot=snapshot,
        internals=internals,
        concentration_hhi=hhi,
        provenance=provenance,
        symbols_scanned=scanned,
        symbols_with_anchor_bar=snapshot.member_count if snapshot is not None else 0,
    )


def latest_feature_breadth_session(
    requested_anchor: str, *, features_root, now_ns: int | None = None
) -> str | None:
    """features 에 KR 시장 폭이 있는 최신 세션(≤ anchor) — 값싼 fingerprint 축(세대가 그대로면 메모리)."""
    by_session = breadth_features_by_session(
        requested_anchor, features_root=features_root, now_ns=now_ns
    )
    marker = _fid(_ALL, "member_count")
    sessions = sorted(s for s, values in by_session.items() if marker in values)
    return sessions[-1] if sessions else None


def above_ma_pct(snapshot: BreadthInternalsSnapshot, window: int) -> float | None:
    """스냅샷에서 그 이평 창의 상회 비율(없으면 None). 커널 tuple 을 호출부마다 뒤지지 않게."""
    return next((ma.pct for ma in snapshot.moving_average if ma.window == window), None)


__all__ = [
    "BREADTH_FEATURES_ABSENT",
    "BREADTH_FEATURES_SOURCE",
    "BREADTH_FEATURES_UNREADABLE",
    "BREADTH_INTERNALS_LOOKBACK_SESSIONS",
    "KR_BREADTH_MEASUREMENT_CONTRACT",
    "BreadthSourceProvenance",
    "CachedBreadthBuild",
    "KrxMarketBreadthProvider",
    "above_ma_pct",
    "breadth_features_by_session",
    "build_breadth_from_features",
    "latest_feature_breadth_session",
]
