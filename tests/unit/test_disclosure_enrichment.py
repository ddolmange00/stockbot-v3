"""DART 부정공시 soft-tag enrichment (T6d)."""
from __future__ import annotations

from dataclasses import asdict

from stockbot.markets.kr.signals.dart_disclosure import (
    DisclosureRecord,
    assess_recent_disclosures,
)
from stockbot.markets.kr.sources.dart_governance_events import (
    KIND_DILUTION_CONVERTIBLE_BOND,
    KIND_DILUTION_RIGHTS_OFFERING,
    KIND_INSIDER_TRADE,
    KIND_MAJOR_HOLDER_CHANGE,
    KIND_TREASURY_DISPOSAL,
)
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
)
from stockbot.strategies.ranking.candidate_ranker import rank
from stockbot.strategies.signals.enrich import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_WARN_RISK,
    disclosure_vote,
    enrich_disclosure,
)
from stockbot.strategies.signals.enrich.fundamentals import (
    _GOVERNANCE_KIND_TAGS,
    GOVERNANCE_TAGS,
    TAG_DISCLOSURE_BONUS,
    TAG_DISCLOSURE_BUYBACK,
    TAG_DISCLOSURE_CONTRACT,
    TAG_GOVERNANCE_CONVERTIBLE_ISSUE,
    TAG_GOVERNANCE_EQUITY_ISSUE,
    TAG_GOVERNANCE_INSIDER_FILING,
    TAG_GOVERNANCE_MAJOR_HOLDER_CHANGE,
    TAG_GOVERNANCE_TREASURY_DISPOSAL,
    governance_vote,
)


def _assess(report_nm: str, as_of: str = "20260605"):
    return assess_recent_disclosures([DisclosureRecord(report_nm, rcept_dt=as_of)], as_of=as_of)


def test_block_disclosure_emits_block_tag():
    v = disclosure_vote(_assess("주요사항보고서(횡령ㆍ배임혐의발생)"))
    assert v is not None
    assert v.votes == [TAG_DISCLOSURE_BLOCK_RISK]
    assert v.family_scores == {}        # soft tag: 랭킹 무영향
    # P0-3: block 등급만 risk_flags 운반(ranker 병합 → RiskEngine DISCLOSURE_RISK hard block)
    assert v.risk_flags == ["disclosure_block"]
    assert v.engine_name == "dart_disclosure"


def test_warn_disclosure_emits_warn_tag():
    v = disclosure_vote(_assess("유상증자결정"))
    assert v is not None
    assert v.votes == [TAG_DISCLOSURE_WARN_RISK]
    assert v.risk_flags == []   # warn 등급은 tag-only(무접촉) — risk_flags 미운반


def test_clear_disclosure_carries_no_risk_flags():
    v = disclosure_vote(_assess("단일판매ㆍ공급계약체결"))
    assert v is not None
    assert v.risk_flags == []


def test_neutral_disclosure_is_clear():
    # deep-review 2026-06-11: 평가됨+부정공시 없음 → DISCLOSURE_CLEAR(provenance), None(미평가) 아님
    assert disclosure_vote(_assess("정기주주총회결과")).votes == [TAG_DISCLOSURE_CLEAR]


# ── I1 호재 태그(best_positive 표면화·평가 evidence 태그는 유지) ─────────────────────
def test_positive_disclosure_emits_contract_tag_plus_clear():
    v = disclosure_vote(_assess("단일판매ㆍ공급계약체결"))
    assert v.votes == [TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_CONTRACT]  # 평가 evidence + 호재
    assert v.family_scores == {} and v.risk_flags == []               # measure-then-weight·비차단


def test_buyback_and_bonus_tags():
    assert disclosure_vote(_assess("주요사항보고서(자기주식취득결정)")).votes == [
        TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_BUYBACK]
    assert disclosure_vote(_assess("주요사항보고서(무상증자결정)")).votes == [
        TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_BONUS]


def test_buyback_termination_no_positive_tag():
    # ★latent 오탐: 신탁 해지(매집 종료)는 호재 태그 미부착.
    assert disclosure_vote(_assess("주요사항보고서(자기주식취득신탁계약해지결정)")).votes == [TAG_DISCLOSURE_CLEAR]


def test_positive_tag_coexists_with_warn():
    # 악재(유증 warn) + 호재(자사주) 동시 → warn 태그 + 호재 태그 병기.
    a = assess_recent_disclosures([
        DisclosureRecord("유상증자결정", "20260605"),
        DisclosureRecord("주요사항보고서(자기주식취득결정)", "20260605"),
    ], as_of="20260605")
    v = disclosure_vote(a)
    assert v.votes == [TAG_DISCLOSURE_WARN_RISK, TAG_DISCLOSURE_BUYBACK]


def test_none_assessment_is_none():
    # assessment None(미평가/데이터 부재) → None(omit) — 평가됨+깨끗(CLEAR)과 구분
    assert disclosure_vote(None) is None


def test_reversed_disclosure_is_clear():
    # "거래정지 해제"(호재)는 중화 → 부정 태그 없음 = 평가됨+깨끗 → CLEAR
    assert disclosure_vote(_assess("매매거래정지 해제 안내")).votes == [TAG_DISCLOSURE_CLEAR]


class _FakeDisclosureProvider:
    def __init__(self, assessment):
        self._a = assessment

    def get_disclosure_risk(self, symbol):
        return self._a


def test_enrich_with_provider_attaches_tag():
    a = _assess("상장폐지 사유 발생")
    votes = enrich_disclosure("005930", disclosure_provider=_FakeDisclosureProvider(a))
    assert len(votes) == 1
    assert votes[0].votes == [TAG_DISCLOSURE_BLOCK_RISK]
    assert votes[0].risk_flags == ["disclosure_block"]


def test_enrich_no_provider_is_empty():
    assert enrich_disclosure("005930") == []


def test_enrich_provider_returns_none_is_empty():
    # 매핑/조회 실패(None) → omit(honest)
    assert enrich_disclosure("005930", disclosure_provider=_FakeDisclosureProvider(None)) == []


# ---------------------------------------------------------------------------
# S12-e DART 거버넌스 이벤트 태그 — 가중 0 관측축(랭킹·진입 무접촉)
# ---------------------------------------------------------------------------


class _GovernanceProvider(_FakeDisclosureProvider):
    """disclosure provider 가 **선택적으로** 노출하는 거버넌스 seam(라이브 = _WindowedDisclosure)."""

    def __init__(self, assessment, kinds):
        super().__init__(assessment)
        self._kinds = kinds

    def get_governance_tags(self, symbol):
        return self._kinds


def test_governance_vote_maps_kinds_one_to_one_and_stays_weightless():
    vote = governance_vote([
        KIND_MAJOR_HOLDER_CHANGE, KIND_TREASURY_DISPOSAL, KIND_DILUTION_RIGHTS_OFFERING,
    ])

    assert vote.engine_name == "dart_governance"
    # 출력 순서는 태그 선언 순(결정론) — 입력 순서와 무관하다.
    assert vote.votes == [
        TAG_GOVERNANCE_TREASURY_DISPOSAL,
        TAG_GOVERNANCE_EQUITY_ISSUE,
        TAG_GOVERNANCE_MAJOR_HOLDER_CHANGE,
    ]
    # 가중 0 계약: family/risk/playbook 어디에도 손대지 않는다.
    assert vote.family_scores == {} and vote.risk_flags == [] and vote.allowed_playbooks == []
    assert vote.key_levels == {} and vote.activation_conditions == []


def test_governance_vote_omits_when_there_is_nothing_evaluated_or_nothing_known():
    assert governance_vote(None) is None      # 미평가(매핑/조회 실패·예산 소진)
    assert governance_vote(()) is None        # 평가됨 + 창 안 이벤트 없음
    assert governance_vote(["NO_SUCH_KIND"]) is None   # 모르는 종류를 태그로 발명하지 않는다


def test_governance_tags_cover_exactly_the_provider_kinds_that_are_wired():
    """태그는 provider 의 이벤트 종류 코드에 1:1 — 발명도, 조용한 누락도 없다."""
    from stockbot.markets.kr.sources import dart_governance_events as gov

    provider_kinds = {
        value for name, value in vars(gov).items()
        if name.startswith("KIND_") and isinstance(value, str)
    }
    mapped = {kind for kind, _tag in _GOVERNANCE_KIND_TAGS}
    assert mapped <= provider_kinds
    # 배선하지 않은 하나는 자사주 **취득**뿐이고, 그 사건은 DISCLOSURE_BUYBACK 이 이미 태깅한다.
    assert provider_kinds - mapped == {gov.KIND_TREASURY_ACQUISITION}
    assert len(set(GOVERNANCE_TAGS)) == len(GOVERNANCE_TAGS) == len(_GOVERNANCE_KIND_TAGS)


def test_enrich_adds_a_separate_governance_vote_next_to_the_disclosure_vote():
    provider = _GovernanceProvider(_assess("현금배당 결정"), (KIND_TREASURY_DISPOSAL,))
    votes = enrich_disclosure("005930", disclosure_provider=provider)

    assert [v.engine_name for v in votes] == ["dart_disclosure", "dart_governance"]
    assert votes[0].votes == [TAG_DISCLOSURE_CLEAR]
    assert votes[1].votes == [TAG_GOVERNANCE_TREASURY_DISPOSAL]


def test_enrich_keeps_the_governance_axis_when_the_disclosure_axis_is_unevaluated():
    """공시 판정이 omit(None)이어도 거버넌스 사실까지 같이 지우지 않는다."""
    provider = _GovernanceProvider(None, (KIND_INSIDER_TRADE,))
    votes = enrich_disclosure("005930", disclosure_provider=provider)

    assert [v.engine_name for v in votes] == ["dart_governance"]
    assert votes[0].votes == [TAG_GOVERNANCE_INSIDER_FILING]


def test_enrich_without_the_governance_seam_is_byte_identical_to_before():
    a = _assess("상장폐지 사유 발생")
    legacy = enrich_disclosure("005930", disclosure_provider=_FakeDisclosureProvider(a))
    wired_but_empty = enrich_disclosure(
        "005930", disclosure_provider=_GovernanceProvider(a, None)
    )
    assert legacy == wired_but_empty
    assert [v.engine_name for v in legacy] == ["dart_disclosure"]


def _bar(symbol: str) -> BarData:
    return BarData(
        symbol=symbol, trading_date="2026-09-04", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _scored(symbol: str, scout_score: float, votes):
    scout = ScoutResult(symbol=symbol, bar=_bar(symbol), scout_score=scout_score,
                        rvol_score=scout_score, level_proximity_score=scout_score)
    return ScoredCandidate(
        classified=ClassifiedCandidate(scout=scout, candidate_types=["SWING_BREAKOUT"]),
        specialist_votes=list(votes),
    )


def test_governance_tags_reach_engine_votes_without_moving_the_ranking():
    """뮤테이션 락: 이벤트를 주입하면 **거버넌스 태그만** 늘고 순위·점수·family·플래그는 불변."""
    def book(governance):
        return [
            _scored("005930", 70.0, [disclosure_vote(_assess("현금배당 결정")), *governance[0]]),
            _scored("000660", 60.0, [disclosure_vote(_assess("현금배당 결정")), *governance[1]]),
            _scored("035420", 50.0, [disclosure_vote(_assess("현금배당 결정")), *governance[2]]),
        ]

    before = rank(book([[], [], []]))
    after = rank(book([
        [governance_vote([KIND_TREASURY_DISPOSAL, KIND_DILUTION_CONVERTIBLE_BOND])],
        [governance_vote([KIND_MAJOR_HOLDER_CHANGE])],
        [],
    ]))

    symbols = [r.scored.classified.scout.symbol for r in before]
    assert symbols == [r.scored.classified.scout.symbol for r in after]
    assert [r.rank for r in before] == [r.rank for r in after]

    added = []
    for old, new in zip(before, after, strict=True):
        old_fields, new_fields = asdict(old), asdict(new)
        # ``scored`` 는 입력(주입한 vote 자체)이라 당연히 다르다 — 심볼 동일성은 위에서 확인했다.
        old_fields.pop("scored")
        new_fields.pop("scored")
        old_votes = old_fields.pop("engine_votes")
        new_votes = new_fields.pop("engine_votes")
        delta = [tag for tag in new_votes if tag in set(GOVERNANCE_TAGS)]
        # 거버넌스 태그를 걷어내면 나머지 태그 목록이 순서까지 그대로다(파생 태그 포함).
        assert [tag for tag in new_votes if tag not in set(GOVERNANCE_TAGS)] == old_votes
        added.append(delta)
        assert old_fields == new_fields   # rank·점수·family_scores·risk_flags·playbook 전부 동일

    assert added == [
        [TAG_GOVERNANCE_TREASURY_DISPOSAL, TAG_GOVERNANCE_CONVERTIBLE_ISSUE],
        [TAG_GOVERNANCE_MAJOR_HOLDER_CHANGE],
        [],
    ]
    assert TAG_DISCLOSURE_CLEAR in asdict(before[0])["engine_votes"]


def test_governance_tags_grant_no_playbook_and_no_risk_flag():
    with_tags = rank([_scored("005930", 70.0, [
        governance_vote([KIND_DILUTION_RIGHTS_OFFERING, KIND_INSIDER_TRADE]),
    ])])[0]
    without = rank([_scored("005930", 70.0, [])])[0]

    assert [t for t in with_tags.engine_votes if t in set(GOVERNANCE_TAGS)] == [
        TAG_GOVERNANCE_EQUITY_ISSUE, TAG_GOVERNANCE_INSIDER_FILING,
    ]
    assert with_tags.allowed_playbooks == without.allowed_playbooks == []
    assert with_tags.risk_flags == without.risk_flags == []
    # 가중 0: 플레이북 채점·정렬 점수가 vote 유무와 무관하게 같다.
    assert with_tags.playbook_score == without.playbook_score
    assert with_tags.score_breakdown == without.score_breakdown
    assert with_tags.context_score == without.context_score
