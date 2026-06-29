"""Factor snapshot — full ranked 후보의 per-factor 측정값 캡처 (flow/04 day/swing 스코어링 S0).

candidate.v1 JSON과 별개의 **scanner-private 측정 채널**. full ranked(accepted + quota-cut)의 일관된
factor 값을 forward return과 join 가능케 하는 substrate 토대다. 기존 reject record snapshot은
quota-cut(top_n 밖)만 담고 accepted(top_n 안)는 candidate 파일에 scout 성분 분해가 없어, full ranked
전체의 per-factor IC 측정이 불가능했다(설계 §2·Codex 검수). S0는 기존 측정값(scout 성분 + 종가강도)을
적재하고, **S1부터 `SpecialistVote.raw_factors`(intraday/execution_strength 등 per-signal raw)를 병합 적재**한다.

trade-inert(원칙 G): 랭킹/write/reject에 무영향·가산·측정 전용. None(신호 부재)은 날조 금지로 omit
(reject record snapshot 선례).
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field
from typing import Any


@dataclass(frozen=True)
class FactorSnapshot:
    """한 후보의 factor 측정 스냅샷 (full ranked 단위, forward-IC join 키 포함)."""

    symbol: str
    rank: int                       # rank() 부여 1..N (top_n 절단 전 full ranked 위치)
    run_id: str                     # scan 식별자 (forward join 키)
    asof: str                       # ISO8601 scan 시각 = forward window 기준점
    selection_policy: str           # 정렬 정책 식별자 (scout_score_v0)
    scout_score: float
    rvol_score: float
    level_proximity_score: float
    scan_profile: str | None = None
    close_range_position: float | None = None  # 0(저가)~1(고가) 마감, 신호 부재 None
    range_expansion_atr: float | None = None   # 당일 레인지 / ATR14, 신호 부재 None
    raw_factors: dict[str, float] = field(default_factory=dict)  # S1: per-signal raw(specialist 병합·정규화 X)

    def to_dict(self) -> dict[str, Any]:
        """영속용 직렬화. None(신호 부재)은 omit(날조 금지 — reject snapshot 선례)."""
        d: dict[str, Any] = {
            "symbol": self.symbol,
            "rank": self.rank,
            "run_id": self.run_id,
            "asof": self.asof,
            "selection_policy": self.selection_policy,
            "scout_score": self.scout_score,
            "rvol_score": self.rvol_score,
            "level_proximity_score": self.level_proximity_score,
        }
        if self.scan_profile is not None:
            d["scan_profile"] = self.scan_profile
        if self.close_range_position is not None:
            d["close_range_position"] = self.close_range_position
        if self.range_expansion_atr is not None:
            d["range_expansion_atr"] = self.range_expansion_atr
        if self.raw_factors:
            d["raw_factors"] = dict(self.raw_factors)
        return d


# reject_sink(RejectSink) 동형 — orchestrator(scan_orchestrator)가 sink 주입 시 full-ranked
# 스냅샷을 now_iso 게이트 + fail-soft 안에서 흘려보낸다. production 배선: durable 스캔 경로의
# run_scan_once 가 factor_snapshot_dir 를 받으면 build_jsonl_factor_snapshot_sink 로 sink 를
# 만들어 주입한다(거래 코호트=shared/factor_snapshots, 측정 M-INTAKE=shared/measurement_factor_snapshots
# 로 universe basis 별 분리). on-demand /scan 은 dir 미주입=no-op. 누적된 snapshot 의 forward-IC
# 소비자(S4)는 봇 가동·forward 데이터 후 착수(measure-first·원칙 G).
FactorSnapshotSink = Callable[[FactorSnapshot], None]
