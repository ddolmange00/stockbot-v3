"""trade/strategy/signal_contract.py — Signal(A2) 표준화 계약 레이어 (S3 SL3·판정 D3-5).

차용: virattt/ai-hedge-fund `v2/signals/base.py` (61k★·MIT) — flow_V2/02_external_ideas.md §1-A2.
판정 근거: flow_V2/05_S3_strategy_core/research.md §2 D3-5 (**임의 상수 0 — 새 conviction prior 도입 금지**).

역할 = 이질적 전략 산출(S01~S08 스페셜리스트 vote·screener cohort·랭킹 質·타이밍 결합)을 단일
계약 ``Signal`` 로 **정규화 투영**하는 상류 레이어다. 현 시점 소비자 없음이 정상 — S5 learn·US
이식·후속 랭킹 개편이 이 계약을 상류로 삼는다(계약 레이어의 물리적 앵커·테스트가 실행 커버).

크기(conviction magnitude) 원천 = **기존 산출의 재스케일 투영뿐**:
  - RankedCandidate 는 이미 산출된 ``context_score``(횡단면 mid-rank percentile 또는 fail-soft scout
    fallback·둘 다 도메인 [0, 100])를 [-1, +1] 로 **선형 재스케일**한다(50 = 중앙값 = 중립).
    이 affine 맵의 두 상수(중앙값 50·half-span 50)는 [0, 100] percentile 도메인의 **정의값**이지
    새로 만든 가중치/prior 가 아니다(D3-5: "기존 횡단면 정규화 산출을 [-1,1] 재스케일").
  - 크기 원천이 없는 **vote-only**(단일 SpecialistVote — 횡단면 batch 맥락 부재라 magnitude 산출
    불가)는 ``conviction = 0.0``(abstain·의견 없음)로 투영하고 thesis 에 태그만 나열한다.
  - **어떤 새 가중치·conviction prior 상수도 도입하지 않는다.** bullish/bearish 태그쌍
    (RS_LEADER/RS_LAGGARD · SECTOR_LEADING/SECTOR_LAGGING)은 부호(sign)의 **근거로 thesis 에 표면화
    (문서화)** 될 뿐, magnitude 를 크기 가중하지 않는다 — 부호는 context_score 재스케일(50 기준)이
    단독으로 결정한다.

views vs positions 분리(A2 원 계약 명문): ``Signal`` 은 전략의 **의견(view)** 만 담는다 — 사이징·
타이밍·손절은 하류(portfolio/execution)의 소유이며 이 계약에 **필드로 존재하지 않는다**(수량·비중·
stop 필드 부재가 계약 불변식). trade-inert(진입/체결/랭킹 무영향).
"""
from __future__ import annotations

from dataclasses import dataclass

from trade.shared.contracts.scanner_models import RankedCandidate, SpecialistVote

# conviction 계약 경계 — 의견의 부호 있는 크기.
CONVICTION_MIN = -1.0
CONVICTION_MAX = 1.0
CONVICTION_ABSTAIN = 0.0

# context_score → conviction affine 재스케일. 두 값은 context_score 도메인([0, 100] percentile/
# scout_score)의 **정의상 중앙값·half-span**이지 새 prior 상수가 아니다(D3-5). 0→-1·50→0·100→+1.
_CONTEXT_SCORE_MID = 50.0
_CONTEXT_SCORE_HALF_SPAN = 50.0


@dataclass(frozen=True)
class Signal:
    """단일 전략 의견(view)의 표준 계약. 사이징/타이밍 필드 부재 = views-vs-positions 분리 불변식."""

    conviction: float  # [-1, +1] · 0.0 = abstain(의견 없음). 부호=방향, 크기=확신도.
    thesis: str  # 사람이 읽는 근거(재스케일 수치·부호 근거 태그 나열).
    as_of: str  # date — look-ahead 계약: 이 date **이후** 데이터를 사용해 산출하지 않았음을 명시.
    source: str  # 산출 엔진/전략 식별(scan_strategy·engine_name 등).
    tags: tuple[str, ...] = ()  # 원천 vote 태그(부호 근거 포함) — 크기 가중 아님·표면화용.

    def __post_init__(self) -> None:
        if not (CONVICTION_MIN <= self.conviction <= CONVICTION_MAX):
            raise ValueError(
                f"conviction out of [-1, 1] contract: {self.conviction!r}"
            )
        if not self.as_of:
            raise ValueError("as_of (date) is required by the look-ahead contract")


def _rescale_conviction(context_score: float) -> float:
    """context_score([0, 100]) → conviction([-1, +1]) 선형 재스케일. 50=0 중립. 도메인 밖 입력은
    clamp(방어적 — mid-rank percentile/scout_score 는 [0, 100] 이나 fail-soft 경로 방호)."""
    raw = (context_score - _CONTEXT_SCORE_MID) / _CONTEXT_SCORE_HALF_SPAN
    return max(CONVICTION_MIN, min(CONVICTION_MAX, raw))


def _ranked_thesis(rc: RankedCandidate, conviction: float) -> str:
    parts = [f"context_score={rc.context_score:.1f}", f"conviction={conviction:+.3f}"]
    if rc.scan_strategy:
        parts.append(f"scan={rc.scan_strategy}")
    if rc.entry_strategy:
        parts.append(f"entry={rc.entry_strategy}")
    if rc.engine_votes:
        # 부호 근거 태그(RS_LEADER/LAGGARD 등)가 여기 표면화된다 — 문서화용·크기 가중 아님.
        parts.append(f"tags={list(rc.engine_votes)}")
    return "; ".join(parts)


def project_signal(
    obj: RankedCandidate | SpecialistVote,
    as_of: str,
    *,
    source: str | None = None,
) -> Signal:
    """이질적 산출을 ``Signal`` 계약으로 투영(재스케일만·새 상수 0). look-ahead 계약상 ``as_of``
    (date) 를 **호출부가 명시**해야 한다(RankedCandidate/SpecialistVote 는 date 를 자체 보유하지 않음).

    - RankedCandidate → conviction = context_score 재스케일([-1, +1]).
    - SpecialistVote(vote-only, 크기 원천 부재) → conviction = 0.0(abstain), thesis = 태그 나열.
    """
    if isinstance(obj, RankedCandidate):
        conviction = round(_rescale_conviction(obj.context_score), 4)
        return Signal(
            conviction=conviction,
            thesis=_ranked_thesis(obj, conviction),
            as_of=as_of,
            source=source or obj.scan_strategy or "candidate_ranker",
            tags=tuple(obj.engine_votes),
        )
    if isinstance(obj, SpecialistVote):
        # 단일 vote 는 횡단면 batch 맥락이 없어 magnitude 산출 불가 → abstain(D3-5·크기 원천 부재).
        return Signal(
            conviction=CONVICTION_ABSTAIN,
            thesis=f"abstain(vote-only, no magnitude source): votes={list(obj.votes)}",
            as_of=as_of,
            source=source or obj.engine_name,
            tags=tuple(obj.votes),
        )
    raise TypeError(f"project_signal expects RankedCandidate|SpecialistVote, got {type(obj).__name__}")
