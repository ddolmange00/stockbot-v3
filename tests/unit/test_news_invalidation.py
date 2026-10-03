"""flow/13 S0D M-6 — 보유 종목 악재 공시 즉시청산 (NEWS_INVALIDATION, shadow-first).

순수 평가기(evaluate_news_invalidation·tri-state honest) + 폴 간격 게이트(NewsDisclosureMonitor·
fail-soft) + ShadowBook 집행(consider_news_invalidation → FULL_EXIT·pending flush·재시작 생존) +
exit_reason 어휘 등록 검증. 전부 tmp_path — shared/ 무접촉.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
from stockbot.markets.kr.signals.dart_disclosure import (
    DisclosureRecord,
    assess_recent_disclosures,
)
from stockbot.position.news_invalidation import (
    DEFAULT_NEWS_CHECK_INTERVAL_SEC,
    NewsDisclosureMonitor,
    NewsInvalidationParams,
    evaluate_news_invalidation,
    positive_catalyst_severity,
)
from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

_NOW = datetime(2026, 7, 7, 1, 0, 0, tzinfo=UTC)
_TODAY = "20260707"


def _assessment(*report_names: str):
    """실 분류기(assess_recent_disclosures)를 통과시킨 fixture — 분류 계약과 드리프트 없는 입력."""
    recs = [DisclosureRecord(report_nm=nm, rcept_dt=_TODAY) for nm in report_names]
    return assess_recent_disclosures(recs, as_of=_TODAY)


# ==================== A2 positive_catalyst_severity 추출 ====================


def test_catalyst_severity_none_when_no_assessment():
    assert positive_catalyst_severity(None) is None


def test_catalyst_severity_none_when_no_positive():
    # 악재만(상폐) → best_positive None → None(호재 추출은 worst 무시).
    assert positive_catalyst_severity(_assessment("상장폐지 결정")) is None


def test_catalyst_severity_extracts_treasury():
    # 자사주취득결정 = +30(best_positive). float 로 추출.
    sev = positive_catalyst_severity(_assessment("주요사항보고서(자기주식취득결정)"))
    assert sev == 30.0


def test_catalyst_severity_picks_best_positive():
    # 공급계약(+20) + 자사주(+30) 공존 → 가장 긍정(+30).
    sev = positive_catalyst_severity(
        _assessment("단일판매ㆍ공급계약체결", "주요사항보고서(자기주식취득결정)")
    )
    assert sev == 30.0


# ==================== 순수 평가기 (tri-state honest) ====================


def test_no_data_never_fires():
    v = evaluate_news_invalidation(None, NewsInvalidationParams())
    assert v.invalidated is False
    assert v.reason_token == "no_data"
    assert v.categories == ()


def test_disabled_never_fires():
    v = evaluate_news_invalidation(
        _assessment("상장폐지 결정"), NewsInvalidationParams(enabled=False)
    )
    assert v.invalidated is False
    assert v.reason_token == "disabled"


def test_clean_no_filings_holds():
    v = evaluate_news_invalidation(_assessment(), NewsInvalidationParams())
    assert v.invalidated is False
    assert v.reason_token == "clean"


def test_positive_disclosure_holds():
    """호재(자사주취득)는 카테고리가 잡혀도 악재 화이트리스트 비매칭 → 무발동."""
    v = evaluate_news_invalidation(_assessment("자기주식취득결정"), NewsInvalidationParams())
    assert v.invalidated is False
    assert v.reason_token == "no_malaise"
    assert "treasury_acquire" in v.categories


@pytest.mark.parametrize(
    ("report_nm", "expected_cat"),
    [
        ("상장폐지 결정", "delisting"),
        ("관리종목 지정", "delisting"),
        ("횡령ㆍ배임 혐의발생", "embezzlement"),
        ("감사의견 거절", "audit_rejection"),
        ("회생절차 개시신청", "bankruptcy"),
        ("주권매매거래정지", "trading_halt"),
        ("감자결정", "capital_reduction"),
        ("유상증자결정", "rights_issue"),
        # iter6 신규(실 DART report_nm) — CB/BW 발행·불성실공시 즉시청산 편입
        ("주요사항보고서(전환사채권발행결정)", "dilutive_bond"),
        ("불성실공시법인지정예고", "unfaithful_disclosure"),
    ],
)
def test_malaise_categories_fire(report_nm, expected_cat):
    """[E4] §3-① 즉시 청산감 유형 — dart_disclosure 실재 카테고리 전건 발동(warn 등급 유증/감자 포함)."""
    v = evaluate_news_invalidation(_assessment(report_nm), NewsInvalidationParams())
    assert v.invalidated is True
    assert v.reason_token == f"news_invalidation:{expected_cat}"
    assert expected_cat in v.categories


def test_block_grade_only_suppresses_warn_grade():
    """보수 knob: require_block_grade=True 면 warn 등급(유증 -40)은 발동 억제, block 등급은 발동."""
    p = NewsInvalidationParams(require_block_grade=True)
    warn = evaluate_news_invalidation(_assessment("유상증자결정"), p)
    assert warn.invalidated is False
    assert warn.reason_token == "not_block_grade"
    block = evaluate_news_invalidation(_assessment("상장폐지 결정"), p)
    assert block.invalidated is True


def test_reversed_polarity_neutralized_no_fire():
    """가역 이벤트의 해제 공시(거래정지 해제=호재)는 분류기가 'reversed' 중화 → 무발동."""
    v = evaluate_news_invalidation(_assessment("주권매매거래정지 해제"), NewsInvalidationParams())
    assert v.invalidated is False


def test_worst_category_is_trigger_token():
    """복수 공시 시 trigger = 가장 부정(worst) 카테고리(결정론)."""
    v = evaluate_news_invalidation(
        _assessment("유상증자결정", "상장폐지 결정"), NewsInvalidationParams()
    )
    assert v.invalidated is True
    assert v.reason_token == "news_invalidation:delisting"
    assert set(v.categories) >= {"rights_issue", "delisting"}


# ==================== NewsDisclosureMonitor (폴 간격·fail-soft) ====================


class _FakeProvider:
    def __init__(self, result=None, raise_exc=False):
        self.result = result
        self.raise_exc = raise_exc
        self.calls: list[tuple[str, str, str]] = []

    def get_assessment(self, symbol, *, bgn_de, end_de):
        self.calls.append((symbol, bgn_de, end_de))
        if self.raise_exc:
            raise RuntimeError("dart down")
        return self.result


def _monitor(provider, interval=300.0):
    return NewsDisclosureMonitor(
        provider=provider, kst_date_fn=lambda _n: _TODAY, interval_sec=interval
    )


def test_monitor_first_check_polls_today_window():
    p = _FakeProvider(result=_assessment("상장폐지 결정"))
    m = _monitor(p)
    out = m.check("005930", _NOW)
    assert out is not None and out.block_entry is True
    assert p.calls == [("005930", _TODAY, _TODAY)]  # 당일 윈도우(bgn==end)


def test_monitor_interval_gates_polling():
    p = _FakeProvider(result=_assessment())
    m = _monitor(p, interval=300.0)
    assert m.check("005930", _NOW) is not None                              # 폴 1
    assert m.check("005930", _NOW + timedelta(seconds=299)) is None         # 미도래 → 미폴
    assert len(p.calls) == 1
    assert m.check("005930", _NOW + timedelta(seconds=300)) is not None     # 도래 → 재폴
    assert len(p.calls) == 2


def test_monitor_interval_is_per_symbol():
    p = _FakeProvider(result=_assessment())
    m = _monitor(p)
    m.check("005930", _NOW)
    m.check("000660", _NOW)  # 다른 심볼 — 독립 앵커
    assert len(p.calls) == 2


def test_monitor_provider_raise_is_fail_soft_and_backs_off():
    """provider 예외 → None(크래시 없음) + 시도 시각 기록(간격 내 재타격 없음 → 다음 간격 재시도)."""
    p = _FakeProvider(raise_exc=True)
    m = _monitor(p, interval=300.0)
    assert m.check("005930", _NOW) is None
    assert m.check("005930", _NOW + timedelta(seconds=10)) is None
    assert len(p.calls) == 1  # 실패도 앵커 기록 — 매 패스 재타격 금지
    assert m.check("005930", _NOW + timedelta(seconds=300)) is None
    assert len(p.calls) == 2  # 간격 후 재시도(self-heal)


def test_monitor_prune_drops_departed_symbols():
    p = _FakeProvider(result=_assessment())
    m = _monitor(p)
    m.check("005930", _NOW)
    m.check("000660", _NOW)
    m.prune({"005930"})
    m.check("000660", _NOW + timedelta(seconds=1))  # 앵커 제거됨 → 즉시 재폴
    assert len(p.calls) == 3


def test_monitor_invalid_interval_rejected():
    with pytest.raises(ValueError):
        _monitor(_FakeProvider(), interval=float("nan"))
    with pytest.raises(ValueError):
        _monitor(_FakeProvider(), interval=-1.0)


def test_default_interval_is_300s():
    assert DEFAULT_NEWS_CHECK_INTERVAL_SEC == 300.0


# ==================== exit_reason 어휘 ====================


def test_map_exit_reason_news_invalidation_final():
    """live 배선 대비 어휘 등록 — "news_invalidation" 문자열 → NEWS_INVALIDATION·FINAL(UNKNOWN 오분류 차단)."""
    cls = map_exit_reason("news_invalidation", 70000.0, 70000.0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.NEWS_INVALIDATION
    assert cls.exit_tier is ExitTier.FINAL
