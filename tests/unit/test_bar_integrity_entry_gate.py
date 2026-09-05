"""W3-T4a: 분봉 무결성(IntradayBarIntegrity)의 **진입 경로** 배선 계약.

W3-T5 가 feed 층에 사유를 실었지만(``get_intraday_bar_integrity``) 소비자는 여전히 ``bars=None`` 하나만
보고 세션 스칼라 근사로 조용히 내려갔다 — "분봉 미지원 feed/무거래"와 "우리가 못 받은 것"이 호출부에서
구분 불가라, 확증 못 한 리테스트가 확증처럼 소비되고 절단된 시리즈의 스윙 저가 rescue 좌표가 됐다(§3-O②).

여기서 못박는 계약:
- 차단 사유(FETCH_FAILED·SERIES_TRUNCATED) ∧ 버퍼 부재 → C1c 리테스트 **미확증**(전이 0·래치 유지) +
  entry_deny.v1 원장 1행(reason=bar_integrity_degraded·features=사유 스냅샷+stage).
- 기록 전용 사유(MERGE_GAP·EMPTY_SERIES)는 **차단하지 않는다**(KR 세션 내부 결번 실측 = 과차단 함정).
- rescue 스톱 재산출은 degraded 면 값을 버린다(기존 스톱 무접촉·SL 하향 0).
- 무결성 seam 이 없는 feed(NullIndicatorFeed·구 stub) = 종전 거동 byte-identical, 원장 파일 생성 0.
- 무사건 틱 I/O 0(거절이 없으면 DenyLedger 자체를 만들지 않는다).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import httpx
from trade.entry.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from trade.infra.runtime.live_boot import build_live_runtime
from trade.infra.runtime.observe_loop import (
    ScenarioQueueReloader,
    build_observe_runtime,
    observe_once,
)
from trade.infra.runtime.order_loop import build_order_runtime, order_tick
from trade.observe.feed.kis_indicator_feed import (
    INTEGRITY_EMPTY_SERIES,
    INTEGRITY_FETCH_FAILED,
    INTEGRITY_MERGE_GAP,
    INTEGRITY_SERIES_TRUNCATED,
    IntradayBarIntegrity,
)
from trade.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.paths import candidates_dir
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
NOW_ISO = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 5, 0, tzinfo=UTC)  # 금요일 14:00 KST(연속세션)
_TRADING_DATE = "2026-06-26"
SYM = "000660"
ACCT = "12345678"

# 리테스트 좌표: 반전 지지 = 72,100. 스냅샷(현재가 72,600 · 저가 72,000)이면
#   돌파: 72,600 > 72,100*1.005 = 72,460.5  → WATCH→RETEST_ARMED
#   확증: 저가 72,000 ≤ 72,460.5(터치) ∧ 종가 72,600 ≥ 72,100(홀드) → RETEST_ARMED→TRIGGERED
# 즉 **세션 스칼라 근사만으로 확증되는 좌표**다 — degraded 일 때 그 확증이 보류되는지가 이 파일의 요지.
_LEVEL = 72_100.0


class _Feed:
    """분봉 무결성 seam 을 가진 지표 feed stub(진짜 KisIndicatorFeed 표면과 동일 이름)."""

    def __init__(
        self,
        *,
        integrity: IntradayBarIntegrity | None = None,
        bars: tuple = (),
        swing_low: float | None = None,
    ) -> None:
        self._integrity = integrity
        self._bars = bars
        self._swing_low = swing_low
        self.integrity_calls: list[str] = []

    def get_rvol(self, symbol, today_volume=None):
        return 3.0

    def get_atr(self, symbol):
        return 1000.0

    def get_rsi(self, symbol):
        return None

    def get_intraday_confirmed_bars(self, symbol):
        return self._bars or None

    def get_intraday_swing_low(self, symbol):
        return self._swing_low

    def get_intraday_bar_integrity(self, symbol):
        self.integrity_calls.append(symbol)
        return self._integrity


class _LegacyFeed:
    """무결성 seam 이 **없는** feed(구 배선·NullIndicatorFeed 계열) — byte-identical 증명용."""

    def get_rvol(self, symbol, today_volume=None):
        return 3.0

    def get_atr(self, symbol):
        return 1000.0

    def get_rsi(self, symbol):
        return None

    def get_intraday_confirmed_bars(self, symbol):
        return None

    def get_intraday_swing_low(self, symbol):
        return None


def _integrity(*reasons: str, **over) -> IntradayBarIntegrity:
    kw = {"fetched_at": _NOW, "reasons": tuple(reasons)}
    kw.update(over)
    return IntradayBarIntegrity(**kw)  # type: ignore[arg-type]


# ------------------------------- KIS mock transport -------------------------------

_PRICE = {
    "rt_cd": "0",
    "output": {
        "stck_prpr": "72600", "wghn_avrg_stck_prc": "72500",
        "stck_hgpr": "73000", "stck_lwpr": "72000", "acml_vol": "1000000",
    },
}
_BOOK = {"rt_cd": "0", "output1": {"bidp1": "72500", "askp1": "72600"}}


def _router() -> httpx.MockTransport:
    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(
                200,
                json={
                    "rt_cd": "0", "output1": [],
                    "output2": [{"tot_evlu_amt": "20000000", "dnca_tot_amt": "20000000"}],
                },
            )
        if "inquire-price" in path:
            return httpx.Response(200, json=_PRICE)
        if "inquire-asking-price" in path:
            return httpx.Response(200, json=_BOOK)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})

    return httpx.MockTransport(handler)


def _settings(tmp_path: Path, **over) -> Settings:
    base = {
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
    }
    base.update(over)
    return Settings(base, "test")


# ------------------------------- scenario fixtures -------------------------------


def _view() -> CandidateItem:
    return CandidateItem(
        symbol=SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(resistance=_LEVEL, support=70_000.0),
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", scenario_entry=_LEVEL, scenario_stop=70_000.0,
    )


def _breakout_rec() -> ScenarioRecord:
    return ScenarioRecord(
        symbol=SYM, playbook="SWING_BREAKOUT", archetype=Archetype.BREAKOUT,
        entry1=_LEVEL, stop=70_000.0, candidate_view=_view(), target=80_000.0,
        zone_lo=71_000.0, zone_hi=72_500.0, style="SWING",
    )


def _ledger(tmp_path: Path) -> tuple[ScenarioQueueReloader, ScenarioQueueStore]:
    store = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    store.enqueue(_breakout_rec(), data_quality="OK", now=_NOW)
    return ScenarioQueueReloader(_settings(tmp_path), store=store), store


def _deny_rows(tmp_path: Path) -> list[dict]:
    rows: list[dict] = []
    for f in sorted(tmp_path.rglob("entry_deny-*.jsonl")):
        for line in f.read_text(encoding="utf-8").splitlines():
            if line.strip():
                rows.append(json.loads(line))
    return rows


def _state(store: ScenarioQueueStore) -> ScenarioState | None:
    recs = store.active_records()
    return recs[0].state if recs else None


def _observe_two_passes(tmp_path: Path, feed, *, store=None, ledger=None):
    """pass1 = 돌파 래치(WATCH→RETEST_ARMED) · pass2 = 홀드 판정(여기가 검증 지점)."""
    if ledger is None:
        ledger, store = _ledger(tmp_path)
    http = httpx.Client(transport=_router())
    rt = build_live_runtime(_settings(tmp_path), now_iso=NOW_ISO, nonce="ab12", http=http)
    with http:
        obs = build_observe_runtime(rt, indicators=feed)
        observe_once(rt, obs, candidates=[_view()], entry_ledger=ledger, now=_NOW)
        armed = _state(store)
        observe_once(rt, obs, candidates=[_view()], entry_ledger=ledger, now=_NOW)
    return armed, _state(store), store


# ============================ observe_loop (shadow) ============================


def test_observe_healthy_feed_confirms_retest_and_writes_no_deny(tmp_path):
    """기준선(뮤테이션 대조군): 무결성 OK 면 종전대로 세션 스칼라 근사가 확증한다 —
    아래 degraded 테스트들이 '원래 확증되던 것'을 보류시킨다는 증거."""
    feed = _Feed(integrity=_integrity(INTEGRITY_EMPTY_SERIES))  # 기록 전용 사유 = ok
    armed, final, _store = _observe_two_passes(tmp_path, feed)
    assert armed is ScenarioState.RETEST_ARMED
    assert final is ScenarioState.TRIGGERED
    assert _deny_rows(tmp_path) == []
    # 무사건 틱 I/O 0: 거절이 없으면 원장(health sidecar 포함)을 만들지도 않는다.
    assert list(tmp_path.rglob("entry_deny_health.json")) == []


def test_observe_fetch_failed_withholds_retest_confirmation_and_denies(tmp_path):
    """FETCH_FAILED = 예외로 못 받은 것 → 근사 폴백 금지(미확증·래치 유지) + 원장 1행."""
    feed = _Feed(
        integrity=_integrity(
            INTEGRITY_FETCH_FAILED, INTEGRITY_EMPTY_SERIES, error="KisApiError('EGW00201')"
        )
    )
    armed, final, _store = _observe_two_passes(tmp_path, feed)
    assert armed is ScenarioState.RETEST_ARMED
    assert final is ScenarioState.RETEST_ARMED, "확정 결손인데 근사로 확증됨(조용한 폴백 잔존)"
    rows = _deny_rows(tmp_path)
    assert [r["reason"] for r in rows] == ["bar_integrity_degraded"]
    row = rows[0]
    assert row["schema_version"] == "entry_deny.v1"
    assert row["symbol"] == SYM and row["source"] == "shadow" and row["action"] == "REJECT"
    assert row["would_trigger"] is True
    assert row["trading_date"] == _TRADING_DATE
    assert row["features"]["stage"] == "retest_confirm"
    assert row["features"]["reasons"] == [INTEGRITY_FETCH_FAILED, INTEGRITY_EMPTY_SERIES]
    assert row["features"]["error"] == "KisApiError('EGW00201')"


def test_observe_series_truncated_withholds_retest_confirmation(tmp_path):
    """SERIES_TRUNCATED = 요청 floor 미도달(그 아래 결손 확정) → 동일하게 보류."""
    feed = _Feed(
        integrity=_integrity(
            INTEGRITY_SERIES_TRUNCATED,
            INTEGRITY_EMPTY_SERIES,
            truncated_at="123000",
            truncation_reason="MAX_PAGES",
            pages_fetched=13,
        )
    )
    _armed, final, _store = _observe_two_passes(tmp_path, feed)
    assert final is ScenarioState.RETEST_ARMED
    rows = _deny_rows(tmp_path)
    assert len(rows) == 1
    assert rows[0]["features"]["truncation_reason"] == "MAX_PAGES"
    assert rows[0]["features"]["truncated_at"] == "123000"


def test_observe_merge_gap_is_recorded_only_not_blocking(tmp_path):
    """MERGE_GAP 은 기록 전용(KR 1m 119/125 세션이 내부 결번을 가진 실측) — 차단하면 정상 종목 몰살."""
    feed = _Feed(
        integrity=_integrity(
            INTEGRITY_MERGE_GAP, INTEGRITY_EMPTY_SERIES, merge_gap_bars=7,
            gap_from="101000", gap_to="101600",
        )
    )
    _armed, final, _store = _observe_two_passes(tmp_path, feed)
    assert final is ScenarioState.TRIGGERED
    assert _deny_rows(tmp_path) == []


def test_observe_feed_without_integrity_seam_is_byte_identical(tmp_path):
    """무결성 seam 이 없는 feed = 판정 근거 없음 = 종전 거동(확증) + 원장 파일 0(과차단 금지)."""
    _armed, final, _store = _observe_two_passes(tmp_path, _LegacyFeed())
    assert final is ScenarioState.TRIGGERED
    assert _deny_rows(tmp_path) == []
    assert list(tmp_path.rglob("entry_deny_health.json")) == []


def test_observe_integrity_not_queried_when_buffer_present(tmp_path):
    """버퍼가 있으면 무결성을 묻지 않는다 — 확정봉 판정이 이미 이기고 있어 물을 이유가 없다.

    (절단은 **오래된** 구간을 깎아 터치를 지울 뿐이라 억제 방향 = 확정봉 경로는 안전.)"""

    class _Bar:
        open, high, low, close = 72_200.0, 72_800.0, 72_050.0, 72_600.0

    feed = _Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED), bars=(_Bar(), _Bar()))
    _armed, final, _store = _observe_two_passes(tmp_path, feed)
    assert final is ScenarioState.TRIGGERED         # 확정봉 터치+홀드
    assert feed.integrity_calls == []               # 리테스트 경로에서 무결성 조회 0
    assert _deny_rows(tmp_path) == []


def test_observe_degraded_does_not_block_break_latch_or_abort(tmp_path):
    """과차단 금지 락: (WATCH→RETEST_ARMED) 돌파 래치와 하방 무효화(ABORTED)는 **스칼라 close** 판정이라
    분봉 무결성과 무관하다 — 여기까지 막으면 죽은 래치가 영구 잔류한다."""
    ledger, store = _ledger(tmp_path)
    feed = _Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED))
    http = httpx.Client(transport=_router())
    rt = build_live_runtime(_settings(tmp_path), now_iso=NOW_ISO, nonce="ab12", http=http)
    with http:
        obs = build_observe_runtime(rt, indicators=feed)
        observe_once(rt, obs, candidates=[_view()], entry_ledger=ledger, now=_NOW)
    assert _state(store) is ScenarioState.RETEST_ARMED, "degraded 가 돌파 래치까지 막음(과차단)"
    # 하방 무효화: 큐 API 직접(스칼라 close 72,100*0.995=71,739.5 아래) → ABORTED terminal evict.
    t = store.advance_retest(
        lambda _s: (71_000.0, 70_900.0), buffer_pct=0.5, tol_pct=0.5, now=_NOW,
        bars_fn=lambda _s: None, bars_degraded_fn=lambda _s: True,
    )
    assert [x.to_state for x in t] == [ScenarioState.ABORTED]


# ------------------------- rescue 스톱 재산출 (observe 전용) -------------------------


def _rescue_candidate() -> CandidateItem:
    """scenario-less(no_stop_level) 후보 — 장중 스윙 저 + 확정 종가로만 좌표가 살아난다."""
    return CandidateItem(
        symbol="000880", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("INTRADAY_PULLBACK_RETEST",),
        key_levels=KeyLevels(),
        playbook_levels={"INTRADAY_PULLBACK_RETEST": KeyLevels(support=100.0)},
        activation_required=(), risk_flags=(), engine_votes=(),
        style="DAY", atr_at_scan=5.0,
        scenario_entry=100.0, scenario_stop=None, scenario_target=None,
        scenario_gap_reason="no_stop_level",
        scan_strategy="SCREENER_X", entry_strategy="PULLBACK_WAIT",
    )


def _write_candidate_file(tmp_path: Path) -> None:
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date=_TRADING_DATE, market="KR",
        scan_mode="CLOSE", created_at_utc=NOW_ISO,
        expires_at="2026-06-26T08:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="fake"),
        candidates=(_rescue_candidate(),), scan_profile="close_daily",
    )
    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / f"KR_CLOSE_{_TRADING_DATE}.json", cf.to_dict())


class _RescueFeed(_Feed):
    """rescue 좌표를 만들어내는 값(스윙 저 94 · 확정 종가 101)을 내는 feed."""

    class _Bar:
        open, high, low, close = 100.0, 102.0, 99.0, 101.0

    def __init__(self, integrity: IntradayBarIntegrity | None) -> None:
        super().__init__(integrity=integrity, bars=(self._Bar(),), swing_low=94.0)


def _run_rescue(tmp_path: Path, feed) -> ScenarioQueueStore:
    _write_candidate_file(tmp_path)
    store = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    ledger = ScenarioQueueReloader(_settings(tmp_path), store=store)
    http = httpx.Client(transport=_router())
    rt = build_live_runtime(_settings(tmp_path), now_iso=NOW_ISO, nonce="ab12", http=http)
    with http:
        obs = build_observe_runtime(rt, indicators=feed)
        observe_once(rt, obs, candidates=[], entry_ledger=ledger, now=_NOW)
    return store


def test_rescue_recomputes_stop_when_bars_are_intact(tmp_path):
    """대조군: 무결성 OK 면 rescue 가 좌표를 재산출해 큐에 적재한다(뮤테이션 기준선)."""
    store = _run_rescue(tmp_path, _RescueFeed(_integrity()))
    recs = store.active_records()
    assert [r.symbol for r in recs] == ["000880"]
    assert recs[0].coord_source == "intraday_rescue"
    assert _deny_rows(tmp_path) == []


def test_rescue_skipped_when_bars_degraded(tmp_path):
    """절단된 시리즈의 스윙 저는 진짜 저점보다 **높게** 나와 스톱을 실제 구조 위로 당긴다 —
    degraded 면 값을 버려 rescue 자체를 건너뛴다(기존 스톱 무접촉·SL 하향 0) + 원장 1행."""
    store = _run_rescue(
        tmp_path,
        _RescueFeed(_integrity(INTEGRITY_SERIES_TRUNCATED, truncation_reason="ANCHOR_STALLED")),
    )
    assert store.active_records() == [], "degraded 분봉으로 rescue 좌표가 만들어짐(스톱 오염)"
    rows = _deny_rows(tmp_path)
    assert len(rows) == 1, "rescue 보류가 원장에 남지 않음(침묵 skip)"
    assert rows[0]["features"]["stage"] == "rescue_stop"
    assert rows[0]["reason"] == "bar_integrity_degraded"
    assert rows[0]["would_trigger"] is False  # armed 후보가 아님(정직 표기)
    assert rows[0]["symbol"] == "000880"


# ============================== order_loop 파리티 ==============================


def _order_settings(tmp_path: Path) -> Settings:
    return _settings(
        tmp_path,
        KIS_ENV="prod",
        KIS_BASE_URL="https://openapi.koreainvestment.com:9443",
        CONFIRM_LIVE_TRADING="YES_I_UNDERSTAND",
        ENABLE_TRADING="true",
    )


def _order_two_ticks(tmp_path: Path, feed):
    store = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    store.enqueue(_breakout_rec(), data_quality="OK", now=_NOW)
    ledger = ScenarioQueueReloader(_order_settings(tmp_path), store=store)
    http = httpx.Client(transport=_router())
    runtime = build_live_runtime(_order_settings(tmp_path), now_iso=NOW_ISO, nonce="ab12", http=http)
    with http:
        rt = build_order_runtime(runtime, indicators=feed)
        res1 = order_tick(
            runtime, rt, {}, candidates=[_view()], account_equity=20_000_000.0,
            now=_NOW, entry_ledger=ledger,
        )
        armed = _state(store)
        res2 = order_tick(
            runtime, rt, {}, candidates=[_view()], account_equity=20_000_000.0,
            now=_NOW, entry_ledger=ledger,
        )
    assert res1.orders_submitted == 0 and res2.orders_submitted == 0  # 무발주 불변식
    return armed, _state(store)


def test_order_loop_parity_healthy_feed_confirms(tmp_path):
    """order 파리티 대조군: 무결성 OK → 종전대로 확증(shadow 와 같은 판정)."""
    armed, final = _order_two_ticks(tmp_path, _Feed(integrity=_integrity()))
    assert armed is ScenarioState.RETEST_ARMED
    assert final is ScenarioState.TRIGGERED


def test_order_loop_parity_degraded_withholds_and_denies(tmp_path):
    """order 루프도 동일하게 보류하고 **자기 파티션의 기존 DenyLedger** 로 사유를 남긴다
    (source='order' — shadow 와 축 분리)."""
    armed, final = _order_two_ticks(
        tmp_path, _Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED))
    )
    assert armed is ScenarioState.RETEST_ARMED
    assert final is ScenarioState.RETEST_ARMED
    rows = [r for r in _deny_rows(tmp_path) if r["reason"] == "bar_integrity_degraded"]
    assert len(rows) == 1
    assert rows[0]["source"] == "order"
    assert rows[0]["features"]["stage"] == "retest_confirm"


def test_order_loop_parity_feed_without_seam_is_byte_identical(tmp_path):
    """무결성 seam 없는 feed(구 배선) = 종전 확증 + bar_integrity deny 0."""
    armed, final = _order_two_ticks(tmp_path, _LegacyFeed())
    assert armed is ScenarioState.RETEST_ARMED
    assert final is ScenarioState.TRIGGERED
    assert [r for r in _deny_rows(tmp_path) if r["reason"] == "bar_integrity_degraded"] == []
