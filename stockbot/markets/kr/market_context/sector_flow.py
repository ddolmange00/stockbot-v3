"""섹터(업종) 자금흐름 집계 — 종목별 투자자 순매수를 업종 축으로 합산(EOD 배치 정본).

KIS 에 섹터-레벨 투자자 TR 이 없으므로(2026-08-01 공식 repo 실조회 확정), 유일 경로는 종목별
투자자 순매수(``fetch_kis_investor_flow`` = TR FHKST01010900, 무계좌 quote)를 업종 분류
(:class:`KisSectorTaxonomy`)로 합산하는 것이다. 이 모듈은 그 **순수 집계 로직**만 담는다 —
네트워크·env·시각 의존 0. 라이브 fetch·페이싱은 EOD 스크립트(``scripts/run_eod_sector_flow.py``)가
소유하고, 이 함수에 이미 취득한 flow 를 넘긴다.

단위 규율(중요): per-symbol KIS flow 는 순매수 **거래대금**(``frgn_ntby_tr_pbmn``/``orgn_ntby_tr_pbmn``,
백만원)이다. :class:`SupplySnapshot` 과 동일하게 native 값 + ``source_unit="KIS_TR_PBMN"`` 로 저장하고
KRW 로 임의 환산하지 않는다(백만원 단위는 실응답 산술로 확인했으나 공식 문서 미확인 — 환산은 그 미확인
스케일을 곱하는 것이라 정직하지 않다). 정본 ``investor_flows``(DAT-29) 를 읽는 배치는 ``source_unit="KRW"``
(원 — 데이터셋이 원천 백만원 × 10⁶ 을 검증기로 강제해 저장한다). foreign_net 과 inst_net 은 동일 단위이므로
합산이 유효하다.

정직성: 업종 미부여(``blank_reason`` 있는 ``sector==""``) 종목은 존재하지 않는 섹터를 만들지 않도록
집계에서 제외한다. 섹터별 covered/총 종목 수를 함께 실어 커버리지를 정직 표기한다(flow 결측을 0 순매수로
둔갑시키지 않는다).

보드(시장 구분): KIS 업종코드는 보드마다 따로다(코스피 ``00xx`` · 코스닥 ``10xx`` — 예: 전기·전자 = ``0013``
코스피 · ``1028`` 코스닥). 같은 업종명이 두 행으로 나오므로 각 행은 분류 행의 ``market``(``KOSPI``/``KOSDAQ``)을
``board`` 로 싣는다 — 소비자가 코드 앞자리로 보드를 추정하지 않게 생산자가 사실로 낸다. 한 업종코드의 종목들이
서로 다른 보드를 가리키면(분류 원천 모순) 보드를 고르지 않고 ``board=None`` + ``board_blank_reason`` 에
본 보드들을 적는다(스냅샷 전체를 버리지 않는다 — 수급 합계 자체는 코드 기준으로 유효하다). 이 두 필드가 없는
이전 스냅샷은 ``board=None``·사유 없음으로 읽는다(필드 추가 = 하위 호환, ``sector_flow.v1`` 유지).
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, field
from datetime import datetime

from stockbot.markets.kr.sources.kis_sector_master import KisSectorTaxonomy
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay

SECTOR_FLOW_SCHEMA_VERSION = "sector_flow.v1"
_MARKETS = frozenset({"KR", "US"})
_SOURCE_UNITS = frozenset({"KIS_TR_PBMN", "KRW"})


class SectorFlowError(ValueError):
    """섹터 자금흐름 스냅샷이 모순·비유한·파싱 불가."""


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise SectorFlowError(f"{name} must be a non-empty string")
    return value


def _finite(value: object, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise SectorFlowError(f"{name} must be finite")
    return float(value)


def _yyyy_mm_dd(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.strptime(text, "%Y-%m-%d")
    except ValueError as exc:
        raise SectorFlowError(f"{name} must be YYYY-MM-DD") from exc
    if parsed.strftime("%Y-%m-%d") != text:
        raise SectorFlowError(f"{name} must be canonical YYYY-MM-DD")
    return text


@dataclass(frozen=True)
class SectorFlowRow:
    """한 업종의 투자자 순매수 합계 + 커버리지(값과 as-of·커버리지는 항상 함께)."""

    sector: str
    sector_code: str
    foreign_net: float
    institution_net: float
    total_net: float
    symbol_count: int
    covered_count: int
    #: 분류 행의 ``market``(``KOSPI``/``KOSDAQ``). None = 이전 스냅샷(필드 없음) 또는 보드 모순(사유 있음).
    board: str | None = None
    #: ``board`` 가 None 인 까닭(보드 모순일 때만). 이전 스냅샷은 둘 다 None.
    board_blank_reason: str | None = None

    def __post_init__(self) -> None:
        _text(self.sector, "sector")
        _text(self.sector_code, "sector_code")
        if self.board is not None:
            _text(self.board, "board")
            if self.board_blank_reason is not None:
                raise SectorFlowError("board_blank_reason must be null when board is set")
        elif self.board_blank_reason is not None:
            _text(self.board_blank_reason, "board_blank_reason")
        _finite(self.foreign_net, "foreign_net")
        _finite(self.institution_net, "institution_net")
        _finite(self.total_net, "total_net")
        for name in ("symbol_count", "covered_count"):
            value = getattr(self, name)
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise SectorFlowError(f"{name} must be a non-negative integer")
        if self.covered_count > self.symbol_count:
            raise SectorFlowError("covered_count cannot exceed symbol_count")

    @property
    def coverage(self) -> float:
        return self.covered_count / self.symbol_count if self.symbol_count else 0.0

    def to_dict(self) -> dict[str, object]:
        return {
            "sector": self.sector,
            "sector_code": self.sector_code,
            "board": self.board,
            "board_blank_reason": self.board_blank_reason,
            "foreign_net": self.foreign_net,
            "institution_net": self.institution_net,
            "total_net": self.total_net,
            "symbol_count": self.symbol_count,
            "covered_count": self.covered_count,
            "coverage": self.coverage,
        }

    @classmethod
    def from_dict(cls, raw: object) -> SectorFlowRow:
        if not isinstance(raw, dict):
            raise SectorFlowError("sector flow row must be an object")
        return cls(
            sector=raw.get("sector"), sector_code=raw.get("sector_code"),
            foreign_net=raw.get("foreign_net"), institution_net=raw.get("institution_net"),
            total_net=raw.get("total_net"), symbol_count=raw.get("symbol_count"),
            covered_count=raw.get("covered_count"),
            board=raw.get("board"), board_blank_reason=raw.get("board_blank_reason"),
        )


@dataclass(frozen=True)
class SectorFlowSnapshot:
    """업종별 투자자 순매수 스냅샷(EOD 정본). 값은 native 단위(``source_unit``) — 재계산·환산 없음."""

    market: str
    data_date: str
    asof: str
    source_unit: str
    sectors: tuple[SectorFlowRow, ...]
    universe_count: int
    covered_count: int
    schema_version: str = SECTOR_FLOW_SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.market not in _MARKETS:
            raise SectorFlowError(f"unsupported market: {self.market!r}")
        _yyyy_mm_dd(self.data_date, "data_date")
        _text(self.asof, "asof")
        try:
            parsed = datetime.fromisoformat(self.asof.replace("Z", "+00:00"))
        except ValueError as exc:
            raise SectorFlowError("asof must be ISO-8601") from exc
        if parsed.tzinfo is None or parsed.utcoffset() is None:
            raise SectorFlowError("asof must include timezone")
        if self.source_unit not in _SOURCE_UNITS:
            raise SectorFlowError(f"unsupported source_unit: {self.source_unit!r}")
        codes = [row.sector_code for row in self.sectors]
        if len(codes) != len(set(codes)):
            raise SectorFlowError("sector_code values must be unique")
        for name in ("universe_count", "covered_count"):
            value = getattr(self, name)
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise SectorFlowError(f"{name} must be a non-negative integer")
        if self.covered_count > self.universe_count:
            raise SectorFlowError("covered_count cannot exceed universe_count")
        if self.schema_version != SECTOR_FLOW_SCHEMA_VERSION:
            raise SectorFlowError("unsupported sector flow schema")

    def to_dict(self) -> dict[str, object]:
        return {
            "schema_version": self.schema_version,
            "market": self.market,
            "data_date": self.data_date,
            "asof": self.asof,
            "source_unit": self.source_unit,
            "universe_count": self.universe_count,
            "covered_count": self.covered_count,
            "sectors": [row.to_dict() for row in self.sectors],
        }

    @classmethod
    def from_dict(cls, raw: object) -> SectorFlowSnapshot:
        if not isinstance(raw, dict):
            raise SectorFlowError("sector flow snapshot must be an object")
        sectors_raw = raw.get("sectors")
        if not isinstance(sectors_raw, list):
            raise SectorFlowError("sectors must be an array")
        return cls(
            schema_version=raw.get("schema_version"),
            market=raw.get("market"), data_date=raw.get("data_date"), asof=raw.get("asof"),
            source_unit=raw.get("source_unit"),
            universe_count=raw.get("universe_count"), covered_count=raw.get("covered_count"),
            sectors=tuple(SectorFlowRow.from_dict(item) for item in sectors_raw),
        )


@dataclass
class _Bucket:
    sector: str
    sector_code: str
    boards: set[str] = field(default_factory=set)
    foreign_net: float = 0.0
    institution_net: float = 0.0
    symbol_count: int = 0
    covered_count: int = 0


def _board_fields(bucket: _Bucket) -> dict[str, str | None]:
    """한 업종코드의 보드 — 종목들의 분류 ``market`` 이 하나일 때만 그 값, 아니면 None + 사유."""
    if len(bucket.boards) == 1:
        return {"board": next(iter(bucket.boards)), "board_blank_reason": None}
    if not bucket.boards:
        return {"board": None, "board_blank_reason": "분류 행에 시장(market) 없음"}
    seen = "·".join(sorted(bucket.boards))
    return {
        "board": None,
        "board_blank_reason": f"업종코드 {bucket.sector_code} 종목들의 시장이 갈림({seen}) — 보드를 고르지 않음",
    }


def aggregate_sector_flow(
    *,
    market: str,
    data_date: str,
    asof: str,
    taxonomy: KisSectorTaxonomy,
    flows: Mapping[str, InvestorFlowDay],
    source_unit: str = "KIS_TR_PBMN",
) -> SectorFlowSnapshot:
    """종목별 투자자 순매수를 업종 축으로 합산한다(순수 함수·look-ahead 없음).

    분류된 종목(``sector`` 비고 없음)만 유니버스로 센다. ``flows`` 에서 **``data_date`` 와 일치하는
    완성일** flow 만 합산에 반영한다 — 결측·다른 날짜는 0 으로 둔갑시키지 않고 covered 에서 제외한다.
    반환 sectors 는 ``total_net`` 내림차순(순유입 큰 섹터 먼저). 각 행의 ``board`` = 그 업종코드 종목들의
    분류 ``market`` — 모두 같을 때만 싣고, 갈리면 None + 사유(모듈 설명 참고).
    """
    _yyyy_mm_dd(data_date, "data_date")
    buckets: dict[str, _Bucket] = {}
    for code, row in taxonomy.rows.items():
        if not row.sector or row.blank_reason:
            continue  # 업종 미부여 — 존재하지 않는 섹터를 만들지 않는다
        bucket = buckets.get(row.sector_code)
        if bucket is None:
            bucket = _Bucket(sector=row.sector, sector_code=row.sector_code)
            buckets[row.sector_code] = bucket
        bucket.symbol_count += 1
        if row.market:
            bucket.boards.add(row.market)
        flow = flows.get(code)
        if flow is not None and flow.date == data_date.replace("-", ""):
            if not (math.isfinite(flow.foreign_net) and math.isfinite(flow.inst_net)):
                continue  # 비유한 flow 는 합산 오염 — covered 에서도 제외(정직)
            bucket.foreign_net += flow.foreign_net
            bucket.institution_net += flow.inst_net
            bucket.covered_count += 1
    sectors = tuple(
        SectorFlowRow(
            sector=bucket.sector,
            sector_code=bucket.sector_code,
            foreign_net=bucket.foreign_net,
            institution_net=bucket.institution_net,
            total_net=bucket.foreign_net + bucket.institution_net,
            symbol_count=bucket.symbol_count,
            covered_count=bucket.covered_count,
            **_board_fields(bucket),
        )
        for bucket in buckets.values()
    )
    sectors = tuple(sorted(sectors, key=lambda item: item.total_net, reverse=True))
    return SectorFlowSnapshot(
        market=market,
        data_date=data_date,
        asof=asof,
        source_unit=source_unit,
        sectors=sectors,
        universe_count=sum(bucket.symbol_count for bucket in buckets.values()),
        covered_count=sum(bucket.covered_count for bucket in buckets.values()),
    )


__all__ = [
    "SECTOR_FLOW_SCHEMA_VERSION",
    "SectorFlowError",
    "SectorFlowRow",
    "SectorFlowSnapshot",
    "aggregate_sector_flow",
]
