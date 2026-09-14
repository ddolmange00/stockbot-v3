"""SC-4 — 종목분석 화면의 **횡단면 맥락** 조립(읽기 전용 · 네트워크 0 · 재계산 최소).

## 왜 CompanyAnalysis 안이 아니라 여기인가

``CompanyAnalysis`` 는 그 종목의 **PIT 고정 사실**(그때 그 재무·그때 그 시세)이다. 반면 "지금
산업 안에서 몇 위인가", "오늘 스크린에서 몇 등인가", "소속 섹터가 오늘 선도인가"는 **오늘의
횡단면**이라 분석 revision 과 수명이 다르다. 둘을 한 파일에 굳히면 ①어제 만든 분석은 영원히
어제의 순위를 말하고 ②순위가 바뀔 때마다 분석을 다시 만들어야 한다.

그래서 이 모듈은 표면 export 시점에 **매번 새로 조립**해 ``company_analysis.items[].context`` 로
붙인다. 값마다 as-of 를 함께 실어 "이건 오늘 기준"임을 화면이 말한다. 분석 정본은 손대지 않는다.

## 세 축과 그 소스 (전부 이미 디스크에 있는 파일)

===========  ==========================================  ======================================
축            소스                                        답하는 질문
===========  ==========================================  ======================================
``peers``    ``kis_value_master.json`` + 업종 마스터       같은 산업에서 몇 위 · 위 회사들과 밸류 차이
``screen``   ``core_screen/`` 1층 + ``core_screen_deep/``  스크린 몇 등 · 축별 percentile · 2층 정본
``flow``     ``sector_rs_snapshot_KR.json`` + 당일 후보    섹터 상대강도 · 테마 태깅 · 동종 후보
===========  ==========================================  ======================================

## 정직 규약

- 소스가 없으면 그 축만 ``available=false`` + ``blank_reason`` 이고 나머지 축은 살아남는다
  (한 파일 부재가 맥락 카드를 통째로 지우지 않는다).
- 2층(SC-3) 정본 값은 1층 근사를 **덮어쓰지 않고 병기**한다 — 무엇이 교정됐는지 화면에서 보여야
  한다. 동료 비교표만 예외로 2층 TTM 이 있으면 그 행의 지표를 정본으로 바꾸고 ``metric_basis``
  로 그 사실을 밝힌다.
- 스크린은 **표시·발굴 전용**이다. 이 맥락은 주문·요청·쓰기 능력이 없다.
"""
from __future__ import annotations

import json
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from stockbot.analysis.external_context_features import load_external_context_summaries
from stockbot.market_data.market_context.theme_cluster import (
    THEME_CLUSTER_MEMBER,
    THEME_LEADER_CANDIDATE,
)
from stockbot.markets.kr.sources.kis_sector_master import (
    KisSectorTaxonomy,
    KisValueSnapshot,
    load_cached_taxonomy,
    load_value_master_cache,
)
from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_MISSING,
    CoreScreenRow,
    CoreScreenSnapshot,
    core_screen_snapshot_files,
    load_latest_core_screen,
)
from stockbot.shared.contracts.core_screen_deep import (
    DEEP_MISSING,
    CoreScreenDeepRow,
    CoreScreenDeepSnapshot,
    core_screen_deep_snapshot_files,
    load_core_screen_deep,
)
from stockbot.shared.paths import (
    external_context_bundles_path,
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
)
from stockbot.strategies.ranking.sector_peers import (
    PEER_METRIC_DEEP_TTM,
    SectorPeerStanding,
    build_sector_peer_standing,
)

ANALYSIS_CONTEXT_SCHEMA = "analysis_context.v1"

# 당일 스캔이 테마로 태깅한 신호. 스캔 산출물에는 클러스터 **키워드가 영속되지 않으므로**
# (theme_cluster 모듈은 멤버십 태그만 내보낸다) 화면 문구도 "테마 클러스터 멤버"까지만 말한다 —
# 없는 테마 이름을 지어내지 않는다.
THEME_SCAN_STRATEGY = "SCREENER_THEME_LEADER"
THEME_TAG_SET = frozenset({THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE})

# 화면에 올릴 동종 후보/테마 동료 최대 수(카드 한 장 분량).
_MAX_FLOW_PEERS = 8


def build_us_peer_context(symbol: str, screener_cache_path: str | Path) -> dict[str, Any]:
    """Build a cap-only US industry peer view from the already-cached NASDAQ screener."""
    path = Path(screener_cache_path)
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return {
            "available": False, "rows": [],
            "blank_reason": f"NASDAQ screener 캐시 판독 실패: {type(exc).__name__}",
        }
    raw_rows = document.get("rows") if isinstance(document, dict) else None
    if not isinstance(raw_rows, list):
        return {
            "available": False, "rows": [],
            "blank_reason": "NASDAQ screener 캐시에 rows 배열이 없습니다.",
        }

    def normalized(raw: object) -> str:
        return str(raw or "").strip().upper().replace("/", ".")

    def cap(raw: object) -> float | None:
        try:
            value = float(str(raw or "").replace(",", "").replace("$", ""))
        except ValueError:
            return None
        return value if value > 0 else None

    target_symbol = normalized(symbol)
    target = next(
        (row for row in raw_rows if isinstance(row, dict)
         and normalized(row.get("symbol")) == target_symbol),
        None,
    )
    if target is None:
        return {
            "available": False, "rows": [],
            "blank_reason": f"NASDAQ screener 캐시에 {target_symbol} 행이 없습니다.",
        }
    industry = str(target.get("industry") or "").strip()
    sector = str(target.get("sector") or "").strip()
    group_field, group_value = (
        ("industry", industry) if industry else ("sector", sector)
    )
    if not group_value:
        return {
            "available": False, "rows": [],
            "blank_reason": f"{target_symbol}의 NASDAQ 산업·섹터 분류가 비어 있습니다.",
        }
    peers: list[tuple[str, str, float]] = []
    for row in raw_rows:
        if not isinstance(row, dict) or str(row.get(group_field) or "").strip() != group_value:
            continue
        market_cap = cap(row.get("marketCap"))
        peer_symbol = normalized(row.get("symbol"))
        if market_cap is None or not peer_symbol:
            continue
        peers.append((peer_symbol, str(row.get("name") or peer_symbol).strip(), market_cap))
    peers.sort(key=lambda item: (-item[2], item[0]))
    rank = next(
        (index for index, row in enumerate(peers, start=1) if row[0] == target_symbol), None
    )
    if rank is None:
        return {
            "available": False, "rows": [],
            "blank_reason": f"{target_symbol}의 양수 USD 시총이 없어 산업 순위를 계산하지 못했습니다.",
        }
    peer_count = len(peers)
    percentile = 100.0 if peer_count == 1 else (peer_count - rank) / (peer_count - 1) * 100.0
    visible = peers[:8]
    if target_symbol not in {row[0] for row in visible}:
        visible.append(peers[rank - 1])
    return {
        "available": True,
        "rank": rank,
        "peer_count": peer_count,
        "percentile": percentile,
        "sector": group_value,
        "group_basis": group_field.upper(),
        "currency": "USD",
        "asof": str(document.get("fetched_date") or ""),
        "source": "nasdaq_screener_cache",
        "rows": [
            {
                "rank": peers.index(row) + 1,
                "symbol": row[0], "name": row[1], "market_cap_usd": row[2],
                "is_self": row[0] == target_symbol, "metric_basis": "CAP_ONLY",
            }
            for row in visible
        ],
        "blank_reason": None,
    }

# ── mtime 메모 ────────────────────────────────────────────────────────────────────────
# 표면 export 는 장중 10초마다 돈다(runner ``SURFACE_EXPORT_SEC``). 1층 스크린 스냅샷은 2MB·
# 2,400여 행이라 매 회 다시 파싱하면 초당 CPU 와 GC 를 계속 태운다(실측 0.09s/회) — 그런데 그
# 파일은 **하루 한 번** 바뀐다. 그래서 (경로, mtime_ns, size) 가 그대로면 지난 파싱 결과를 쓴다.
# 키에 경로가 들어가므로 다른 루트(테스트·격리 실행)는 자동으로 다시 읽는다. 캐시는 키당 최신
# 1건만 유지한다(무한 증식 없음). 대가 = 파싱 결과가 프로세스에 상주(1층 실측 약 15MB).
_MEMO: dict[str, tuple[tuple[Any, ...], Any]] = {}


def _stamp(*paths: Path) -> tuple[Any, ...]:
    marks: list[Any] = []
    for path in paths:
        try:
            stat = path.stat()
            marks.append((str(path), stat.st_mtime_ns, stat.st_size))
        except OSError:
            marks.append((str(path), None, None))
    return tuple(marks)


def _memoized(key: str, paths: Sequence[Path], build: Callable[[], Any]) -> Any:
    stamp = _stamp(*paths)
    cached = _MEMO.get(key)
    if cached is not None and cached[0] == stamp:
        return cached[1]
    value = build()
    _MEMO[key] = (stamp, value)
    return value


@dataclass(frozen=True)
class AnalysisContextSources:
    """한 번 읽어 전 종목이 나눠 쓰는 횡단면 소스 묶음(종목마다 파일을 다시 열지 않는다)."""

    value_snapshot: KisValueSnapshot | None = None
    taxonomy: KisSectorTaxonomy | None = None
    master_error: str = ""
    screen: CoreScreenSnapshot | None = None
    screen_status: str = CORE_SCREEN_MISSING
    screen_error: str = ""
    deep: CoreScreenDeepSnapshot | None = None
    deep_status: str = DEEP_MISSING
    deep_error: str = ""
    sector_rs: Mapping[str, Any] = field(default_factory=dict)
    candidate_rows: tuple[Mapping[str, Any], ...] = ()
    news_digest: tuple[Mapping[str, Any], ...] = ()
    candidate_trading_date: str = ""
    # External context remains a separately versioned bundle.  It is additive and must not replace
    # this module's research/advisory-only peers, screen, or flow facts.
    # 채우는 주체 = :func:`load_analysis_context_sources`(durable ``external_context_bundles.json``
    # 직독). 그 파일은 **직전 export 사이클**의 산출이라 이 맥락은 최대 한 사이클 뒤처진다 —
    # 값마다 ``pit_cutoff_utc``/``generated_at_utc`` 가 실려 화면이 나이를 그대로 읽는다.
    external_context_by_symbol: Mapping[str, Mapping[str, Any]] = field(default_factory=dict)

    # 파생 색인(생성 시 1회) — 종목 수만큼 반복 스캔하지 않기 위한 것이지 새 사실이 아니다.
    def screen_index(self) -> dict[str, tuple[int, CoreScreenRow]]:
        if self.screen is None:
            return {}
        return {row.symbol: (rank, row) for rank, row in enumerate(self.screen.rows, start=1)}

    def deep_index(self) -> dict[str, tuple[int, CoreScreenDeepRow]]:
        if self.deep is None:
            return {}
        ordered = sorted(
            self.deep.rows, key=lambda row: (-row.composite_score, row.symbol)
        )
        return {row.symbol: (rank, row) for rank, row in enumerate(ordered, start=1)}


def load_analysis_context_sources(
    observe_dir: str | Path | None = None,
    state_dir: str | Path | None = None,
    *,
    market: str = "KR",
    sector_rs: Mapping[str, Any] | None = None,
    candidates_section: Mapping[str, Any] | None = None,
) -> AnalysisContextSources:
    """디스크 캐시·스냅샷만 읽어 소스 묶음을 만든다(네트워크 0 · 쓰기 0).

    ``sector_rs``/``candidates_section`` 은 호출자가 **이미 만든** 표면 섹션을 그대로 넘겨받는다 —
    같은 파일을 두 번 읽으면 한 스냅샷 안에서 나이가 다른 두 사실이 생긴다.

    ``state_dir`` 이 None 이면 마스터 캐시를 **읽지 않는다**. 경로 기본값으로 물러서면 격리된
    호출(테스트·대체 루트)이 저장소 기본 ``data/state`` 를 조용히 읽어 다른 환경의 순위를
    화면에 싣게 된다 — 그 조용한 교차 판독을 사유로 바꾼다.
    """
    # 스크린 스냅샷은 하루 한 번 바뀌므로 파일 지문이 그대로면 지난 파싱을 재사용한다(위 메모 주석).
    screen_files = core_screen_snapshot_files(observe_dir, market=market)
    screen_read = _memoized(
        "core_screen",
        screen_files[-1:],
        lambda: load_latest_core_screen(observe_dir, market=market),
    )
    deep_files = core_screen_deep_snapshot_files(observe_dir, market=market)
    deep_read = _memoized(
        "core_screen_deep",
        deep_files[-1:],
        lambda: load_core_screen_deep(observe_dir, market=market),
    )
    deep_snapshot = deep_read.snapshot if deep_read.present else None
    # 2층은 **같은 등재일**일 때만 병합한다(어제 재무로 오늘 순위를 바꾸지 않는다 —
    # stockbot/surface/dashboard/core_screen_reader.py 와 같은 규약).
    deep_error = deep_read.error
    if (
        deep_snapshot is not None
        and screen_read.snapshot is not None
        and deep_snapshot.trading_date != screen_read.snapshot.trading_date
    ):
        deep_error = (
            f"2층 스냅샷 등재일({deep_snapshot.trading_date})이 "
            f"1층({screen_read.snapshot.trading_date})과 달라 병합하지 않았습니다."
        )
        deep_snapshot = None
    rows = ()
    digest = ()
    trading_date = ""
    if isinstance(candidates_section, Mapping):
        raw_rows = candidates_section.get("items") or candidates_section.get("top") or []
        rows = tuple(row for row in raw_rows if isinstance(row, Mapping))
        raw_digest = candidates_section.get("news_digest") or []
        digest = tuple(row for row in raw_digest if isinstance(row, Mapping))
        trading_date = str(candidates_section.get("trading_date") or "")
    value_path = None if state_dir is None else kis_value_master_cache_path(state_dir)
    return AnalysisContextSources(
        value_snapshot=(
            None if value_path is None
            else _memoized(
                "value_master", (value_path,), lambda: load_value_master_cache(value_path)
            )
        ),
        taxonomy=(
            None if state_dir is None
            else _memoized(
                "taxonomy",
                (
                    kis_sector_master_cache_path(state_dir),
                    kis_sector_names_cache_path(state_dir),
                ),
                lambda: load_cached_taxonomy(state_dir),
            )
        ),
        master_error=(
            "상태 디렉터리가 지정되지 않아 밸류/업종 마스터를 읽지 않았습니다."
            if state_dir is None
            else ""
        ),
        screen=screen_read.snapshot if screen_read.present else None,
        screen_status=screen_read.status,
        screen_error=screen_read.error,
        deep=deep_snapshot,
        deep_status=deep_read.status,
        deep_error=deep_error,
        sector_rs=dict(sector_rs) if isinstance(sector_rs, Mapping) else {},
        candidate_rows=rows,
        news_digest=digest,
        candidate_trading_date=trading_date,
        # DK-8: durable 외부 컨텍스트 번들 요약(state_dir 미지정이면 다른 루트를 조용히 읽지 않는다 —
        # 위 마스터 캐시와 같은 규약). 파일 부재 = 빈 dict → 종목 맥락은 기존대로 None.
        external_context_by_symbol=(
            {} if state_dir is None
            else _memoized(
                "external_context_bundles",
                (external_context_bundles_path(state_dir),),
                lambda: load_external_context_summaries(state_dir),
            )
        ),
    )


# ── peers ─────────────────────────────────────────────────────────────────────────────


def _apply_deep_metrics(
    standing: SectorPeerStanding, deep_index: Mapping[str, tuple[int, CoreScreenDeepRow]]
) -> list[dict[str, Any]]:
    """동료 행에 2층 TTM 정본이 있으면 그 행만 정본으로 교체하고 basis 를 바꾼다.

    1층 연환산(분기 ×4)과 2층 TTM 은 **다른 숫자**라 같은 열에 섞으면 비교가 깨진다 — 그래서
    행마다 ``metric_basis`` 를 실어 어느 기준인지 화면이 말하게 한다.
    """
    out: list[dict[str, Any]] = []
    for row in standing.rows:
        payload = row.to_dict()
        entry = deep_index.get(row.symbol)
        if entry is not None:
            _rank, deep_row = entry
            values = dict(deep_row.axis_values)
            payload.update({
                "earnings_yield": values.get("earnings_yield_ttm"),
                "sales_yield": values.get("sales_yield_ttm"),
                "book_to_price": values.get("book_to_price_controlling"),
                "gross_profit_to_assets": values.get("gross_profit_to_assets"),
                "metric_basis": PEER_METRIC_DEEP_TTM,
            })
        out.append(payload)
    return out


def _peers_block(
    symbol: str,
    sources: AnalysisContextSources,
    deep_index: Mapping[str, tuple[int, CoreScreenDeepRow]],
) -> dict[str, Any]:
    if sources.value_snapshot is None or sources.taxonomy is None:
        missing = "밸류 마스터" if sources.value_snapshot is None else "업종 마스터"
        return {
            "available": False,
            "rows": [],
            "blank_reason": sources.master_error or (
                f"{missing} 캐시가 없어 동종 비교를 만들지 못했습니다 — "
                "스캐너가 한 번 돌면 채워집니다."
            ),
        }
    standing = build_sector_peer_standing(
        symbol,
        value_rows=sources.value_snapshot.rows,
        sector_rows=sources.taxonomy.rows,
        asof=sources.value_snapshot.asof,
    )
    payload = standing.to_dict()
    payload["rows"] = _apply_deep_metrics(standing, deep_index)
    payload["source"] = "kis_value_master+kis_sector_master"
    return payload


# ── screen (z 구성요소) ───────────────────────────────────────────────────────────────


def _screen_row_payload(rank: int, row: CoreScreenRow, ranked: int) -> dict[str, Any]:
    return {
        "rank": rank,
        "ranked_count": ranked,
        "composite_score": round(row.composite_score, 1),
        "percentile_basis": row.percentile_basis,
        "sector_group_size": row.sector_group_size,
        "sector": row.sector,
        "sector_code": row.sector_code,
        "board": row.board,
        "family_scores": dict(row.family_scores),
        "axis_percentiles": dict(row.axis_percentiles),
        "axis_values": dict(row.axis_values),
        "market_cap_100m": row.market_cap_100m,
        "median_turnover_krw": row.median_turnover_krw,
        "close": row.close,
        "close_date": row.close_date,
        "fiscal_period_end": row.fiscal_period_end,
        "months_accumulated": row.months_accumulated,
        "flags": list(row.flags),
        "blank_reasons": list(row.blank_reasons),
    }


def _deep_row_payload(rank: int, row: CoreScreenDeepRow, ranked: int) -> dict[str, Any]:
    return {
        "rank": rank,
        "ranked_count": ranked,
        "composite_score": round(row.composite_score, 1),
        "family_scores": dict(row.family_scores),
        "axis_percentiles": dict(row.axis_percentiles),
        "axis_values": dict(row.axis_values),
        "axis_basis": dict(row.axis_basis),
        "axis_population": dict(row.axis_population),
        "fundamentals": dict(row.fundamentals),
        "provenance": row.provenance.to_dict(),
        "layer1_score": row.layer1_score,
        "layer1_rank": row.layer1_rank,
        "layer1_earnings_yield": row.layer1_earnings_yield,
        "layer1_book_to_price": row.layer1_book_to_price,
        "layer1_sales_yield": row.layer1_sales_yield,
        "controlling_interest_ratio": row.controlling_interest_ratio,
        "asset_growth_pct": row.asset_growth_pct,
        "flags": list(row.flags),
        "blank_reasons": list(row.blank_reasons),
    }


def _screen_block(
    symbol: str,
    sources: AnalysisContextSources,
    screen_index: Mapping[str, tuple[int, CoreScreenRow]],
    deep_index: Mapping[str, tuple[int, CoreScreenDeepRow]],
) -> dict[str, Any]:
    snapshot = sources.screen
    if snapshot is None:
        return {
            "available": False,
            "status": sources.screen_status,
            "blank_reason": sources.screen_error
            or (
                "core 스크린 스냅샷이 아직 없습니다 — "
                ".venv/bin/python scripts/run_core_screen.py 로 생성합니다."
            ),
        }
    entry = screen_index.get(symbol)
    header = {
        "available": entry is not None,
        "status": sources.screen_status,
        "trading_date": snapshot.trading_date,
        "generated_at_utc": snapshot.generated_at_utc,
        "price_asof": snapshot.price_asof,
        "value_asof": snapshot.value_asof,
        "sector_asof": snapshot.sector_asof,
        "momentum_window": list(snapshot.momentum_window),
        "weights": dict(snapshot.weights),
        "design_weight_covered": round(snapshot.design_weight_covered, 4),
        "missing_design_axes": list(snapshot.missing_design_axes),
        "universe_count": snapshot.universe_count,
        "ranked_count": len(snapshot.rows),
        "notes": list(snapshot.notes),
    }
    if entry is None:
        exclusion = next(
            (item for item in snapshot.exclusions if item.symbol == symbol), None
        )
        header["blank_reason"] = (
            f"{snapshot.trading_date} 스크린에서 제외됨 — " + " · ".join(exclusion.reasons)
            if exclusion is not None
            else f"{snapshot.trading_date} 스크린 유니버스에 이 종목이 없습니다."
        )
        header["deep"] = None
        return header
    rank, row = entry
    header.update(_screen_row_payload(rank, row, len(snapshot.rows)))
    deep_entry = deep_index.get(symbol)
    if deep_entry is None:
        header["deep"] = None
        header["deep_blank_reason"] = sources.deep_error or (
            "2층(DART 정본 재무) 심화 대상이 아닙니다 — 1층 상위 N 만 다시 잽니다."
            if sources.deep is not None
            else "2층(DART 정본 재무) 심화가 아직 없습니다 — "
            ".venv/bin/python scripts/run_core_screen_deep.py 로 생성합니다."
        )
    else:
        deep_rank, deep_row = deep_entry
        deep_payload = _deep_row_payload(deep_rank, deep_row, len(sources.deep.rows))
        deep_payload["trading_date"] = sources.deep.trading_date
        deep_payload["weights"] = dict(sources.deep.weights)
        header["deep"] = deep_payload
    return header


# ── flow (섹터 RS · 테마) ─────────────────────────────────────────────────────────────


def _theme_symbols(sources: AnalysisContextSources) -> set[str]:
    """당일 스캔이 테마로 태깅한 종목 집합(후보 전략 태그 + 뉴스 다이제스트 테마 태그 합집합)."""
    tagged: set[str] = set()
    for row in sources.candidate_rows:
        strategies = row.get("scan_strategies")
        names = list(strategies) if isinstance(strategies, Iterable) and not isinstance(
            strategies, (str, bytes)
        ) else []
        names.append(row.get("scan_strategy"))
        if any(str(name) == THEME_SCAN_STRATEGY for name in names if name):
            tagged.add(str(row.get("symbol") or ""))
    for row in sources.news_digest:
        tags = row.get("tags")
        if (
            isinstance(tags, Iterable)
            and not isinstance(tags, (str, bytes))
            and THEME_TAG_SET & {str(tag) for tag in tags}
        ):
            tagged.add(str(row.get("symbol") or ""))
    tagged.discard("")
    return tagged


def _name_of(sources: AnalysisContextSources, symbol: str) -> str:
    if sources.taxonomy is not None:
        row = sources.taxonomy.rows.get(symbol)
        if row is not None and row.name:
            return row.name
    if sources.value_snapshot is not None:
        value_row = sources.value_snapshot.rows.get(symbol)
        if value_row is not None and value_row.name:
            return value_row.name
    return symbol


def _flow_block(
    symbol: str, sources: AnalysisContextSources, sector: str, sector_code: str
) -> dict[str, Any]:
    rs_rows = sources.sector_rs.get("sectors") or []
    match = next(
        (
            row
            for row in rs_rows
            if isinstance(row, Mapping) and str(row.get("sector") or "") == sector and sector
        ),
        None,
    )
    theme_tagged = _theme_symbols(sources)
    candidate_symbols = {str(row.get("symbol") or "") for row in sources.candidate_rows}
    sector_peers: list[dict[str, Any]] = []
    if sector_code and sources.taxonomy is not None:
        for row in sources.candidate_rows:
            code = str(row.get("symbol") or "")
            if code == symbol or not code:
                continue
            peer = sources.taxonomy.rows.get(code)
            if peer is None or peer.sector_code != sector_code:
                continue
            sector_peers.append({
                "symbol": code,
                "name": _name_of(sources, code),
                "scan_strategy": row.get("scan_strategy"),
                "context_score": row.get("context_score"),
                "sector_rs_flag": row.get("sector_rs_flag"),
            })
    sector_peers.sort(
        key=lambda item: (-(item.get("context_score") or 0.0), item["symbol"])
    )
    # 테마 동료는 **이 종목이 테마로 태깅됐을 때만** 낸다. 태깅 안 된 종목의 화면에 그날의
    # 테마 종목 목록을 얹으면 "이 종목의 테마 동료"로 오독된다(클러스터 키워드가 영속되지
    # 않아 같은 테마임을 증명할 수 없다 — 없는 관계를 화면이 주장하게 두지 않는다).
    theme_peers = (
        [
            {"symbol": code, "name": _name_of(sources, code)}
            for code in sorted(theme_tagged)
            if code != symbol
        ]
        if symbol in theme_tagged
        else []
    )
    blank: list[str] = []
    if not sector:
        blank.append("업종 미부여 — 섹터 상대강도를 붙일 수 없습니다.")
    elif match is None:
        blank.append(
            sources.sector_rs.get("blank_reason")
            or sources.sector_rs.get("error")
            or f"섹터 RS 스냅샷에 '{sector}' 행이 없습니다."
        )
    if not sources.candidate_rows:
        blank.append("당일 후보 파일이 없어 테마·동종 후보를 만들지 못했습니다.")
    elif symbol not in candidate_symbols:
        blank.append("이 종목은 당일 스캔 후보가 아닙니다 — 테마 신호 없음.")
    elif symbol not in theme_tagged:
        blank.append("당일 스캔에서 테마 클러스터로 태깅되지 않았습니다.")
    return {
        "available": match is not None or bool(sector_peers) or symbol in theme_tagged,
        "sector": sector,
        "sector_code": sector_code,
        "rs": dict(match) if match is not None else None,
        "rs_ref_date": sources.sector_rs.get("ref_date"),
        "rs_asof": sources.sector_rs.get("asof"),
        "rs_freshness": sources.sector_rs.get("freshness"),
        "in_candidates": symbol in candidate_symbols,
        "theme_tagged": symbol in theme_tagged,
        "theme_peers": theme_peers[:_MAX_FLOW_PEERS],
        "theme_peer_total": len(theme_peers),
        "theme_tagged_total": len(theme_tagged),
        "sector_candidates": sector_peers[:_MAX_FLOW_PEERS],
        "sector_candidate_total": len(sector_peers),
        "candidate_trading_date": sources.candidate_trading_date,
        "blank_reason": " ".join(blank),
    }


# ── 조립 ──────────────────────────────────────────────────────────────────────────────


def build_analysis_context(
    symbol: str,
    *,
    sources: AnalysisContextSources,
    screen_index: Mapping[str, tuple[int, CoreScreenRow]] | None = None,
    deep_index: Mapping[str, tuple[int, CoreScreenDeepRow]] | None = None,
) -> dict[str, Any]:
    """한 종목의 횡단면 맥락 3축. 축 하나가 비어도 나머지는 그대로 나온다."""
    screens = screen_index if screen_index is not None else sources.screen_index()
    deeps = deep_index if deep_index is not None else sources.deep_index()
    peers = _peers_block(symbol, sources, deeps)
    screen = _screen_block(symbol, sources, screens, deeps)
    sector = str(peers.get("sector") or screen.get("sector") or "")
    sector_code = str(peers.get("sector_code") or screen.get("sector_code") or "")
    return {
        "schema_version": ANALYSIS_CONTEXT_SCHEMA,
        "symbol": symbol,
        "peers": peers,
        "screen": screen,
        "flow": _flow_block(symbol, sources, sector, sector_code),
        "external_context": dict(sources.external_context_by_symbol.get(symbol) or {}) or None,
    }


__all__ = [
    "ANALYSIS_CONTEXT_SCHEMA",
    "THEME_SCAN_STRATEGY",
    "AnalysisContextSources",
    "build_analysis_context",
    "load_analysis_context_sources",
]
