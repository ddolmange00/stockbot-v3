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

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import (
    ScenarioQueueReloader,
    build_observe_runtime,
    observe_once,
)
from stockbot.app.runtime.order_loop import build_order_runtime, order_tick
from stockbot.markets.kr.feed.kis_indicator_feed import (
    INTEGRITY_EMPTY_SERIES,
    INTEGRITY_FETCH_FAILED,
    INTEGRITY_MERGE_GAP,
    INTEGRITY_SERIES_TRUNCATED,
    IntradayBarIntegrity,
)
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.paths import candidates_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings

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


def _view(level: float = _LEVEL) -> CandidateItem:
    return CandidateItem(
        symbol=SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(resistance=level, support=70_000.0),
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", scenario_entry=level, scenario_stop=70_000.0,
    )


def _breakout_rec(level: float = _LEVEL) -> ScenarioRecord:
    return ScenarioRecord(
        symbol=SYM, playbook="SWING_BREAKOUT", archetype=Archetype.BREAKOUT,
        entry1=level, stop=70_000.0, candidate_view=_view(level), target=80_000.0,
        zone_lo=71_000.0, zone_hi=72_500.0, style="SWING",
    )


def _ledger(
    tmp_path: Path, level: float = _LEVEL
) -> tuple[ScenarioQueueReloader, ScenarioQueueStore]:
    store = ScenarioQueueStore(tmp_path / "state" / "scenario_queue.json")
    store.enqueue(_breakout_rec(level), data_quality="OK", now=_NOW)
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


def _observe_passes(
    tmp_path: Path, feed, *, level: float = _LEVEL, passes: int = 2, store=None, ledger=None
):
    """pass1 = 돌파 래치(WATCH→RETEST_ARMED) · pass2.. = 홀드 판정(여기가 검증 지점)."""
    if ledger is None:
        ledger, store = _ledger(tmp_path, level)
    http = httpx.Client(transport=_router())
    rt = build_live_runtime(_settings(tmp_path), now_iso=NOW_ISO, nonce="ab12", http=http)
    view = _view(level)
    armed = None
    with http:
        obs = build_observe_runtime(rt, indicators=feed)
        for i in range(passes):
            observe_once(rt, obs, candidates=[view], entry_ledger=ledger, now=_NOW)
            if i == 0:
                armed = _state(store)
    return armed, _state(store), store


def _observe_two_passes(tmp_path: Path, feed, *, store=None, ledger=None):
    return _observe_passes(tmp_path, feed, store=store, ledger=ledger)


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
    """scenario-less(no_support_zone) 후보 — fresh 확정 종가로만 좌표가 살아난다.

    STR-3(2026-09-15): 구 픽스처는 ``no_stop_level`` + 단타 셋업이었다 — 그 복구 레버(진입 TF
    ``intraday_swing_low`` 를 스톱 floor 로 우선)는 ``eod_flatten`` 게이트였고 단타 폐기와 함께
    삭제됐다. 스윙 셋업에는 그 레버가 없으므로(선언 구조 부재 = honest-skip) fresh **가격**으로
    복구되는 사유로 바꾼다 — 무결성 가드의 대상(같은 fetch 의 절단 시 값 폐기)은 동일하다.
    """
    return CandidateItem(
        symbol="000880", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(),
        playbook_levels={"SWING_PULLBACK_BUY": KeyLevels(
            support=100.0, support_zone_hi=100.0, support_zone_lo=96.0, support_zone_count=2,
        )},
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", atr_at_scan=5.0,
        scenario_entry=100.0, scenario_stop=None, scenario_target=None,
        scenario_gap_reason="no_support_zone",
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


# ══════════════════ A2: deny 원장 과기록 + would_trigger 거짓 (safety-auditor S3) ══════════
# 결함: ``_retest_bars_degraded`` 가 RETEST_ARMED ∧ 버퍼 부재인 **매 틱** 불리는데 원장 행을
# 무조건 ``would_trigger=True`` 로 새로 append 했다. ①되돌림이 오지도 않은 틱(근사였어도 확증
# 불가)까지 "격발할 뻔했다"로 계상 ②5초 틱이면 심볼당 하루 최대 ~4.7k 행 → 사유별 집계가 사건
# 수가 아니라 결손 지속시간을 센다. 아래 둘이 그 두 축을 각각 못박는다.

# 근사 폴백으로도 확증되지 않는 좌표: 레벨 71,000 → 돌파는 성립(72,600 > 71,355)하지만 되돌림
# 터치가 없다(저가 72,000 > 71,000*1.005 = 71,355). 즉 "결손이 아니었어도 이 틱엔 격발 안 했다".
_LEVEL_NO_PULLBACK = 71_000.0


def test_deny_would_trigger_false_when_approximation_would_not_have_confirmed(tmp_path):
    """되돌림 없는 틱의 deny 행은 would_trigger=False — 원장이 격발 후보 수를 부풀리지 않는다."""
    feed = _Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED, INTEGRITY_EMPTY_SERIES))
    armed, final, _store = _observe_passes(tmp_path, feed, level=_LEVEL_NO_PULLBACK)
    assert armed is ScenarioState.RETEST_ARMED
    assert final is ScenarioState.RETEST_ARMED
    rows = _deny_rows(tmp_path)
    assert [r["reason"] for r in rows] == ["bar_integrity_degraded"]
    assert rows[0]["would_trigger"] is False, "되돌림 없는 틱을 격발 후보로 계상(구판 무조건 True)"


def test_deny_would_trigger_true_only_when_pullback_actually_held(tmp_path):
    """대조군: 같은 결손이라도 근사가 확증했을 좌표(_LEVEL)면 would_trigger=True 로 남는다.

    위 테스트와 쌍 — 필드가 '항상 False'로 뒤집힌 게 아니라 **판정**되고 있음을 증명한다."""
    feed = _Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED, INTEGRITY_EMPTY_SERIES))
    _armed, final, _store = _observe_passes(tmp_path, feed)
    assert final is ScenarioState.RETEST_ARMED
    rows = _deny_rows(tmp_path)
    assert len(rows) == 1
    assert rows[0]["would_trigger"] is True


def test_deny_row_written_once_per_symbol_reason_and_trading_date(tmp_path):
    """결손이 이어져도 원장 행은 심볼x사유x거래일 1건 — 구판은 armed 틱마다 1건씩(여기선 4건)."""
    feed = _Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED, INTEGRITY_EMPTY_SERIES))
    _armed, final, _store = _observe_passes(tmp_path, feed, passes=5)
    assert final is ScenarioState.RETEST_ARMED, "보류 계약은 그대로(전이 0)"
    rows = _deny_rows(tmp_path)
    assert len(rows) == 1, f"틱마다 중복 append(과기록): {len(rows)}행"


def test_repeated_degraded_ticks_still_withhold_confirmation(tmp_path):
    """dedup 은 **원장만** 줄인다 — 보류(전이 0) 자체는 매 틱 유지되어야 한다(과차단/과통과 0)."""
    feed = _Feed(integrity=_integrity(INTEGRITY_SERIES_TRUNCATED, INTEGRITY_EMPTY_SERIES))
    _armed, final, store = _observe_passes(tmp_path, feed, passes=4)
    assert final is ScenarioState.RETEST_ARMED
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED


# ══════════ A5: 관리 경로 live_swing_low 무가드 비대칭 (safety-auditor S3) ══════════════════
# 결함: 진입 경로(C1c 확증·rescue 스톱)는 W3-T4a 로 무결성 seam 을 걸었는데, **관리 경로**는
# ``get_intraday_swing_low()`` 반환값을 그대로 ``ManageContext.live_swing_low`` 로 넣었다.
# 스톱은 raise-only 라 하향은 없지만, 절단된 시리즈의 스윙 저는 진짜 저점보다 **높게** 나오므로
# 손상 버퍼가 스톱을 실제 구조 위로 **조기 상향**시킨다(= 정상 흔들림에 조기 손절).
# 계약: FETCH_FAILED·SERIES_TRUNCATED → live_swing_low=None(구조 트레일 미갱신·기존 스톱 유지) +
#       사유 로그 · MERGE_GAP·EMPTY_SERIES 는 기록 전용(통과) · healthy 는 byte-identical.
_MANAGE_SYM = "005930"


class _ManageFeed(_Feed):
    """구조 트레일을 실제로 발화시키는 스윙 저(70,200)를 내는 feed.

    70,200 을 고른 이유: 구조 후보 = 70,200x0.999 = 70,129.8 로 **본전 래칫(70,000)보다 위**다.
    값이 더 낮으면 억제해도 본전 래칫이 같은 자리를 채워 억제 효과가 관측되지 않는다."""

    def __init__(self, integrity: IntradayBarIntegrity | None) -> None:
        super().__init__(integrity=integrity, bars=(), swing_low=70_200.0)

    def get_completed_bars(self, symbol):
        return None


def _managed_position():
    from stockbot.position.models import Position, PositionState

    # test_position_manager::test_structure_lo_raise_still_fires_when_no_exit_due 좌표 변형:
    # high_water 70,600(MFE +0.6R ≥ arm 0.5R) · price 70,300 < tp1 71,000 · live_swing_low 70,200
    # → 구조 트레일 후보 70,129.8 > 본전 래칫 70,000 > current 69,000 → TRAIL(structure_lo_raise).
    return Position(
        run_id="prod-20260626T0100Z-ab12", symbol=_MANAGE_SYM, entry_price=70_000.0,
        initial_stop=69_000.0, per_share_risk=1_000.0, qty_initial=100, qty_open=100,
        current_stop=69_000.0, high_water_price=70_600.0, state=PositionState.INITIAL_RISK,
    )


def _manage_once(tmp_path: Path, feed):
    """order 루프 관리 틱 1회 — (row, 사용된 live_swing_low 없음: 결과 stop 으로 관측)."""
    from dataclasses import replace as _replace

    from stockbot.app.runtime.order_loop import _manage_position
    from stockbot.position.models import ManageParams

    http = httpx.Client(transport=_router())
    runtime = build_live_runtime(
        _order_settings(tmp_path), now_iso=NOW_ISO, nonce="ab12", http=http
    )
    with http:
        rt = build_order_runtime(
            runtime,
            manage_params=ManageParams(
                winner_conviction_modulated=False, pyramid_conviction_gated=False
            ),
        )
        rt = _replace(rt, indicators=feed, kospi_regime_feed=None)
        pos = _managed_position()
        snap = PriceSnapshot(
            symbol=_MANAGE_SYM, ts_iso="2026-06-26T04:59:58+00:00", price=70_300.0,
            bid=70_250.0, ask=70_350.0, vwap=70_200.0, day_high=70_800.0, day_low=68_900.0,
            volume=1_000_000.0,
        )
        row, _ = _manage_position(
            runtime, rt, {_MANAGE_SYM: pos}, pos, snap,
            sell_qty_at_submit=100, has_working_sell=False, has_working_buy=False,
            now=_NOW, age_now_fn=lambda: _NOW, max_snapshot_age_sec=1_000_000.0,
        )
    return row


def test_manage_structure_trail_uses_swing_low_when_bars_are_intact(tmp_path):
    """기준선(대조군): 무결성 OK 면 종전대로 구조 트레일이 스톱을 올린다 — 아래 억제가
    '원래 일어나던 상향'을 막는다는 증거."""
    row = _manage_once(tmp_path, _ManageFeed(_integrity()))
    assert row.reason == "structure_lo_raise"
    assert row.new_stop_loss is not None and row.new_stop_loss > 70_000.0


def test_manage_withholds_swing_low_when_bars_truncated(tmp_path):
    """SERIES_TRUNCATED = 그 아래 구간 결손 확정 → 스윙 저를 버린다(스톱 조기 상향 0)."""
    row = _manage_once(
        tmp_path,
        _ManageFeed(_integrity(INTEGRITY_SERIES_TRUNCATED, truncation_reason="MAX_PAGES")),
    )
    assert row.reason != "structure_lo_raise", "손상 버퍼의 스윙 저로 스톱이 상향됨"
    # 본전 래칫(70,000)은 별개 규칙이라 살아 있다 — 억제된 것은 **구조 트레일 상향분**뿐이다.
    assert row.new_stop_loss is None or row.new_stop_loss <= 70_000.0


def test_manage_withholds_swing_low_when_fetch_failed(tmp_path):
    """FETCH_FAILED = 예외로 못 받은 것 → 동일하게 버린다(같은 갈래·같은 처리)."""
    row = _manage_once(tmp_path, _ManageFeed(_integrity(INTEGRITY_FETCH_FAILED)))
    assert row.reason != "structure_lo_raise"
    assert row.new_stop_loss is None or row.new_stop_loss <= 70_000.0


def test_manage_merge_gap_is_recorded_only_and_still_trails(tmp_path):
    """MERGE_GAP·EMPTY_SERIES 는 기록 전용(T5 계약 동일) — 차단하면 정상 종목 몰살(과차단)."""
    row = _manage_once(
        tmp_path,
        _ManageFeed(_integrity(INTEGRITY_MERGE_GAP, INTEGRITY_EMPTY_SERIES, merge_gap_bars=7)),
    )
    assert row.reason == "structure_lo_raise"


def test_manage_feed_without_integrity_seam_is_byte_identical(tmp_path):
    """무결성 seam 없는 feed(구 배선·NullIndicatorFeed) = 판정 근거 없음 = 종전 거동."""

    class _SeamlessManageFeed(_LegacyFeed):
        def get_intraday_swing_low(self, symbol):
            return 70_200.0

    row = _manage_once(tmp_path, _SeamlessManageFeed())
    assert row.reason == "structure_lo_raise"


def test_manage_withholding_never_lowers_the_existing_stop(tmp_path):
    """억제는 **단조**여야 한다: 값을 버려도 기존 스톱은 그대로(EXIT 안전 경로 무접촉)."""
    row = _manage_once(tmp_path, _ManageFeed(_integrity(INTEGRITY_FETCH_FAILED)))
    assert row.new_stop_loss is None or row.new_stop_loss >= 69_000.0


def test_intraday_bars_degraded_predicate_matches_t5_contract():
    """A5 가 진입/관리 양쪽에서 쓰는 술어 자체를 못박는다(두 호출부가 같은 seam 을 공유).

    observe(shadow) 관리 경로도 같은 함수를 부르므로 이 계약이 양 루프의 파리티다."""
    from stockbot.app.runtime.observe_loop import intraday_bars_degraded

    assert intraday_bars_degraded(_Feed(integrity=_integrity(INTEGRITY_FETCH_FAILED)), SYM)
    assert intraday_bars_degraded(_Feed(integrity=_integrity(INTEGRITY_SERIES_TRUNCATED)), SYM)
    # 기록 전용 사유·무결성 OK·seam 없는 feed·None feed = 판정 근거 없음(과차단 금지)
    assert not intraday_bars_degraded(_Feed(integrity=_integrity(INTEGRITY_MERGE_GAP)), SYM)
    assert not intraday_bars_degraded(_Feed(integrity=_integrity(INTEGRITY_EMPTY_SERIES)), SYM)
    assert not intraday_bars_degraded(_Feed(integrity=_integrity()), SYM)
    assert not intraday_bars_degraded(_Feed(integrity=None), SYM)
    assert not intraday_bars_degraded(_LegacyFeed(), SYM)
    assert not intraday_bars_degraded(None, SYM)
