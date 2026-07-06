"""첫 5분 거래량 측정 원장 (S01-Q3 · future v2 RVOL 14d warm-up substrate · writer-only).

09:06 인트라데이 스캔이 intraday-eligible 심볼당 1줄을 ``first5m_volume-<date>.jsonl`` 로 append 한다
(append-only 측정 원장·멱등 불요). 소비자 = 미래 v2 RVOL(첫5분 거래량의 14일 평균 대비 비율)이며 이번엔
writer 만 배선한다. sink 패턴은 ``factor_snapshot`` 동형 — orchestrator 가 sink 주입 시 fail-soft 격리로
per-symbol 행을 흘려보낸다(측정 sink 실패가 candidate production 을 막지 않게).

trade-inert(원칙 G): 랭킹/write/reject 무영향·가산·측정 전용.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

# KR 09:00 첫봉의 시가 동시호가 물량 포함 여부 — 2026-07-06 장중 probe 실측 확정
# (scripts/probe_kis_auction_firstbar.py: J 계열 Σ분봉≈acml_vol[결손 0.25~-2.9%]·첫봉 vol 4~8x 중앙값
# 스파이크 3종목 일치 → 동시호가 체결량이 09:00 봉에 귀속된다). stck_cntg_hour=봉 시작 라벨도 동시 확정.
# 근거 박제 = flow/13_strategies/S01_orb/research/01_kr_specifics.md Q5.
KR_AUCTION_IN_FIRST_BAR: bool = True


@dataclass(frozen=True)
class First5mVolumeRow:
    """한 심볼의 첫5분 거래량 원장 행 ((거래일 x 심볼) 1줄; 거래일은 파일명 파티션이 담는다)."""

    symbol: str
    vol_5m: float                       # 정규세션 [09:00, 09:05) 거래량 합(intraday._first5m_volume)
    run_id: str | None = None           # scan 식별자(traceability·V2 추적불가 사고 대응). None=미배선이면 omit.
    # 09:00 첫봉이 시가 동시호가 물량을 포함하는지 여부. dataclass 기본값 = None(미상 — 미실측 시장/경로의
    # honest 값). KR 생산 경로(scan_orchestrator)는 KR_AUCTION_IN_FIRST_BAR(probe 실측 True)를 명시 주입.
    # RVOL 소비자는 None 을 '미상'으로 보고 첫봉 보정을 보류한다.
    auction_in_first_bar: bool | None = None

    def to_dict(self) -> dict[str, Any]:
        """영속용 직렬화. ``auction_in_first_bar`` 는 None 이어도 항상 실어 필드 존재를 명시(측정 계약)."""
        d: dict[str, Any] = {
            "symbol": self.symbol,
            "vol_5m": self.vol_5m,
            "auction_in_first_bar": self.auction_in_first_bar,
        }
        if self.run_id is not None:
            d["run_id"] = self.run_id
        return d


# factor_snapshot 의 FactorSnapshotSink 동형. orchestrator(scan_orchestrator)가 sink 주입 시 intraday-eligible
# 후보의 vol_5m raw 를 이 sink 로 흘려보낸다(fail-soft 격리 안에서). production 배선: run_scan_once 가
# first5m_volume_dir 를 받으면 build_jsonl_first5m_volume_sink 로 sink 를 만들어 주입한다. on-demand /scan 은
# dir 미주입 = no-op.
First5mVolumeSink = Callable[[First5mVolumeRow], None]
