"""MarketContext — scan-level 시장 환경 객체 (flow/03 market_context 통합 레이어).

설계 SSOT = flow/03/plan/00_layer_design.md.
★ per-stock 천장(매물대/상한가)은 specialist에 유지(byte-identity) — 이 객체는 scan-level
"시장 환경"만 담는다. board(KOSPI/KOSDAQ)별 독립 sub-state + composite LABEL(gate 아님).
hard_block은 거래소 객관 거래불가 4종만 — 하락장/패닉은 차단하지 않는다(대표님 결정 Q3:
"하락장 = 장기 지지선에서 우량주 담을 기회"). 공유 1차요소(discord 생산·trader 소비)라
common 승격(architecture.md 정합·단방향 base).
"""

from __future__ import annotations

import math
from dataclasses import asdict, dataclass, field

BOARDS = frozenset({"KOSPI", "KOSDAQ"})
HARD_BLOCK_REASONS = frozenset(
    {"circuit_breaker", "sidecar", "market_closed", "data_quality_fail"}
)


@dataclass(frozen=True)
class ThemeHeat:
    """핫테마 1개. 2단계 theme_heat sub-state에서 채움(1차 PR=breadth만, 빈 튜플).

    명세 = flow/03/research/theme_momentum.md (거래대금 HHI·breadth·대장주 지속성·crowding).
    """

    theme: str
    turnover_hhi: float | None = None
    breadth_up_pct: float | None = None
    leader: str | None = None
    crowding: float | None = None


@dataclass(frozen=True)
class HardBlock:
    """거래소 객관 '거래불가' — 4종만. confirmed-panic/하락장은 제외(대표님 Q3: 차단 안 함)."""

    reason: str  # circuit_breaker | sidecar | market_closed | data_quality_fail
    board: str | None  # 해당 board (전시장이면 None)
    detail: str


@dataclass(frozen=True)
class BoardContext:
    """board(KOSPI|KOSDAQ) 1개의 시장맥락. 각 sub-state 독립(결손=None, data-honest)."""

    # microstructure: probe/provider 미가용 = "unknown"(≠"normal"). unknown을 normal로 접으면
    # hard_block 판정이 fail-open(설계 §0.2 불변식 ⑥ data-honest).
    microstructure: str  # unknown | normal | VI_cluster | sidecar | circuit_breaker
    confidence: float  # 0.0~1.0 (결손 sub-state 비율로 하향)
    trend_state: str | None = None  # bull | sideways | bear
    volatility_state: str | None = None  # calm | normal | elevated | panic
    breadth_state: str | None = None  # broad_strength|narrow_strength|broad_weakness|washout_rebound
    kr_flow_state: str | None = None  # foreign_accum | foreign_distrib | neutral
    flow_asof_session: str | None = None  # latest completed investor-flow session (YYYY-MM-DD)
    flow_source: str | None = None  # actual board provider selected for this series (kis|krx)
    sector_leaders: tuple[str, ...] = ()
    rotation_regime: str | None = None  # rotating | stable
    theme_hot: tuple[ThemeHeat, ...] = ()
    composite_regime: str | None = None  # 후처리 LABEL only (gate 아님)
    # numeric 부속 (cohort 축·soft delta용, 전부 optional·결손 None):
    above_ma200_pct: float | None = None
    advance_decline_ratio: float | None = None
    concentration_hhi: float | None = None  # 쏠림 (effective_leaders = 1/HHI)
    index_up_breadth_down: bool | None = None  # "지수↑·종목↓" 플래그
    foreign_net_z20: float | None = None
    vkospi: float | None = None
    # raw regime metrics (provenance 동결 — state별 forward verdict 측정용; market_regime.TrendMetrics/
    # VolMetrics/KrFlowMetrics.to_dict). label(trend_state/volatility_state/kr_flow_state)과 별개로 원자료
    # 보존(원칙 G·research §5).
    trend_metrics: dict | None = None
    vol_metrics: dict | None = None
    flow_metrics: dict | None = None
    # 다층 국면(owner 2026-07-19): 장기 trend_state x 단기 방향 → 행동 자세 라벨. trend "bull" 단독
    # 노출이 급락장에서 "강세 추격" 오독을 만드는 것을 분리 서사로 차단(표시/브리핑 soft 축 —
    # 랭킹·게이트 무영향). posture ∈ market_regime._POSTURE_MATRIX 값 | None(미산출 honest).
    posture: str | None = None
    posture_metrics: dict | None = None


@dataclass(frozen=True)
class MarketContext:
    """scan-level 시장 환경 (board별). flow/03 단일 레이어.

    provenance.market_context(dict)로 직렬화돼 후보 파일에 동행 — ★ 기존 provenance.market_regime
    (str) 필드는 무변경(RG-M1 breadth_cohort 보존). 이 객체는 그 superset.
    """

    # asof_session = scan trading_date. ⚠️ breadth 등 일부 sub-state 는 직전 완료 세션 데이터일 수
    # 있어 per-sub-state anchor 는 2단계(provider anchor 노출 후) — 현 provenance-only·미소비라
    # 정합성만 영향(Codex MAJOR-1). breadth anchor 정확화 = MarketBreadthSnapshot.asof 필드 추가 후.
    asof_session: str
    computed_at_utc: str
    kospi: BoardContext
    kosdaq: BoardContext
    cross_board_divergence_20d: float | None = None
    data_sources: dict[str, str] = field(default_factory=dict)  # data-honest: 결손은 키 부재
    hard_block: HardBlock | None = None  # None=거래가능 / not-None=거래소 객관 차단
    # SH-8.16(owner 2026-07-22): 레짐을 아예 못 만든 이유(breadth·지수·수급 입력이 전부 결손). None=
    # 정상 산출(적어도 한 축은 실값). not-None = "빈 껍데기"가 아니라 "왜 비었는지" — 표면/관측이
    # 껍데기와 진짜 산출을 구별하게 한다(to_dict 는 None 이면 생략 → 정상 case byte-identical).
    blank_reason: str | None = None

    def to_dict(self) -> dict:
        """provenance 직렬화용 (provenance.market_context = 이 dict). 결정론.

        trend_metrics/vol_metrics 는 None 일 때 board dict 에서 생략 — index regime 미배선(1차) 시
        stage-1(breadth-only) 직렬화와 byte-identical 유지(candidate provenance None-drop 패턴 일관,
        Codex MAJOR). 값이 있을 때만(2단계 index 배선) 직렬화 payload 에 등장.
        """
        d = asdict(self)
        for board_key in ("kospi", "kosdaq"):
            bd = d.get(board_key)
            if isinstance(bd, dict):
                for mk in ("trend_metrics", "vol_metrics", "flow_metrics"):
                    if bd.get(mk) is None:
                        bd.pop(mk, None)
                for key in ("flow_asof_session", "flow_source"):
                    if bd.get(key) is None:
                        bd.pop(key, None)
        # SH-8.16: blank_reason 은 None(정상 산출)일 때 생략 → breadth-only/정상 case byte-identical.
        if d.get("blank_reason") is None:
            d.pop("blank_reason", None)
        return d

    @classmethod
    def from_dict(cls, d: dict) -> MarketContext:
        """provenance round-trip (2단계 cohort consumer). tolerant — 결손/미지 필드는 default."""
        return cls(
            asof_session=str(d.get("asof_session", "")),
            computed_at_utc=str(d.get("computed_at_utc", "")),
            kospi=_board_from_dict(d.get("kospi")),
            kosdaq=_board_from_dict(d.get("kosdaq")),
            cross_board_divergence_20d=_opt_float(d.get("cross_board_divergence_20d")),
            data_sources=(
                {str(k): str(v) for k, v in d["data_sources"].items()}
                if isinstance(d.get("data_sources"), dict)
                else {}
            ),
            hard_block=_hard_block_from_dict(d.get("hard_block")),
            blank_reason=(
                str(d["blank_reason"]) if isinstance(d.get("blank_reason"), str) else None
            ),
        )


_THEME_FIELDS = ("theme", "turnover_hhi", "breadth_up_pct", "leader", "crowding")
_BOARD_SCALAR_FIELDS = (
    "microstructure",
    "confidence",
    "trend_state",
    "volatility_state",
    "breadth_state",
    "kr_flow_state",
    "flow_asof_session",
    "flow_source",
    "rotation_regime",
    "composite_regime",
    "posture",
    "above_ma200_pct",
    "advance_decline_ratio",
    "concentration_hhi",
    "index_up_breadth_down",
    "foreign_net_z20",
    "vkospi",
)


def _opt_float(v: object) -> float | None:
    # finite only — non-finite(nan/inf)는 None. 'None=산출 불가 정직' 계약 + trade_journal._opt_float 정합
    # (deep-review drift trap): 2단계 cohort 소비자가 nan/inf 로 regime-sliced aggregate 를 오염하는 것 차단.
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        return None
    return float(v)


def _theme_from_dict(t: object) -> ThemeHeat | None:
    if not isinstance(t, dict) or not isinstance(t.get("theme"), str):
        return None
    return ThemeHeat(**{k: t[k] for k in _THEME_FIELDS if k in t})


def _board_from_dict(bd: object) -> BoardContext:
    src = bd if isinstance(bd, dict) else {}
    kwargs = {k: src[k] for k in _BOARD_SCALAR_FIELDS if k in src}
    kwargs.setdefault("microstructure", "unknown")
    kwargs.setdefault("confidence", 0.0)
    # tolerant: malformed(비-iterable) sector_leaders/theme_hot 은 빈 튜플(Codex MAJOR — int 면 TypeError).
    raw_leaders = src.get("sector_leaders")
    leaders = tuple(str(x) for x in raw_leaders) if isinstance(raw_leaders, (list, tuple)) else ()
    raw_themes = src.get("theme_hot")
    themes = (
        tuple(th for th in (_theme_from_dict(t) for t in raw_themes) if th is not None)
        if isinstance(raw_themes, (list, tuple))
        else ()
    )
    tm = src.get("trend_metrics")
    vm = src.get("vol_metrics")
    fm = src.get("flow_metrics")
    pm = src.get("posture_metrics")
    return BoardContext(
        sector_leaders=leaders,
        theme_hot=themes,
        trend_metrics=tm if isinstance(tm, dict) else None,
        vol_metrics=vm if isinstance(vm, dict) else None,
        flow_metrics=fm if isinstance(fm, dict) else None,
        posture_metrics=pm if isinstance(pm, dict) else None,
        **kwargs,
    )


def _hard_block_from_dict(hb: object) -> HardBlock | None:
    if not isinstance(hb, dict):
        return None
    reason = hb.get("reason")
    # ★ 허용값(거래소 객관 4종)만 — 잘못된 reason 으로 trader 가 거짓 차단되지 않게(Codex MAJOR).
    if reason not in HARD_BLOCK_REASONS:
        return None
    return HardBlock(reason=reason, board=hb.get("board"), detail=str(hb.get("detail", "")))
