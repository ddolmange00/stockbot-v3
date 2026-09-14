"""reject_tracker — over-filter measurement (Phase 1-B P0).

측정 좌표계만 담는다(체결가능성은 P1):
- "스캐너가 잡을 수 있었던 종목을 버렸나"를 reject_time 이후 forward 가격으로 측정.
- 단일 reject_reason 금지 → gate chain 전체 기록(사유별 회수가능량 분리).
- universe baseline 동반 기록(분모 없는 MISSED율은 무의미).
- look-ahead 차단: forward window는 reject_time 이후 bar만.
- 순수 코어 + 주입형 bar provider seam. 라이브 KIS 분봉 어댑터는 거래일 probe 후 배선.

engine/measurement/reject_tracker (11_measurement_promotion). 발굴 스캔이 소비.
"""
from __future__ import annotations

from stockbot.learning.measurement.reject_tracker.baseline import (
    SymbolForward,
    compute_baseline,
    did_hit,
)
from stockbot.learning.measurement.reject_tracker.forward import (
    compute_eod,
    compute_forward_windows,
)
from stockbot.learning.measurement.reject_tracker.models import (
    Gate,
    GateOutcome,
    GateResult,
    RejectRecord,
    RejectVerdict,
    UniverseBaseline,
    Verdict,
    VerdictParams,
    VerdictSource,
)
from stockbot.learning.measurement.reject_tracker.recorder import GateChainRecorder
from stockbot.learning.measurement.reject_tracker.report import (
    GateReport,
    P0Report,
    build_report,
)
from stockbot.learning.measurement.reject_tracker.verdict import (
    decisive_upside,
    judge,
)

__all__ = [
    "Gate",
    "GateChainRecorder",
    "GateOutcome",
    "GateReport",
    "GateResult",
    "P0Report",
    "RejectRecord",
    "RejectVerdict",
    "SymbolForward",
    "UniverseBaseline",
    "Verdict",
    "VerdictParams",
    "VerdictSource",
    "build_report",
    "compute_baseline",
    "compute_eod",
    "compute_forward_windows",
    "decisive_upside",
    "did_hit",
    "judge",
]
