"""flow/10 D0-S3 — observe_loop faithful-shadow 배선 (counterfactual 전환 + 패스별 진입/관리/청산).

(A) `_run_shadow_step` 배선 로직(would_trigger 진입·invalidation veto·manage-before-entry·price-gap skip).
(B) observe_once E2E: would_trigger → 반사실 진입 → 다음 패스 청산 → counterfactual 파티션 trade_events.jsonl →
    build_closed_trades(학습루프 물리 경로). run_id = counterfactual.
(C) shadow_book=None → byte-identity(반사실 부작용 0·trade_events 미생성).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import httpx

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import (
    EntryEvalRow,
    ShadowComparisonRuntime,
    _run_shadow_step,
    build_observe_runtime,
    observe_once,
)
from stockbot.app.runtime.run_mode import RunMode
from stockbot.app.runtime.shadow_approval import (
    ShadowApprovalGate,
    ShadowComparisonGate,
    build_approved_shadow_manifest,
)
from stockbot.app.runtime.shadow_lifecycle import ShadowBook, make_position_key
from stockbot.entry.conviction import ConvictionParams
from stockbot.learning.exit_attribution import build_closed_trades, trade_event_partition_paths
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.contracts.trade_journal import TradeEvent
from stockbot.shared.paths import shadow_approval_manifest_path, shadow_comparison_book_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings

from ._shadow_keys import _has_pend, _has_plan, _has_pos, _plan, _pos
from .test_shadow_approval import (
    NOW as _APPROVAL_NOW,
)
from .test_shadow_approval import (
    _evaluation as _approval_evaluation,
)
from .test_shadow_approval import (
    _record as _approval_record,
)
from .test_shadow_lifecycle import _cand_with_lineage

NOW = "2026-05-29T06:00:00+00:00"
# 2.6-① shadow entry/fill 은 KR 연속세션(평일 09:00-15:20 KST)일 때만 — observe_once E2E 가 진입하려면 now 가
# 세션시간이어야 한다. 2026-06-29 = 월요일 10:00 KST(=01:00 UTC). (직접 _run_shadow_step 호출은 session_open 기본 True.)
_NOW = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)
_TS = "2026-06-29T01:00:00+00:00"
_FIX = Path(__file__).resolve().parents[1] / "fixtures" / "kis"



# C1b conviction intent 게이트 직교화: 이 파일은 관측/shadow **역학**을 검증한다(등급 정책 아님) —
# 기본 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. 모듈-로컬 래퍼로 전 호출부에
# A 컷=1(전 후보 A등급·게이트 무발동)을 주입한다(명시 conviction_params 는 존중). 게이트 검증 =
# test_conviction_intent_gate.py + test_order_loop_entry.py::test_c1b_b_grade_immediate_demoted_*.
_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)
_real_build_observe_runtime = build_observe_runtime


def build_observe_runtime(runtime, **kwargs):
    kwargs.setdefault("conviction_params", _C1B_GRADE_A)
    return _real_build_observe_runtime(runtime, **kwargs)

class _FakeIndicators:
    """Injectable IndicatorFeed stub — fixed rvol, records get_rvol calls (today_volume parity)."""

    def __init__(self, rvol: float | None) -> None:
        self._rvol = rvol
        self.calls: list[tuple[str, float | None]] = []

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        self.calls.append((symbol, today_volume))
        return self._rvol

    def get_atr(self, symbol: str) -> float | None:
        return None

    def get_rsi(self, symbol: str) -> float | None:
        return None


# ============================================================ (A) _run_shadow_step
def _cand(
    symbol="000660", *, scenario_stop=70000.0, allowed=("SWING_BREAKOUT",), activation_required=(),
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=allowed,
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=activation_required, risk_flags=(), engine_votes=(),
        scenario_stop=scenario_stop,
    )


def _ev(
    symbol="000660", *, would_trigger=True, invalidated=False,
    trigger_intent="immediate", limit_price=None,
) -> EntryEvalRow:
    return EntryEvalRow(
        symbol=symbol, activation_state="activated", activated=True, unmet=(),
        trigger_intent=trigger_intent, limit_price=limit_price, gate_allowed=True,
        would_trigger=would_trigger, invalidated=invalidated,
    )


def _snap(symbol="000660", *, price=72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path) -> ShadowBook:
    # P0-4: 배선 로직 검증 — 손절폭 상한을 넓게(0.49) 열어 픽스처 wide-stop 이 게이트를 안 건드리게
    # (손절폭 게이트는 test_shadow_stop_width.py 별도).
    return ShadowBook(tmp_path, run_id="counterfactual-x", max_stop_pct_swing=0.49)


def test_step_enters_on_would_trigger(tmp_path):
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": _snap()}, _NOW)
    assert _has_pos(book, "000660")


def test_shadow_approval_denial_happens_before_any_book_mutation(tmp_path):
    class DenyGate:
        def __init__(self):
            self.seen = []

        def reserve(self, identity, *, now):
            self.seen.append((identity.scenario_id, now))
            return None

    book = _book(tmp_path)
    gate = DenyGate()
    candidate = _cand_with_lineage()

    _run_shadow_step(
        book, [candidate], {"005930": _ev("005930")},
        {"005930": _snap("005930")}, _NOW, approval_gate=gate,
    )

    assert gate.seen == [("scenario-1", _NOW)]
    assert book.positions == {} and book.pending_limits == {} and book.plans == {}


def test_shadow_approval_claim_commits_only_after_book_establishes_exposure(tmp_path):
    token = object()

    class AllowGate:
        def __init__(self):
            self.finalized = []

        def reserve(self, _identity, *, now):
            return token

        def finalize(self, reservation, *, established):
            self.finalized.append((reservation, established))

    book = _book(tmp_path)
    gate = AllowGate()
    candidate = _cand_with_lineage()

    _run_shadow_step(
        book, [candidate], {"005930": _ev("005930")},
        {"005930": _snap("005930")}, _NOW, approval_gate=gate,
    )

    assert _has_pos(book, "005930")
    assert gate.finalized == [(token, True)]


def test_committed_comparison_scenario_cannot_reenter_after_close(tmp_path):
    state_root = tmp_path / "state"
    # 비교 팔은 운영 선택과 **다를 때만** 독립 발행된다(같으면 붕괴 — 중복 계상 방지). 현행 정식
    # 경로는 적격 전부를 고르므로, 팔이 살아 있는 문서를 만들려면 선택을 부분집합으로 좁힌다.
    from stockbot.app.runtime.shadow_approval import _comparison_manifest, _manifest_id

    manifest = build_approved_shadow_manifest(
        records=[_approval_record()], evaluations=[_approval_evaluation()], now=_APPROVAL_NOW,
    )
    manifest = {
        **manifest,
        "scenarios": [],
        "comparison": _comparison_manifest(
            [
                {key: value for key, value in row.items() if key != "priority"}
                for row in manifest["scenarios"]
            ],
            selected_scenario_ids=set(),
            excluded_reasons={},
        ),
    }
    manifest["manifest_id"] = _manifest_id(manifest)
    write_json(shadow_approval_manifest_path(state_root), manifest)
    arm_dir = tmp_path / "baseline"
    gate = ShadowComparisonGate(
        state_root, arm="DETERMINISTIC_BASELINE", claims_dir=arm_dir,
    )
    book = _book(arm_dir)
    candidate = _cand_with_lineage()

    _run_shadow_step(
        book, [candidate], {"005930": _ev("005930")},
        {"005930": _snap("005930", price=72000.0)}, _APPROVAL_NOW,
        approval_gate=gate,
    )
    assert book.has_symbol("005930")
    _run_shadow_step(
        book, [candidate], {"005930": _ev("005930")},
        {"005930": _snap("005930", price=69000.0)}, _APPROVAL_NOW,
        approval_gate=gate,
    )

    assert not book.has_symbol("005930")


def test_step_invalidation_vetoes_entry(tmp_path):
    """would_trigger ∧ invalidated → 진입 X (order_loop 무효화 veto 거울)."""
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev(invalidated=True)}, {"000660": _snap()}, _NOW)
    assert book.positions == {}


def test_step_no_entry_when_not_would_trigger(tmp_path):
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev(would_trigger=False)}, {"000660": _snap()}, _NOW)
    assert book.positions == {}


def test_step_no_entry_on_price_gap(tmp_path):
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": None}, _NOW)  # 미polled
    assert book.positions == {}


def test_step_pullback_limit_arms_pending_not_position(tmp_path):
    """슬라이스 2.5: PULLBACK_LIMIT intent → _run_shadow_step 가 resting limit ARM(즉시 포지션 X·MAJOR-2)."""
    book = _book(tmp_path)
    ev = _ev(trigger_intent="pullback_limit", limit_price=72000.0)
    # 관측가(73000)는 앵커(72000) 위 = 풀백 대기.
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap(price=73000.0)}, _NOW)
    assert _has_pend(book, "000660")
    assert book.positions == {}


def test_step_per_symbol_isolation_one_bad_symbol_does_not_block_others(tmp_path):
    """deep-review MAJOR: 한 종목의 consider_manage 예외가 다른 종목의 진입을 막지 않아야(per-symbol isolation)."""
    book = _book(tmp_path)
    # A: 보유 포지션을 만들어 manage 단계에서 예외를 주입한다.
    _run_shadow_step(book, [_cand("000001")], {"000001": _ev("000001")}, {"000001": _snap("000001")}, _NOW)
    assert _has_pos(book, "000001")
    orig_manage = book.consider_manage

    def _boom_for_a(symbol, snapshot, *, now):
        if symbol == "000001":
            raise RuntimeError("poisoned manage")
        return orig_manage(symbol, snapshot, now=now)

    book.consider_manage = _boom_for_a  # type: ignore[method-assign]
    # B 후보는 would_trigger IMMEDIATE — A 의 manage 예외에도 불구하고 진입돼야 한다.
    _run_shadow_step(
        book, [_cand("000002")], {"000002": _ev("000002")},
        {"000001": _snap("000001", price=72000.0), "000002": _snap("000002", price=72000.0)}, _NOW,
    )
    assert _has_pos(book, "000002")   # 격리: A 결함이 B 진입을 막지 않음


def test_step_pending_fills_on_pullback_next_pass(tmp_path):
    """무장된 resting limit 이 다음 패스에서 앵커 풀백 시 체결(consider_pending 배선·force-poll)."""
    book = _book(tmp_path)
    ev = _ev(trigger_intent="pullback_limit", limit_price=72000.0)
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap(price=73000.0)}, _NOW)
    assert _has_pend(book, "000660")
    # 다음 패스: 가격이 앵커로 풀백 → pending loop(consider_pending)이 앵커에 체결.
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap(price=72000.0)}, _NOW)
    assert _has_pos(book, "000660")
    assert _pos(book, "000660").position.entry_price == 72000.0  # 앵커 체결
    assert not _has_pend(book, "000660")


def test_step_manages_then_can_reenter(tmp_path):
    """manage(청산)-before-entry: 보유 포지션이 stop_hit 청산되고 같은 패스 재진입 가능."""
    book = _book(tmp_path)
    # 진입(price 72000)
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": _snap(price=72000.0)}, _NOW)
    assert _has_pos(book, "000660")
    # 다음 패스: price 69000 < stop 70000 → manage 청산. would_trigger=True라 같은 패스 재진입.
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": _snap(price=69000.0)}, _NOW)
    # 청산 후 재진입(price 69000 > stop? no — stop 70000 > 69000 → per_share_risk<0 → 재진입 거부)
    assert not _has_pos(book, "000660")  # 청산됨·재진입은 stop>price라 거부(honest)


def test_step_held_position_managed_when_candidate_dropped(tmp_path):
    """후보에서 빠져도(candidates 빈 리스트) 보유 포지션은 snapshot 있으면 관리된다(force-poll 전제)."""
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": _snap(price=72000.0)}, _NOW)
    # candidates=[]·entry_evals={} 이지만 snapshot 제공 → 관리 계속(stop_hit 청산)
    _run_shadow_step(book, [], {}, {"000660": _snap(price=69000.0)}, _NOW)
    assert not _has_pos(book, "000660")


# ============================================================ ③-b 복수 setup 공존 배선
def test_step_coexists_two_setups_via_setup_evals(tmp_path):
    """③-b: 후보 1개가 setup_evals(2차 setup)로 같은 종목 2 setup 동시 진입(공존)."""
    book = _book(tmp_path)
    cand = _cand(allowed=("SWING_BREAKOUT", "EVENT_CONTINUATION"))
    # primary=SWING_BREAKOUT(S04_swing_breakout) + 2차 setup=EVENT_CONTINUATION(S08_event_continuation).
    _run_shadow_step(
        book, [cand], {"000660": _ev()},
        {"000660": _snap(price=72000.0)}, _NOW,
        setup_evals={"000660": [("EVENT_CONTINUATION", _ev())]},
    )
    assert make_position_key("000660", "S04_swing_breakout") in book.positions
    assert make_position_key("000660", "S08_event_continuation") in book.positions
    assert len(book.positions) == 2


def test_step_both_coexisting_managed_v3_homework(tmp_path):
    """③-b V-3 숙제: 공존 2 포지션이 매 틱 **둘 다** 관리(첫 매치 누락 없음)."""
    book = _book(tmp_path)
    # 한 candidate 의 primary(S04_swing_breakout) + 2차 setup(S08_event_continuation) 공존. 진입 price 72000.
    cand = _cand(scenario_stop=68000.0, allowed=("SWING_BREAKOUT", "EVENT_CONTINUATION"))
    _run_shadow_step(
        book, [cand], {"000660": _ev()},
        {"000660": _snap(price=72000.0)}, _NOW,
        setup_evals={"000660": [("EVENT_CONTINUATION", _ev())]},
    )
    # 두 setup 이 같은 candidate 를 공유하므로 stop 은 동일(scenario_stop 68000). 별개 스톱·독립 청산 검증은
    # test_shadow_multi_setup 이 커버 — 여기선 **둘 다 관리 평가됨(첫 매치 누락 0)**을 검증.
    primary_key = make_position_key("000660", "S04_swing_breakout")
    second_key = make_position_key("000660", "S08_event_continuation")
    assert primary_key in book.positions and second_key in book.positions
    # 다음 패스: price 78000 HOLD·상승 → 두 포지션 모두 high_water 갱신(둘 다 관리됨 = 첫 매치 누락 없음).
    _run_shadow_step(book, [], {}, {"000660": _snap(price=78000.0)}, _NOW)
    assert book.positions[primary_key].position.high_water_price >= 78000.0
    assert book.positions[second_key].position.high_water_price >= 78000.0


class _NewsProvider:
    """DART provider 스텁 — 실 분류기 산출 assessment 를 그대로 반환·호출 횟수 기록(폴 횟수 핀)."""

    def __init__(self, result) -> None:
        self.result = result
        self.calls: list[tuple[str, str, str]] = []

    def get_assessment(self, symbol, *, bgn_de, end_de):
        self.calls.append((symbol, bgn_de, end_de))
        return self.result


def test_step_news_invalidation_exits_all_coexisting_setups_one_pass(tmp_path):
    """③-b F-1 회귀(v3-safety MAJOR): 공존 2 setup + block-grade 악재(상장폐지) → **한 패스에 둘 다 청산**.

    결함 기전: news_monitor.check 는 심볼당 stateful interval-gate(_last_attempt) — key별 직접 호출은
    첫 호출이 앵커를 갱신해 같은 틱 2번째 호출이 None(no_data) → 첫 순회 setup 만 청산·공존 setup 은
    악재 종목을 다음 interval(기본 300s)까지 계속 보유. 수정 = 패스당 심볼당 1회 폴 + 캐시 공유
    (_check_news_once). 검수관 재현 시나리오(000660 두 setup 공존 + delisting) 그대로 박제."""
    from stockbot.markets.kr.signals.dart_disclosure import (
        DisclosureRecord,
        assess_recent_disclosures,
    )
    from stockbot.position.news_invalidation import NewsDisclosureMonitor

    book = _book(tmp_path)
    # 공존 확립: 000660 에 S04_swing_breakout(primary) + S08_event_continuation(2차 setup).
    cand = _cand(allowed=("SWING_BREAKOUT", "EVENT_CONTINUATION"))
    _run_shadow_step(
        book, [cand], {"000660": _ev()},
        {"000660": _snap(price=72000.0)}, _NOW,
        setup_evals={"000660": [("EVENT_CONTINUATION", _ev())]},
    )
    primary_key = make_position_key("000660", "S04_swing_breakout")
    second_key = make_position_key("000660", "S08_event_continuation")
    assert primary_key in book.positions and second_key in book.positions
    # block-grade 악재(상장폐지) — 실 분류기 통과 fixture(분류 계약 드리프트 0)·실 monitor(interval-gate 실물).
    assessment = assess_recent_disclosures(
        [DisclosureRecord(report_nm="상장폐지 결정", rcept_dt="20260629")], as_of="20260629"
    )
    provider = _NewsProvider(assessment)
    monitor = NewsDisclosureMonitor(
        provider=provider, kst_date_fn=lambda _n: "20260629", interval_sec=300.0
    )
    # 악재 패스 1회: price 72000(스톱 미달 HOLD) → news 판정이 유일 청산 경로. 두 setup 모두 이 패스에 청산돼야.
    _run_shadow_step(
        book, [], {}, {"000660": _snap(price=72000.0)}, _NOW, news_monitor=monitor,
    )
    assert primary_key not in book.positions, "첫 순회 setup 청산(기존 거동)"
    assert second_key not in book.positions, "F-1: 공존 setup 도 같은 패스에 청산(interval-gate None 누락 회귀)"
    assert book.positions == {}
    # 폴 횟수 핀: 패스당 심볼당 정확 1회(추가 API 콜 0 — 캐시 공유가 재폴이 아님을 기계 증명).
    assert len(provider.calls) == 1


def test_comparison_books_share_one_stateful_news_assessment_per_symbol(tmp_path):
    from stockbot.markets.kr.signals.dart_disclosure import assess_recent_disclosures
    from stockbot.position.news_invalidation import NewsDisclosureMonitor

    first = _book(tmp_path / "first")
    second = _book(tmp_path / "second")
    for book in (first, second):
        book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW)
    provider = _NewsProvider(assess_recent_disclosures([], as_of="20260629"))
    monitor = NewsDisclosureMonitor(
        provider=provider, kst_date_fn=lambda _n: "20260629", interval_sec=300.0,
    )
    shared: dict = {}

    _run_shadow_step(
        first, [], {}, {"000660": _snap()}, _NOW,
        news_monitor=monitor, news_cache=shared, prune_news_monitor=False,
    )
    _run_shadow_step(
        second, [], {}, {"000660": _snap()}, _NOW,
        news_monitor=monitor, news_cache=shared, prune_news_monitor=False,
    )

    assert len(provider.calls) == 1


# ============================================================ (B) observe_once E2E
_PRICE_HI = {"rt_cd": "0", "output": {"stck_prpr": "72600", "wghn_avrg_stck_prc": "72500",
             "stck_hgpr": "73000", "stck_lwpr": "72000", "acml_vol": "1000000"}}
_PRICE_LO = {"rt_cd": "0", "output": {"stck_prpr": "69000", "wghn_avrg_stck_prc": "69000",
             "stck_hgpr": "69500", "stck_lwpr": "68500", "acml_vol": "1000000"}}
_BOOK = {"rt_cd": "0", "output1": {"bidp1": "72500", "askp1": "72600"}}


def _settings(tmp_path):
    return Settings({
        "KIS_ENV": "paper", "KIS_BASE_URL": "https://openapivts.koreainvestment.com:29443",
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": "12345678", "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "state"), "DATA_LEDGER_DIR": str(tmp_path / "logs"),
    }, "test")


def _runtime(tmp_path, price_holder):
    bal = json.loads((_FIX / "inquire_balance_with_holding.json").read_text(encoding="utf-8"))

    def handler(req: httpx.Request) -> httpx.Response:
        p = req.url.path
        if p == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in p:
            return httpx.Response(200, json=bal)
        if "inquire-price" in p:
            return httpx.Response(200, json=price_holder[0])
        if "inquire-asking-price" in p:
            return httpx.Response(200, json=_BOOK)
        return httpx.Response(404, json={"rt_cd": "1"})

    http = httpx.Client(transport=httpx.MockTransport(handler))
    rt = build_live_runtime(
        _settings(tmp_path), now_iso=NOW, nonce="ab12", http=http, mode=RunMode.COUNTERFACTUAL,
    )
    return rt, http


def _events(log_dir: Path) -> list[dict]:
    # D4: ShadowBook 가 now(KST)로 날짜파티션 회전 → span-glob 으로 전 파티션 읽기.
    out: list[dict] = []
    for path in trade_event_partition_paths(log_dir):
        out += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return out


def test_observe_once_boots_counterfactual_and_enters(tmp_path):
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        assert rt.mode is RunMode.COUNTERFACTUAL
        assert rt.run_id.startswith("counterfactual-")
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        report = observe_once(rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW)
    # read-only report 정상(주문 0)
    assert report.orders_submitted == 0
    assert report.entry_evals["000660"].would_trigger is True
    # 반사실 진입 발생 + counterfactual 파티션에 ENTRY_SNAPSHOT/FILL
    assert _has_pos(book, "000660")
    evs = _events(rt.partition.log_dir)
    types = {e["event_type"] for e in evs}
    assert {"ENTRY_SNAPSHOT", "FILL"} <= types
    snap_ev = next(e for e in evs if e["event_type"] == "ENTRY_SNAPSHOT")
    assert snap_ev["payload"]["setup_archetype"] == "SWING_BREAKOUT"  # D1 native stamp
    # L1-3: 유동성 상한 스탬프가 저널까지 흐른다(생산자 observe → ShadowBook → ENTRY_SNAPSHOT).
    # 이 하네스의 지표 feed 는 완료봉 seam 이 없어 분모가 없다 — 그 사실이 계보로 남는 것이 계약이다
    # (스탬프 자체가 빠지면 세션 감사의 '주문 크기 유동성 상한' 항목이 근거 없이 통과한다).
    liq = snap_ev["payload"]["feature_snapshot"]["entry_meta"]["liquidity"]
    assert liq["adv_basis"] == "unavailable"
    assert liq["avg_daily_turnover_krw"] is None      # NaN → JSON null(0 으로 강등 금지)
    # 이 하네스는 사이저 미주입(legacy 사이징)이라 참여율 상한 경로 자체가 없다 →
    # 적용값을 지어내지 않는다(키 부재 = 미적용, "0% 참여" 라는 거짓이 아니다).
    assert "participation_pct" not in liq


def test_observe_once_stamps_the_official_adv_basis_when_the_ledger_has_it(tmp_path):
    """L1-2/L1-3: 완료봉 + 공식 거래대금 seam 이 있으면 분모와 계보가 진입 저널에 각인된다."""
    from dataclasses import replace as _replace

    from stockbot.market_data.feed.replay_feed import NullIndicatorFeed
    from stockbot.shared.contracts.daily_bar import DailyBar

    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    bars = tuple(
        DailyBar(date=f"202608{i + 1:02d}", open=100.0, high=110.0, low=90.0,
                 close=100.0, volume=1_000_000.0)
        for i in range(20)
    )

    class _Feed(NullIndicatorFeed):
        """완료봉 seam 만 채운 지표 feed(나머지는 honest None — 진입 경로 무변경)."""

        def get_atr(self, _symbol):
            return 500.0

        def get_completed_bars(self, _symbol):
            return bars

    with http:
        obs = build_observe_runtime(rt)
        obs = _replace(
            obs,
            indicators=_Feed(),
            # per-date 원장이 그 세션 공식 체결대금을 갖고 있는 상태.
            official_turnover_lookup=lambda _symbol, _date: 2.0e8,
        )
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        observe_once(rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW)

    snap_ev = next(
        e for e in _events(rt.partition.log_dir) if e["event_type"] == "ENTRY_SNAPSHOT"
    )
    liq = snap_ev["payload"]["feature_snapshot"]["entry_meta"]["liquidity"]
    assert liq["adv_basis"] == "official"           # 종가x거래량 근사(1억)가 아니라 공식값(2억)
    assert liq["avg_daily_turnover_krw"] == 2.0e8
    assert liq["adv_official_days"] == 20 and liq["adv_proxy_days"] == 0


def test_observe_once_e2e_entry_then_exit_round_trip(tmp_path):
    """E2E 학습 경로: 진입 패스 → 저가 패스 청산 → counterfactual jsonl → build_closed_trades → ClosedTrade."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        observe_once(rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW)  # 진입(72600)
        assert _has_pos(book, "000660")
        price[0] = _PRICE_LO  # 다음 패스 가격 69000 < stop 70000 → stop_hit 청산
        observe_once(rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW)
    assert not _has_pos(book, "000660")  # 청산됨
    raw = [TradeEvent.from_dict(e) for e in _events(rt.partition.log_dir)]
    trades = build_closed_trades(raw)
    assert len(trades) == 1
    ct = trades[0]
    assert ct.entry.symbol == "000660"
    assert ct.outcome is not None
    assert ct.outcome.exit_reason.value == "PROTECTIVE_STOP_HIT"
    assert ct.outcome.closed_qty == ct.entry.target_qty  # 전량 청산


def test_observe_once_runs_abstained_baseline_and_not_selected_with_independent_books(tmp_path):
    """운영 book 이 결정론 정식 선정을 집행하고, **그 선택이 곧 적격 모수 전부**다. 두 비교 팔은
    발행되지 않으므로(arm_identity_collapsed) 같은 거래를 두 번 계상하지 않는다 — 구현 전에는
    baseline 팔이 운영 선택의 상위집합으로 따로 발행돼 n=1 이 n=2 로 보였다."""
    candidate = _cand_with_lineage()
    manifest = build_approved_shadow_manifest(
        records=[_approval_record()],
        evaluations=[_approval_evaluation()],
        now=_APPROVAL_NOW,
    )
    state_root = tmp_path / "state"
    write_json(shadow_approval_manifest_path(state_root), manifest)
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    selected_book = ShadowBook(
        rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49,
    )
    comparison: list[ShadowComparisonRuntime] = []
    for arm in ("DETERMINISTIC_BASELINE", "ELIGIBLE_NOT_SELECTED"):
        arm_dir = shadow_comparison_book_dir(rt.partition.log_dir, arm)
        comparison.append(ShadowComparisonRuntime(
            arm=ShadowComparisonGate(state_root, arm=arm, claims_dir=arm_dir).arm,
            book=ShadowBook(
                arm_dir, run_id=f"{rt.run_id}-{arm.lower()}", max_stop_pct_swing=0.49,
            ),
            approval_gate=ShadowComparisonGate(state_root, arm=arm, claims_dir=arm_dir),
        ))

    with http:
        obs = build_observe_runtime(rt, indicators=_FakeIndicators(rvol=2.0))
        report = observe_once(
            rt,
            obs,
            candidates=[candidate],
            shadow_book=selected_book,
            shadow_comparison_books=comparison,
            shadow_approval_gate=ShadowApprovalGate(state_root),
            now=_APPROVAL_NOW,
        )

    assert report.orders_submitted == 0
    assert selected_book.has_symbol("005930")           # 결정론 fallback 이 운영 선택
    assert not comparison[0].book.has_symbol("005930")  # BASELINE ≡ 운영 선택(중복 계상 금지)
    assert not comparison[1].book.has_symbol("005930")  # ELIGIBLE_NOT_SELECTED = 여집합 공집합
    assert comparison[0].book._book_path != comparison[1].book._book_path
    collapsed = manifest["comparison"]["arms"]["DETERMINISTIC_BASELINE"]
    assert collapsed["active"] is False
    assert collapsed["inactive_reason"] == "IDENTICAL_TO_OPERATIONAL_SELECTION"
    selected_entry = next(
        event for event in _events(selected_book._book_path.parent)
        if event["event_type"] == "ENTRY_SNAPSHOT"
    )
    assert selected_entry["payload"]["feature_snapshot"]["llm_selection"]["cohort"] == (
        "DETERMINISTIC_RULE"
    )

    restarted = ShadowBook(
        selected_book._book_path.parent,
        run_id=f"{rt.run_id}-restart",
        max_stop_pct_swing=0.49,
    )
    assert restarted.has_symbol("005930")


def test_observe_once_notify_transition_emits_on_shadow_fill(tmp_path):
    """R7-D1: 진입 패스에서 shadow FILL 발생 → notify_transition 이 '진입 체결' 라인으로 호출된다
    (order_loop 전이 미러, [SHADOW] 프리픽스는 main() 클로저 소관이라 여기선 raw 라인만 확인)."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    seen: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        observe_once(
            rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW,
            notify_transition=seen.append,
        )
    assert _has_pos(book, "000660")
    assert len(seen) == 1
    assert "진입 체결" in seen[0]
    assert "000660" in seen[0]


def test_observe_once_notify_transition_silent_on_calm_pass(tmp_path):
    """R7-D1: 포지션 변화 없는 calm 패스는 무발송(전이 즉시만 — order_loop calm=조용 정책 미러)."""
    price = [_PRICE_LO]  # 69000 < 트리거 72000 → would_trigger False → 진입 없음
    rt, http = _runtime(tmp_path, price)
    seen: list[str] = []
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        observe_once(
            rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW,
            notify_transition=seen.append,
        )
    assert not _has_pos(book, "000660")
    assert seen == []


def test_observe_once_no_shadow_book_writes_nothing(tmp_path):
    """(C) shadow_book=None → 반사실 부작용 0·trade_events 미생성(byte-identity)."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_cand()],
                              now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC))  # shadow_book 미지정·결정론
    assert report.entry_evals["000660"].would_trigger is True  # would_trigger여도
    assert trade_event_partition_paths(rt.partition.log_dir) == []  # 반사실 0(어떤 파티션도 미생성)


def test_observe_once_shadow_failure_does_not_kill_pass(tmp_path):
    """shadow 단계 예외 → 관찰 report 정상 반환(fail-soft 격리)."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)

        def _boom(*a, **k):
            raise RuntimeError("shadow blew up")

        book.consider_entry = _boom  # type: ignore[method-assign]
        report = observe_once(rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW)
    # 관찰 report는 정상(shadow 예외가 패스를 죽이지 않음)
    assert report.orders_submitted == 0
    assert report.entry_evals["000660"].would_trigger is True


# ============================================================ (D) D0-S4 live rvol → would_trigger parity
def test_activation_receives_raw_optional_rvol():
    """DK-18 S3: observe 는 activation 에 RAW Optional 을 넘긴다(0.0 강등 헬퍼는 소비자 0으로 제거).

    측정 불가(None)는 ``RvolBand.UNKNOWN`` 으로 정직 표기되고 hard block 이 아니라 soft 로 남는다 —
    '생산자 없음'을 '거래량이 약함'으로 오판하던 경로의 회귀 락.
    """
    import stockbot.app.runtime.observe_loop as _ol
    from stockbot.entry.activation.rvol_band import RvolBandClassifier

    assert not hasattr(_ol, "_finite_or_zero")
    band = RvolBandClassifier.__dict__["_measurable"].__func__
    assert band(None) is None
    assert band(0.0) is None
    assert band(float("nan")) is None
    assert band(2.5) == 2.5


def test_rvol_gated_candidate_unmet_without_producer(tmp_path):
    """rvol_confirm 후보: default(NullIndicatorFeed) → rvol None → activation 미충족 → would_trigger False.

    DK-18 S3: **게이트는 불변**이고 라벨만 정직해졌다 — 밴드는 WEAK 가 아니라 UNKNOWN, outcome 은 FAIL
    ('확인했고 미달')이 아니라 NA('확인 못함')다. NA 도 PENDING 을 유지하므로 structural-0 는 그대로다.
    비차단 전환은 실측(정규장 결손 0.23%) 대비 비용이 커서 기각했다 — activation_engine 모듈 docstring.
    """
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)  # Null default
        report = observe_once(
            rt, obs, candidates=[_cand(activation_required=("rvol_confirm",))], now=_NOW,
        )
    ev = report.entry_evals["000660"]
    assert ev.would_trigger is False
    assert "rvol_confirm" in ev.unmet
    assert ev.rvol_unavailable is True   # 미측정 사실이 기존 관측 채널로 집계된다(정책 재론의 분모)


def test_live_rvol_enables_would_trigger(tmp_path):
    """D0-S4 핵심: 라이브 rvol producer → rvol_confirm 충족 → would_trigger True (order_loop parity).
    get_rvol는 snapshot volume(acml_vol)으로 호출(추가 price 호출 0)."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    fake = _FakeIndicators(rvol=2.0)  # >= high_threshold → rvol_confirmed
    with http:
        obs = build_observe_runtime(rt, indicators=fake)
        report = observe_once(
            rt, obs, candidates=[_cand(activation_required=("rvol_confirm",))], now=_NOW,
        )
    ev = report.entry_evals["000660"]
    assert ev.would_trigger is True
    assert ev.unmet == ()
    # snapshot volume(=acml_vol 1,000,000)으로 get_rvol 호출 — 추가 inquire-price 없음
    assert fake.calls == [("000660", 1_000_000.0)]


def test_weak_rvol_stays_unmet(tmp_path):
    """rvol < 임계(rvol_weak) → 여전히 미충족 → would_trigger False (날조 없음)."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt, indicators=_FakeIndicators(rvol=1.0))
        report = observe_once(
            rt, obs, candidates=[_cand(activation_required=("rvol_confirm",))], now=_NOW,
        )
    assert report.entry_evals["000660"].would_trigger is False


def test_shadow_enters_only_with_live_rvol(tmp_path):
    """E2E 게이트 증명: rvol_confirm 후보 + shadow_book — Null이면 진입 0, 라이브 rvol이면 반사실 진입.
    (= D0-S4가 'shadow가 실제 trade를 생성'을 가능케 한다는 실증)

    DK-18 S3 회귀 락: ①의 진입 0 은 **UNKNOWN 밴드가 NA 로 PENDING 을 유지**하기 때문이며(라벨은
    정직해졌고 게이트는 불변), 그 사실이 ``rvol_unavailable`` 로 집계된다."""
    cand = _cand(activation_required=("rvol_confirm",))
    # ① Null producer → UNKNOWN → NA → would_trigger False → shadow 진입 0
    rt1, http1 = _runtime(tmp_path / "null", [_PRICE_HI])
    with http1:
        obs1 = build_observe_runtime(rt1)
        book1 = ShadowBook(rt1.partition.log_dir, run_id=rt1.run_id, max_stop_pct_swing=0.49)
        rep1 = observe_once(rt1, obs1, candidates=[cand], shadow_book=book1, now=_NOW)
    assert book1.positions == {}
    assert rep1.entry_evals["000660"].rvol_unavailable is True
    # ② 라이브 rvol → would_trigger True → 반사실 진입 발생
    rt2, http2 = _runtime(tmp_path / "live", [_PRICE_HI])
    with http2:
        obs2 = build_observe_runtime(rt2, indicators=_FakeIndicators(rvol=2.0))
        book2 = ShadowBook(rt2.partition.log_dir, run_id=rt2.run_id, max_stop_pct_swing=0.49)
        observe_once(rt2, obs2, candidates=[cand], shadow_book=book2, now=_NOW)
    assert _has_pos(book2, "000660")


# ============================================================ 슬라이스 2.6-①: session/holiday gate
# order_loop 은 entry 를 session_open(KR 연속세션 ∧ 비휴장)으로 hard-block. shadow 도 동일 — 마감auction/휴장에
# order_loop 이 하지 않을 진입/체결을 cohort 에 날조하지 않는다. manage(보호)·stale-reap 은 세션 무관.

def test_session_gate_blocks_entry_when_closed(tmp_path):
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": _snap()}, _NOW, session_open=False)
    assert book.positions == {}                        # 세션 닫힘 → would_trigger 여도 진입 0


def test_session_gate_allows_entry_when_open(tmp_path):
    book = _book(tmp_path)
    _run_shadow_step(book, [_cand()], {"000660": _ev()}, {"000660": _snap()}, _NOW, session_open=True)
    assert _has_pos(book, "000660")


def test_session_gate_blocks_pending_fill_but_allows_reap(tmp_path):
    book = ShadowBook(tmp_path, run_id="counterfactual-x", limit_timeout_sec=60.0)
    ev = _ev(trigger_intent="pullback_limit", limit_price=72000.0)
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap(price=73000.0)}, _NOW, session_open=True)
    assert _has_pend(book, "000660")
    # 세션 닫힘 + 풀백 가격이지만 체결 안 됨(보류) — order_loop resting limit 도 시장 열렸을 때만 체결.
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap(price=72000.0)}, _NOW, session_open=False)
    assert _has_pend(book, "000660") and book.positions == {}
    # 세션 다시 열림 → 체결.
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap(price=72000.0)}, _NOW, session_open=True)
    assert _has_pos(book, "000660")


def test_shadow_session_open_helper(tmp_path):
    from datetime import UTC, datetime
    from types import SimpleNamespace

    from stockbot.app.runtime.observe_loop import _shadow_session_open
    no_cal = SimpleNamespace(trading_calendar=None)
    assert _shadow_session_open(no_cal, _NOW) is True                       # 세션시간·캘린더 없음
    sat = datetime(2026, 6, 27, 1, 0, 0, tzinfo=UTC)                        # 토요일
    assert _shadow_session_open(no_cal, sat) is False                       # 주말 → 닫힘

    class _Closed:
        def is_open_day(self, d):
            return False

    class _Open:
        def is_open_day(self, d):
            return True

    class _Unknown:
        def is_open_day(self, d):
            return None  # 조회불가 → fail-soft 열림(time gate 통과 시)

    assert _shadow_session_open(SimpleNamespace(trading_calendar=_Closed()), _NOW) is False  # 휴장 확정
    assert _shadow_session_open(SimpleNamespace(trading_calendar=_Open()), _NOW) is True
    assert _shadow_session_open(SimpleNamespace(trading_calendar=_Unknown()), _NOW) is True  # None=fail-soft


def test_shadow_manage_session_open_helper():
    """SH-10: 관리 게이트 = [09:00, 15:40) 창 ∧ 비휴장. 진입 게이트의 상위집합(마감 동시호가 포함)."""
    from datetime import datetime
    from types import SimpleNamespace
    from zoneinfo import ZoneInfo

    from stockbot.app.runtime.observe_loop import (
        _shadow_manage_session_open,
        _shadow_session_open,
    )
    no_cal = SimpleNamespace(trading_calendar=None)
    kst = ZoneInfo("Asia/Seoul")
    assert _shadow_manage_session_open(no_cal, _NOW) is True                # 평일 세션시간
    # 실사고 시각: 월요일 00:01 KST(자정 롤오버) → 닫힘.
    midnight = datetime(2026, 6, 29, 0, 1, tzinfo=kst)
    assert _shadow_manage_session_open(no_cal, midnight) is False
    sat = datetime(2026, 6, 27, 12, 0, tzinfo=kst)                          # 토요일
    assert _shadow_manage_session_open(no_cal, sat) is False
    # 마감 동시호가(15:25): 진입 게이트는 닫혀도 관리 게이트는 열림(세션 내 보호 무게이트 유지).
    auction = datetime(2026, 6, 26, 15, 25, tzinfo=kst)
    assert _shadow_session_open(no_cal, auction) is False
    assert _shadow_manage_session_open(no_cal, auction) is True

    class _Closed:
        def is_open_day(self, d):
            return False

    assert _shadow_manage_session_open(SimpleNamespace(trading_calendar=_Closed()), _NOW) is False


def test_run_shadow_step_offsession_is_fully_inert(tmp_path):
    """SH-10: manage_session_open=False 면 step 전체가 무위 — 보유 청산·유령 거래일·신규 진입 전부 0.
    (실사고: 자정 동결-가격 틱이 관리 패스를 태워 TIME_STOP 합성 체결을 만들었다.)"""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert _has_pos(book, "000660")
    seen_before = set(_pos(book, "000660").seen_trading_dates)
    # 스톱 아래 가격조차 장외에선 무위(휴장 체결 날조 금지) + 신규 진입 후보도 무위.
    _run_shadow_step(
        book, [_cand(symbol="005930")], {"005930": _ev(symbol="005930")},
        {"000660": _snap(price=1000.0), "005930": _snap(symbol="005930", price=72000.0)},
        _NOW, session_open=False, manage_session_open=False,
    )
    assert _has_pos(book, "000660")                                  # 청산 없음
    assert _pos(book, "000660").seen_trading_dates == seen_before    # 유령 거래일 없음
    assert not _has_pos(book, "005930")                              # 신규 진입 없음


# ============================================================ (D) D3 사다리 배선(_run_shadow_step plan 경로)
def _sizer_book(tmp_path) -> ShadowBook:
    from stockbot.shared.quant.risk_sizer import SizingParams
    # P0-4: 사다리 배선 검증 — 손절폭 상한 넓게(0.49)로 zone-폭 stop 이 게이트를 안 건드리게.
    # dynamic_placement_enabled=False: 이 배선 테스트는 고정 zone 좌표(75000/72000) 체결을 핀한다 —
    # 동적 배치 배선은 test_shadow_ladder_placement.py 가 별도 커버.
    return ShadowBook(
        tmp_path, run_id="counterfactual-x", sizing_params=SizingParams(), apply_slippage=False, max_stop_pct_swing=0.49, dynamic_placement_enabled=False,
    )


def _pullback_cand(symbol="000660") -> CandidateItem:
    """zone 유효 눌림 후보(S03d) — _run_shadow_step 가 사다리 경로로 라우팅."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=72000.0, support_zone_lo=72000.0, support_zone_hi=75000.0, resistance=90000.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(), market_cap_krw=5.0e11,
        scenario_entry=75000.0, scenario_stop=71000.0, scenario_target=90000.0,
    )


def _pullback_ev(symbol="000660") -> EntryEvalRow:
    return EntryEvalRow(
        symbol=symbol, activation_state="activated", activated=True, unmet=(),
        trigger_intent="pullback_limit", limit_price=75000.0, gate_allowed=True,
        would_trigger=True, invalidated=False, atr=2000.0,
    )


def test_step_pullback_zone_creates_ladder_plan(tmp_path):
    """zone 유효 눌림 → _run_shadow_step 가 consider_plan_entry 로 2-leg plan(단일 pending 경로 skip)."""
    book = _sizer_book(tmp_path)
    _run_shadow_step(
        book, [_pullback_cand()], {"000660": _pullback_ev()},
        {"000660": _snap(price=76000.0)}, _NOW,
    )
    assert _has_plan(book, "000660")
    assert not _has_pend(book, "000660")  # 단일 경로 비활성
    assert len(_plan(book, "000660").plan.legs) == 2


def test_step_pullback_plan_legs_fill_over_passes(tmp_path):
    """다음 패스들에서 관측가가 leg1/leg2 로 풀백 → leg 체결·rebuild(plan 종료·positions 이관)."""
    book = _sizer_book(tmp_path)
    _run_shadow_step(book, [_pullback_cand()], {"000660": _pullback_ev()},
                     {"000660": _snap(price=76000.0)}, _NOW)  # plan 생성
    _run_shadow_step(book, [_pullback_cand()], {"000660": _pullback_ev()},
                     {"000660": _snap(price=75000.0)}, _NOW)  # leg1 fill
    assert _has_pos(book, "000660")
    _run_shadow_step(book, [_pullback_cand()], {"000660": _pullback_ev()},
                     {"000660": _snap(price=72000.0)}, _NOW)  # leg2 fill → plan 종료
    assert not _has_plan(book, "000660")
    assert _has_pos(book, "000660")


def test_step_non_pullback_still_uses_single_path(tmp_path):
    """zone 없는 ORB 후보는 사다리 아님 → 기존 단일 경로(consider_entry) 불변(사다리 미배선)."""
    book = _sizer_book(tmp_path)
    ev = EntryEvalRow(
        symbol="000660", activation_state="activated", activated=True, unmet=(),
        trigger_intent="immediate", limit_price=None, gate_allowed=True,
        would_trigger=True, invalidated=False, atr=2000.0,  # sizer 경로에 ATR 필요
    )
    _run_shadow_step(book, [_cand()], {"000660": ev}, {"000660": _snap()}, _NOW)
    assert not _has_plan(book, "000660")          # 사다리 경로 아님
    assert _has_pos(book, "000660")          # 단일 IMMEDIATE 진입(기존 경로 불변)


def test_observe_once_force_polls_plan_symbol_not_in_candidates(tmp_path):
    """FIX-3(R3-S3): leg 미체결 plan 심볼은 후보 리스트에서 빠져도 force-poll 된다(pending_limits 와 동형).
    fresh price 없이는 leg 체결/reap 판정을 못 하므로 shadow_symbols 에 plans 를 넣어 매 패스 폴링한다."""
    from stockbot.shared.quant.risk_sizer import SizingParams

    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(
            rt.partition.log_dir, run_id=rt.run_id, sizing_params=SizingParams(),
            apply_slippage=False, max_stop_pct_swing=0.49,  # P0-4 격리
        )
        # 000660 에 leg 미체결 사다리 생성(관측가 76000 은 leg1[75000] 위 → 미체결).
        assert book.consider_plan_entry(
            _pullback_cand(), _snap(price=76000.0), now=_NOW, atr=2000.0,
        ) is True
        assert _has_plan(book, "000660") and not _has_pos(book, "000660")
        # 후보에서 000660 을 뺀 채(빈 후보) observe_once → plan 심볼이 여전히 폴링됨.
        report = observe_once(rt, obs, candidates=[], shadow_book=book, now=_NOW)
    assert "000660" in report.snapshots  # force-poll(후보 아님에도 fresh price 확보)


def _halt_book(tmp_path, log_dir, run_id, *, mode: str):
    from stockbot.shared.quant.risk_sizer import SizingParams
    from stockbot.shared.utils.time_utils import market_trading_date

    return ShadowBook(
        log_dir, run_id=run_id, sizing_params=SizingParams(), apply_slippage=False,
        max_stop_pct_swing=0.49, capital_halt_mode=mode,
        session_date=market_trading_date("KR", _NOW),
    )


def _arm_resting_limit(book) -> None:
    from stockbot.entry.entry_decider import TriggerIntent

    assert book.consider_entry(
        _cand(), _snap(price=76000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=2000.0,
    ) is True
    assert _has_pend(book, "000660")


def test_daily_loss_reap_fires_on_a_zero_candidate_pass(tmp_path):
    """STR-15(safety-audit S1-2): 일손실 판정이 **진입 평가와 무관하게** 매 패스 재산출된다.

    구 결함: 판정이 ``_entry_risk_gate_blocked`` 안에서만 갱신돼 오후에 큐를 소진(후보 0건)하면
    -2% 통과를 아무도 보지 못했고 아침에 건 resting BUY 가 장 끝까지 살아 있었다
    (`STRATEGY.md` §8 "일손실 발동 시 미체결 BUY 전량 취소" 위반)."""
    rt, http = _runtime(tmp_path, [_PRICE_HI])
    with http:
        obs = build_observe_runtime(rt)
        book = _halt_book(tmp_path, rt.partition.log_dir, rt.run_id, mode="enforce")
        _arm_resting_limit(book)
        assert book.daily_loss_halted is False          # 아직 아무도 평가하지 않았다
        book._realized_net_today_krw = -0.05 * book._nominal_equity
        observe_once(rt, obs, candidates=[], shadow_book=book, now=_NOW)

    assert book.daily_loss_halted is True
    assert not _has_pend(book, "000660")                # 미체결 진입 회수
    assert book.halt_cancel_episodes[-1]["halt_reason"] == "daily_loss_breached"


def test_record_mode_does_not_reap_pending_entries(tmp_path):
    """record 레인(기본)은 **기록만** 한다(safety-audit S1-1).

    회수까지 하면 진입은 막지 않으면서 resting limit 만 지워, MARKET 진입은 살아남고
    PULLBACK_LIMIT 진입은 n=0 이 된다 — "막지 않았다면 어땠나"를 재는 레인이 반쯤 집행한다."""
    rt, http = _runtime(tmp_path, [_PRICE_HI])
    with http:
        obs = build_observe_runtime(rt)
        book = _halt_book(tmp_path, rt.partition.log_dir, rt.run_id, mode="record")
        _arm_resting_limit(book)
        book._realized_net_today_krw = -0.05 * book._nominal_equity
        observe_once(rt, obs, candidates=[], shadow_book=book, now=_NOW)

    assert book.capital_halt_enforced is False
    assert book.daily_loss_halted is True               # 판정은 난다(에피소드 기록)
    assert _has_pend(book, "000660")                    # 회수는 하지 않는다
    assert book.halt_cancel_episodes == []
    assert book.capital_halt_episodes[-1]["kind"] == "daily_loss"


def test_observe_once_force_polls_comparison_book_position(tmp_path):
    from stockbot.shared.contracts.shadow_comparison import ShadowComparisonArm

    class _UnusedGate:
        def reserve(self, identity, *, now):
            raise AssertionError("no candidate entry expected")

        def finalize(self, reservation, *, established):
            raise AssertionError("no candidate entry expected")

    rt, http = _runtime(tmp_path, [_PRICE_HI])
    arm_dir = shadow_comparison_book_dir(
        rt.partition.log_dir, "DETERMINISTIC_BASELINE",
    )
    book = ShadowBook(
        arm_dir, run_id=f"{rt.run_id}-baseline", max_stop_pct_swing=0.49,
    )
    book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW)
    comparison = ShadowComparisonRuntime(
        arm=ShadowComparisonArm.DETERMINISTIC_BASELINE,
        book=book,
        approval_gate=_UnusedGate(),
    )

    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[], shadow_comparison_books=[comparison], now=_NOW,
        )

    assert "000660" in report.snapshots


def test_drain_operator_exits_uses_fresh_snapshot(tmp_path):
    """SH-10 적대검수 S2 수리: manual_exit 드레인은 집행 시점에 심볼을 실폴링해 그 가격으로
    체결한다(last_seen=직전 세션 종가 폴백이 첫 패스 갭을 무시하는 것 차단). 폴 실패 시에는
    last_seen 폴백(종전 거동)."""
    import json as _json
    from types import SimpleNamespace

    from stockbot.app.runtime.observe_loop import _drain_operator_exits

    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert _has_pos(book, "000660")
    book.consider_manage("000660", _snap(price=72000.0), now=_NOW)  # last_seen="금요일 종가" 역할
    assert _pos(book, "000660").last_seen_price == 72000.0

    req_dir = tmp_path / "requests"
    req_dir.mkdir()
    (req_dir / "manual_exit_000660.json").write_text(
        _json.dumps({"action": "manual_exit", "symbol": "000660", "reason": "test"})
    )

    class _FreshFeed:  # 월요일 갭업 76000 을 반환하는 신선 폴
        def get_snapshot(self, sym):
            return _snap(symbol=sym, price=76000.0)

    _drain_operator_exits(req_dir, book, SimpleNamespace(feed=_FreshFeed()), _NOW)
    assert not _has_pos(book, "000660")           # 집행됨(마커 소비)
    assert list(req_dir.glob("*.json")) == []
    evs = [ln for p in tmp_path.glob("trade_events*.jsonl") for ln in p.read_text(encoding="utf-8").splitlines()]
    fills = [_json.loads(ln) for ln in evs if '"FILL"' in ln]
    exit_fill = [f for f in fills if f["payload"].get("side") == "LONG" and f["ts"]][-1]
    # 체결가 = 신선 폴가(76000) 기반(슬리피지 차감 가능) — 낡은 last_seen(72000) 아님.
    assert exit_fill["payload"]["price_krw"] >= 75000.0, exit_fill["payload"]


def test_drain_operator_exits_poll_failure_falls_back_to_last_seen(tmp_path):
    import json as _json
    from types import SimpleNamespace

    from stockbot.app.runtime.observe_loop import _drain_operator_exits

    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("000660", _snap(price=71500.0), now=_NOW)  # last_seen 채움(관리 틱 소관)
    assert _pos(book, "000660").last_seen_price == 71500.0
    req_dir = tmp_path / "requests"
    req_dir.mkdir()
    (req_dir / "manual_exit_000660.json").write_text(
        _json.dumps({"action": "manual_exit", "symbol": "000660", "reason": "test"})
    )

    class _BrokenFeed:
        def get_snapshot(self, sym):
            raise RuntimeError("quote down")

    _drain_operator_exits(req_dir, book, SimpleNamespace(feed=_BrokenFeed()), _NOW)
    assert not _has_pos(book, "000660")  # last_seen 폴백으로 집행(드레인이 죽지 않음)


# ═══════════════════════════════════════════════════════════════════════════════════════
# STR-2: 패스 상단에서 단일 장부의 US 항을 갱신한다(판정은 shadow_lifecycle 소관 —
# 수식·경우의 수는 tests/unit/test_shadow_risk_gates.py::TestSingleLedgerUsSide 가 잠근다)
# ═══════════════════════════════════════════════════════════════════════════════════════
def test_observe_once_applies_the_single_ledger_us_side(tmp_path):
    from stockbot.portfolio.capital_accounting import ShadowSideTotals

    us = ShadowSideTotals(
        realized_net_total=1_000.0, realized_net_today=-200.0, unrealized=50.0,
        gross=30_000.0, open_risk=500.0,
    )
    seen: list[datetime] = []

    def _source(now):
        seen.append(now)
        return us, 1_300.0, None, True

    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        observe_once(
            rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW, us_side_source=_source,
        )

    assert seen == [_NOW]                       # 패스당 1회 판독(후보 수와 무관)
    assert book._us_side.nav_basis == "KR_PLUS_US"
    assert book._us_realized_today_usd_frozen == -200.0   # 정산 후라 그 값이 동결된다
    assert book._us_side.gross_krw == 30_000.0 * 1_300.0
    assert book._us_side.open_risk_krw == 500.0 * 1_300.0
    assert book._us_side.today_pnl_krw == (-200.0 + 50.0) * 1_300.0


def test_comparison_arms_get_the_same_us_side_as_the_operational_book(tmp_path):
    """safety-audit F7: arm 과 운영 book 의 게이트 기준이 같아야 cohort 비교가 성립한다.

    US 노출은 arm 별 사실이 아니라 셋이 공유하는 외부 사실이다 — arm 만 KR_ONLY 로 두면 같은
    후보가 arm 마다 다른 분모·다른 heat 로 평가된다.
    """
    from stockbot.portfolio.capital_accounting import ShadowSideTotals
    from stockbot.shared.contracts.shadow_comparison import ShadowComparisonArm

    us = ShadowSideTotals(
        realized_net_total=1_000.0, realized_net_today=-200.0, unrealized=50.0,
        gross=30_000.0, open_risk=500.0,
    )
    calls: list[datetime] = []

    def _source(now):
        calls.append(now)
        return us, 1_300.0, None, True

    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        arm = ShadowComparisonArm.DETERMINISTIC_BASELINE
        arm_dir = shadow_comparison_book_dir(rt.partition.log_dir, arm.value)
        comparison = ShadowComparisonRuntime(
            arm=arm,
            book=ShadowBook(arm_dir, run_id=f"{rt.run_id}-arm", max_stop_pct_swing=0.49),
            approval_gate=ShadowComparisonGate(
                rt.partition.state_dir, arm=arm, claims_dir=arm_dir,
            ),
        )
        observe_once(
            rt, obs, candidates=[_cand()], shadow_book=book,
            shadow_comparison_books=(comparison,), now=_NOW, us_side_source=_source,
        )

    assert calls == [_NOW]                    # 판독·FX 조회는 패스당 1회(arm 마다 재조회 금지)
    for target in (book, comparison.book):
        assert target._us_side.nav_basis == "KR_PLUS_US"
        assert target._us_side.gross_krw == 30_000.0 * 1_300.0
        assert target._us_side.open_risk_krw == 500.0 * 1_300.0


def test_observe_once_without_a_source_leaves_the_us_side_absent(tmp_path):
    """미주입 = US 항 없음(KR_ONLY) — 이 변경 전과 같은 판정이고 조용한 차단이 아니다."""
    price = [_PRICE_HI]
    rt, http = _runtime(tmp_path, price)
    with http:
        obs = build_observe_runtime(rt)
        book = ShadowBook(rt.partition.log_dir, run_id=rt.run_id, max_stop_pct_swing=0.49)
        observe_once(rt, obs, candidates=[_cand()], shadow_book=book, now=_NOW)
    assert book._us_side.nav_basis == "KR_ONLY"
    assert book._us_side.untrusted_reason is None


class TestMakeUsSideSource:
    """합성 루트가 조립하는 판독기 — US 장부 경로(settings) + 환율 캐시(night_market)."""

    def _settings(self, tmp_path):
        return Settings({"US_DATA_STATE_DIR": str(tmp_path / "us-state")}, source="<test>")

    def _write_book(self, tmp_path, *, realized_net_usd_total=7.5, **equity):
        from stockbot.shared.us_paths import US_SHADOW_BOOK_FILENAME

        path = tmp_path / "us-state" / US_SHADOW_BOOK_FILENAME
        write_json(path, {
            "schema_version": "us_shadow_book.v2",
            "pending": [], "positions": {},
            "realized_net_usd_total": realized_net_usd_total,
            "equity": {"realized_net_usd_today": 0.0,
                       "today_trading_date": "2026-06-25", **equity},
        })
        return path

    def test_absent_book_is_unknown_and_never_calls_fx(self, tmp_path):
        from stockbot.app.runtime.observe_loop import make_us_side_source

        def _fx(_now):
            raise AssertionError("US 장부가 없으면 환율을 조회하지 않는다")

        source = make_us_side_source(self._settings(tmp_path), fx_quote=_fx)
        assert source(_NOW) == (None, None, None, True)

    def test_present_book_reads_totals_and_fx(self, tmp_path):
        from stockbot.app.runtime.observe_loop import make_us_side_source

        self._write_book(tmp_path)
        source = make_us_side_source(
            self._settings(tmp_path), fx_quote=lambda _now: (1_300.0, "t"),
        )
        totals, fx, untrusted, _settled = source(_NOW)
        assert untrusted is None and fx == 1_300.0
        assert totals is not None and totals.realized_net_total == 7.5

    def test_corrupt_book_is_reported_untrusted(self, tmp_path):
        from stockbot.app.runtime.observe_loop import make_us_side_source
        from stockbot.shared.us_paths import US_SHADOW_BOOK_FILENAME

        path = tmp_path / "us-state" / US_SHADOW_BOOK_FILENAME
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("{ not json", encoding="utf-8")
        source = make_us_side_source(
            self._settings(tmp_path), fx_quote=lambda _now: (1_300.0, "t"),
        )
        totals, fx, untrusted, _settled = source(_NOW)
        assert (totals, fx) == (None, None) and untrusted

    def test_an_inert_book_skips_the_fx_call(self, tmp_path):
        """safety-audit F6: 기여가 전 축 0 인 장부는 어떤 환율을 곱해도 결과가 같다 — 조회 생략."""
        from stockbot.app.runtime.observe_loop import make_us_side_source

        def _fx(_now):
            raise AssertionError("환산할 것이 0 이면 환율을 조회하지 않는다")

        self._write_book(tmp_path, realized_net_usd_total=0.0)
        source = make_us_side_source(self._settings(tmp_path), fx_quote=_fx)
        totals, fx, untrusted, _settled = source(_NOW)
        assert totals is not None and totals.is_inert()
        assert (fx, untrusted) == (None, None)

    def test_the_us_session_settled_verdict_follows_the_et_clock(self, tmp_path):
        """동결 가드(F2)의 술어 — ET 날짜의 정규장 종료 후에만 참."""
        from stockbot.app.runtime.observe_loop import us_session_settled
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar

        cal = UsTradingCalendar()
        # 2026-09-15 은 화요일(정규 거래일). ET = UTC-4(EDT).
        assert us_session_settled(datetime(2026, 9, 15, 14, 0, tzinfo=UTC), cal) is False  # 10:00 ET 장중
        assert us_session_settled(datetime(2026, 9, 15, 4, 0, tzinfo=UTC), cal) is False   # 00:00 ET 개장 전
        assert us_session_settled(datetime(2026, 9, 15, 21, 0, tzinfo=UTC), cal) is True   # 17:00 ET 폐장 후
        assert us_session_settled(datetime(2026, 9, 16, 3, 0, tzinfo=UTC), cal) is True    # 23:00 ET 같은 날 야간
        assert us_session_settled(datetime(2026, 9, 13, 14, 0, tzinfo=UTC), cal) is True   # 일요일 = 세션 없음
