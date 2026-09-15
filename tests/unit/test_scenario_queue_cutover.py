"""S4-6c1 동등성 게이트 — candidate 파일경계 → 시나리오 큐 경계 컷오버.

증명 축(안전 계약: 게이트 약화 0):
  1. **CandidateItem 동등성** — 시나리오-보유 후보가 [구: 파일→parse_candidate_file→loader stamp] 와
     [신: intake 임베드→enqueue→디스크→reload→candidate_view] 두 경로에서 **동일한 CandidateItem** 으로
     복원된다(실직렬화 왕복). order_tick 은 candidate 리스트에 대해 결정론적 순수 평가이므로, 입력이
     동일하면 EntryEvalRow·트리거·게이트도 동일하다.
  2. **tick 진입 평가 동등성** — 위를 end-to-end 로 확인: 두 경로가 낳은 후보를 각각 order_tick 에 먹여
     ``entry_evals`` (활성/트리거/게이트/would_trigger)가 동일함을 assert.
  3. **F2 자격 정책 pin** — scenario-less(honest-skip) 후보는 큐에 미적재 = 진입 대상 제외(파일 경로는
     포함했었다). 이 divergence 는 **의도된 자격 정책**이며 skip 카운트로 관측된다.
"""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta

import httpx

from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.observe_loop import ScenarioQueueReloader
from stockbot.app.runtime.order_loop import build_order_runtime, order_tick
from stockbot.entry.conviction import ConvictionParams
from stockbot.scenario.scenario_intake import scenarios_from_candidates
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
    parse_candidate_file,
)
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence
from stockbot.shared.utils.env_loader import Settings

_PAPER_URL = "https://openapivts.koreainvestment.com:29443"
_PROD_URL = "https://openapi.koreainvestment.com:9443"
_NOW_ISO = "2026-05-30T06:00:00+00:00"
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
_ACCT = "12345678"
_EQUITY = 10_000_000.0
_SYM = "000660"
_EXPIRES = "2999-01-01T00:00:00+00:00"
_NOW = datetime(2026, 5, 29, 4, 0, 0, tzinfo=UTC)



# C1b conviction intent 게이트 직교화: 이 파일은 제출/사다리/shadow **역학**을 검증한다(등급 정책 아님)
# — 기본 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. A 컷을 최소 가능 점수(-1)까지 내려 전 후보
# A등급(게이트 무발동) 고정. 게이트 검증 = test_conviction_intent_gate.py + test_order_loop_entry.py.
_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)

def _holding_candidate(symbol: str = _SYM) -> CandidateItem:
    """A schema-valid, scenario-HOLDING SWING_BREAKOUT candidate: orb_high (72000) below the live
    price (72600) fires the watcher IMMEDIATE, and the scenario_* coords make it queue-eligible."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        # STR-3: 돌파 트리거는 S04 trigger_chain 2순위(prior_high). ``resistance`` 는 그 셋업의
        # stop_source 라 값이 있으면 사이저가 구조 스톱으로 전환돼 스톱 기하가 갈린다.
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _old_path_item(item: CandidateItem) -> CandidateItem:
    """Reconstruct the FILE path's CandidateItem: parse_candidate_file (the loader's C3) + the C1
    per-item expiry stamp (``replace(c, expires_at=cf.expires_at)``) — exactly what candidate_loader
    produced before the cutover, minus the deleted module."""
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date="2026-05-29", market="KR",
        scan_mode="INTRADAY", created_at_utc="2026-05-29T00:00:00+00:00",
        expires_at=_EXPIRES, data_quality=DataQuality(status="OK", provider="test"),
        candidates=(item,),
    )
    parsed = parse_candidate_file(cf.to_dict())
    return replace(parsed.candidates[0], expires_at=parsed.expires_at)


def _new_path_item(item: CandidateItem, tmp_path) -> CandidateItem:
    """The QUEUE path's CandidateItem: intake stamps the file expiry (as _enqueue_written_scenarios
    does), embeds candidate_view, enqueues, and a SEPARATE store instance rehydrates off disk — the
    real crash-reload path the trader loop uses."""
    stamped = replace(item, expires_at=_EXPIRES)
    recs = scenarios_from_candidates([stamped])
    assert len(recs) == 1
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(recs[0], now=_NOW)
    reloaded = ScenarioQueueStore(tmp_path / "scenario_queue.json")  # fresh = disk rehydrate
    active = reloaded.active_records()
    assert len(active) == 1
    return active[0].to_candidate_view()


# ── 1. CandidateItem 동등성 (실직렬화 왕복) ──────────────────────────────────────
def test_candidate_view_roundtrip_equals_file_path(tmp_path):
    item = _holding_candidate()
    old = _old_path_item(item)
    new = _new_path_item(item, tmp_path)
    assert new == old                          # dataclass 동등(전 필드)
    assert new.to_dict() == old.to_dict()      # 직렬화 표면도 동일(필드 드리프트 0)
    assert new.expires_at == _EXPIRES          # per-tick 만료 좌표가 큐 경로에서도 보존(게이트 충실도)


# ── 2. tick 진입 평가 동등성 (end-to-end) ────────────────────────────────────────
def _settings(tmp_path) -> Settings:
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": _PROD_URL, "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": _ACCT, "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "true",
            "DATA_STATE_DIR": str(tmp_path / "state"), "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        },
        "test",
    )


class _StubIndicators:
    def get_rvol(self, symbol, today_volume=None):
        return 2.0

    def get_atr(self, symbol):
        return 1000.0

    def get_rsi(self, symbol):
        return None


def _router(price: float = 72600.0) -> httpx.MockTransport:
    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(200, json={
                "rt_cd": "0", "output1": [],
                "output2": [{"tot_evlu_amt": str(int(_EQUITY)), "dnca_tot_amt": str(int(_EQUITY))}],
            })
        if "inquire-price" in path:
            return httpx.Response(200, json={"rt_cd": "0", "output": {
                "stck_prpr": str(int(price)), "wghn_avrg_stck_prc": str(int(price)),
                "stck_hgpr": str(int(price + 1000)), "stck_lwpr": str(int(price - 1000)),
                "acml_vol": "1000000", "vi_cls_code": "N", "ovtm_vi_cls_code": "N",
            }})
        if "inquire-asking-price" in path:
            return httpx.Response(200, json={"rt_cd": "0", "output1": {
                "bidp1": str(int(price - 50)), "askp1": str(int(price + 50))}})
        return httpx.Response(404, json={"rt_cd": "1"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _entry_eval_for(item: CandidateItem, tmp_path):
    http = httpx.Client(transport=_router())
    runtime = build_live_runtime(_settings(tmp_path), now_iso=_NOW_ISO, nonce="ab12", http=http)
    rt = build_order_runtime(runtime, indicators=_StubIndicators(), conviction_params=_C1B_GRADE_A)
    report = order_tick(
        runtime, rt, {}, candidates=[item], account_equity=_EQUITY, now=_FRI_MIDDAY
    )
    return report.entry_evals[_SYM]


def test_order_tick_entry_eval_identical_across_paths(tmp_path):
    item = _holding_candidate()
    old = _old_path_item(item)
    new = _new_path_item(item, tmp_path / "q")
    old_eval = _entry_eval_for(old, tmp_path / "old")
    new_eval = _entry_eval_for(new, tmp_path / "new")
    # 진입 평가 전체(활성/트리거/게이트/would_trigger/…)가 두 경로에서 동일.
    assert new_eval == old_eval
    # 실제로 진입 정밀검사를 구동했는지(사문 아님) — ORB 즉시 발화 후보라 would_trigger 여야 한다.
    assert new_eval.activated is True
    assert new_eval.would_trigger is True


# ── 3. F2 자격 정책 pin (scenario-less = 큐 미적재 = 진입 제외) ────────────────────
def _scenario_less_candidate(symbol: str = "005930") -> CandidateItem:
    """진입 좌표(scenario_*)·playbook 없는 후보 — 파일 경로엔 실렸으나 큐엔 미적재(honest-skip)."""
    return CandidateItem(
        symbol=symbol, rank=2, context_score=50.0, intraday_potential_score=40.0,
        swing_context_score=40.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def test_scenario_less_candidate_excluded_from_queue(tmp_path, caplog):
    holding = _holding_candidate("000660")
    scenario_less = _scenario_less_candidate("005930")
    with caplog.at_level("INFO"):
        recs = scenarios_from_candidates([holding, scenario_less])
    # 의도된 자격 정책: 시나리오-보유만 큐에 (scenario-less 는 진입 대상 제외).
    assert [r.symbol for r in recs] == ["000660"]
    # skip 관측 등재(S4 상시 요약): intake 요약이 구조화 로그로 스탬프된다.
    skip_recs = [r for r in caplog.records if r.msg == "scenario_intake_summary"]
    assert len(skip_recs) == 1
    assert skip_recs[0].skipped_total == 1
    assert skip_recs[0].converted == 1
    assert skip_recs[0].intake_rate == 0.5   # 2 후보 중 1 적재
    assert skip_recs[0].skipped_by_reason == {"no_primary_playbook": 1}

    # 큐 reload 는 홀딩 후보만 노출한다(파일 경로였다면 scenario-less 도 tick 에 흘렀을 것 — pin).
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    for rec in recs:
        store.enqueue(rec, now=_NOW)
    reloaded = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    assert [r.symbol for r in reloaded.active_records()] == ["000660"]


# ── 4. F1 (S4 Grok MAJOR-2): 리로더는 pre-position 만 재주입 (ENTERED 재발주 차단) ──
def test_reloader_excludes_in_position_records(tmp_path):
    """리로더의 기본 소스가 ``records_watching`` (WATCH/APPROACH/TRIGGERED — fired_legs 없음)여야,
    크래시 재로드 시 이미 진입한(ENTERED_*) 레코드가 새 진입 후보로 다시 흘러들지 않는다(double-fire)."""
    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path)
    store.enqueue(scenarios_from_candidates([_holding_candidate("000660")])[0], now=_NOW)
    # enqueue assigns the scenario_id (the pre-enqueue record has none).
    entered = store.enqueue(scenarios_from_candidates([_holding_candidate("005930")])[0], now=_NOW)
    # 005930 → TRIGGERED(권위 구동 mark_triggered) → leg1 fire → ENTERED_LEG1(in-position).
    # 000660 은 진입 대역 밖(mark_triggered 미호출 → WATCH 유지).
    store.mark_triggered(entered.scenario_id, at=_NOW.isoformat())
    _, newly = store.record_fire(entered.scenario_id, "leg1", now=_NOW)
    assert newly is True

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    reloader = ScenarioQueueReloader(settings)   # defaults to store.records_watching (F1)
    views = reloader.current()
    assert [v.symbol for v in views] == ["000660"]   # ENTERED_LEG1(005930) 미포함
    assert reloader.last_evicted() == 0


def test_reloader_uses_newest_candidate_view_once_per_symbol(tmp_path):
    def _with_evidence(scan: str, cutoff: str, entry: float) -> CandidateItem:
        evidence = CandidateEvidence(
            candidate_id=f"{scan}:{_SYM}", scan_run_id=scan, symbol=_SYM, market="KR",
            selection_rank=1, display_rank=1, origin="UNIVERSE_SCAN",
            pit_cutoff=cutoff, feature_revision="git:test",
            bar_revision=f"krx:{_SYM}:2026-05-29",
        )
        return replace(
            _holding_candidate(), candidate_evidence=evidence,
            scenario_entry=entry, expires_at=_EXPIRES,
        )

    old, fresh = scenarios_from_candidates([
        _with_evidence("scan-old", "2026-05-29T01:00:00+00:00", 72_000.0),
        _with_evidence("scan-new", "2026-05-29T02:00:00+00:00", 73_000.0),
    ])
    reloader = ScenarioQueueReloader(
        Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"),
        records_fn=lambda: [old, fresh],
    )

    views = reloader.current()

    assert len(views) == 1
    assert views[0].candidate_evidence.candidate_id == f"scan-new:{_SYM}"
    assert views[0].scenario_entry == 73_000.0


def test_reloader_surfaces_evicted_count(tmp_path):
    """F6-3: 전건 corrupt evict 가 '정상 0건'으로 위장하지 못하게 — 리로더가 evict 카운트를 노출."""
    import json

    path = tmp_path / "scenario_queue.json"
    store = ScenarioQueueStore(path)
    good = store.enqueue(scenarios_from_candidates([_holding_candidate("000660")])[0], now=_NOW)
    raw = json.loads(path.read_text(encoding="utf-8"))
    raw["records"].append({"symbol": "BAD", "playbook": "p"})   # missing entry1/stop → deser evict
    path.write_text(json.dumps(raw))

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    reloader = ScenarioQueueReloader(settings)
    views = reloader.current()
    assert [v.symbol for v in views] == ["000660"]
    assert reloader.last_evicted() == 1
    assert good.scenario_id


# ── S5-4: entry-ledger reloader gate (side-map · fire_entry · handoff · reconcile · advance) ──
def _ledger(tmp_path, *candidates):
    """Enqueue scenario-holding candidates and return (store, reloader, {symbol: record}) over the
    SAME queue file, with the reloader's side-map + cache built (current() called once)."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    # enqueue assigns scenario_id/lifecycle (the pre-enqueue record has none) — capture the RETURNED
    # records so the side-map lookups compare against the real assigned ids.
    enq = [store.enqueue(r, now=_NOW) for r in scenarios_from_candidates(list(candidates))]
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    reloader = ScenarioQueueReloader(settings)
    reloader.current()  # build side-map + candidate_view cache
    return store, reloader, {r.symbol: r for r in enq}


def test_side_map_maps_primary_playbook(tmp_path):
    _store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    pb = recs["000660"].playbook
    assert reloader.scenario_id_for("000660", pb) == recs["000660"].scenario_id
    assert reloader.scenario_id_for("000660", "OTHER_PB") is None   # secondary/unmapped playbook
    assert reloader.scenario_id_for("000660", None) is None          # no playbook
    assert reloader.scenario_id_for("999999", pb) is None            # symbol not queued


def test_side_map_indexes_both_playbook_and_strategy_id_axis(tmp_path):
    """⚠️ SH-8.19b 실경로: fire 라우팅이 두 축을 쓴다 — leg1=playbook · leg2=strategy_id.
    side_map 이 두 축 모두로 같은 scenario_id 를 해석해야 leg2 큐 방벽이 실효(안 그러면 no-op).
    safety 검수가 잡은 결함: leg2 만 strategy_id 를 넘기는데 side_map 이 playbook 키뿐이라 항상 miss."""
    from stockbot.strategies.strategy_spec import resolve_strategy
    _store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    pb = recs["000660"].playbook
    sid = recs["000660"].scenario_id
    spec = resolve_strategy(pb)
    assert spec is not None and spec.strategy_id != pb        # 두 축이 서로 다른 문자열(전제)
    assert reloader.scenario_id_for("000660", pb) == sid       # leg1 축(playbook)
    assert reloader.scenario_id_for("000660", spec.strategy_id) == sid  # leg2 축(strategy_id) — 이제 HIT


def test_fire_entry_leg2_hits_queue_idempotency_via_strategy_id(tmp_path):
    """⚠️ SH-8.19b 실경로 E2E(검수 지적 테스트공백): leg1 발화로 SUBMITTED_LEG1 이 된 뒤,
    leg2 를 **strategy_id 축**으로 fire_entry 하면 큐 record_fire idempotency 를 실제로 탄다.

    · 첫 leg2 fire → True(newly·SUBMITTED_LEG2 커밋) · 둘째 → False(멱등 재발주 차단·fail-CLOSED).
    · fire_entry 가 leg2 에서 mark_triggered 를 **스킵**해야 함(SUBMITTED_LEG1→TRIGGERED 불법전이
      방지 — 안 그러면 정상 leg2 전량 차단). 이 테스트가 그 leg2-aware 경로를 실제로 구동한다."""
    from stockbot.scenario.scenario_queue import LEG1, LEG2, ScenarioState
    from stockbot.strategies.strategy_spec import resolve_strategy
    store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    rec = recs["000660"]
    strat = resolve_strategy(rec.playbook).strategy_id

    # leg1 발화 경로로 SUBMITTED_LEG1 만든다(playbook 축).
    assert reloader.fire_entry("000660", rec.playbook, LEG1, now=_NOW) is True
    reloader.current()  # side_map 재빌드(이제 SUBMITTED_LEG1 = records_fireable 포함·양축 인덱싱)
    assert store.active_records()[0].state is ScenarioState.SUBMITTED_LEG1

    # leg2 를 strategy_id 축으로 발화 — 실제 order_loop leg2 게이트가 넘기는 축.
    assert reloader.fire_entry("000660", strat, LEG2, now=_NOW) is True   # 최초 fire → 발주 진행
    assert store.active_records()[0].state is ScenarioState.SUBMITTED_LEG2
    # 재시도 = 멱등 차단(fail-CLOSED) — 마커 유실돼도 큐가 이중매수 봉쇄.
    reloader.current()
    assert reloader.fire_entry("000660", strat, LEG2, now=_NOW) is False


def test_fire_entry_unmapped_returns_true(tmp_path):
    _store, reloader, _recs = _ledger(tmp_path, _holding_candidate("000660"))
    # unmapped (symbol not queued) → True: 큐 무관 후보는 기존 거동(발주 진행)·큐 무접촉.
    assert reloader.fire_entry("111111", "ANY_PB", "leg1", now=_NOW) is True


def test_fire_entry_first_fire_commits_entered_before_return(tmp_path):
    _store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    assert reloader.fire_entry("000660", recs["000660"].playbook, "leg1", now=_NOW) is True
    # fire-after-save: ENTERED_LEG1 committed to disk BEFORE the caller's order (fresh store sees it).
    reloaded = ScenarioQueueStore(tmp_path / "scenario_queue.json").records_pending_reconcile()
    assert [r.symbol for r in reloaded] == ["000660"]
    assert reloaded[0].fired_legs == ("leg1",)


def test_fire_entry_exact_cohort_gate_blocks_before_fire_marker(tmp_path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    rec = store.enqueue(
        scenarios_from_candidates([_holding_candidate("000660")])[0], now=_NOW,
    )
    seen = []
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")
    reloader = ScenarioQueueReloader(
        settings, cohort_gate=lambda sid, revision, match_set, now: (
            seen.append((sid, revision, match_set, now)) or False
        ),
    )
    reloader.current()

    assert reloader.fire_entry("000660", rec.playbook, "leg1", now=_NOW) is False
    assert seen[0][:3] == (rec.scenario_id, rec.scenario_revision, rec.match_set_id)
    assert store.active_records()[0].fired_legs == ()


def test_fire_entry_refire_blocked_fail_closed(tmp_path):
    _store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    pb = recs["000660"].playbook
    assert reloader.fire_entry("000660", pb, "leg1", now=_NOW) is True
    # 2nd fire via the (stale) side-map: the record is now ENTERED_LEG1, so mark_triggered is an
    # illegal transition → fail-closed False (no double-fire — re-fire block).
    assert reloader.fire_entry("000660", pb, "leg1", now=_NOW) is False


def test_advance_expires_stale_record_via_reloader(tmp_path):
    store, reloader, _recs = _ledger(tmp_path, _holding_candidate("000660"))
    # STR-16: TTL 축이 달력시간 → **거래일**. _NOW = 2026-05-29(금)이고 SWING TTL = 5 거래일이므로
    # 만료 시각은 2026-06-08T04:00Z(휴장일 포함 5 거래일 뒤 같은 시각) — +48h(일요일)는 만료 전이다.
    reloader.advance(lambda _s: None, now=_NOW + timedelta(hours=48))
    assert [r.symbol for r in store.records_watching()] == ["000660"]   # 주말 = 미만료
    reloader.advance(lambda _s: None, now=_NOW + timedelta(days=12))    # past 5 trading-day TTL
    assert store.records_watching() == []                              # EXPIRED evicted


def test_handoff_managed_evicts_entered(tmp_path):
    store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    pb = recs["000660"].playbook
    reloader.fire_entry("000660", pb, "leg1", now=_NOW)                # → ENTERED_LEG1
    # STR-16: handoff_managed 는 전이(ScenarioTransition)를 돌려준다 — 진입 거래일을 포지션으로
    # 나르는 축이라 bool 로는 그 값을 실을 수 없다. 없으면 None(no-op).
    tr = reloader.handoff_managed("000660", pb, now=_NOW)              # → MANAGED evict
    assert tr is not None and tr.entry_trading_date is not None
    assert store.records_pending_reconcile() == []
    assert reloader.handoff_managed("000660", pb, now=_NOW) is None    # already gone (no-op)


def test_reconcile_pending_handoff_matches_and_voids_orphan(tmp_path):
    store, reloader, recs = _ledger(
        tmp_path, _holding_candidate("000660"), _holding_candidate("005930"),
    )
    reloader.fire_entry("000660", recs["000660"].playbook, "leg1", now=_NOW)
    reloader.fire_entry("005930", recs["005930"].playbook, "leg1", now=_NOW)
    alerts: list[str] = []
    # only 000660 has a real position → handoff; 005930 fired-but-no-position → alert + void ABORTED.
    handed, orphaned = reloader.reconcile_pending({"000660"}, now=_NOW, alert=alerts.append)
    assert (handed, orphaned) == (1, 1)
    assert len(alerts) == 1 and "005930" in alerts[0]
    # handed-off (000660) evicted; orphan (005930) voided (no permanent ENTERED residue).
    assert store.records_pending_reconcile() == []


def test_reconcile_pending_keeps_submitted_order_until_fill_is_confirmed(tmp_path):
    store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    reloader.fire_entry("000660", recs["000660"].playbook, "leg1", now=_NOW)

    handed, orphaned = reloader.reconcile_pending(
        set(), submitted_symbols={"000660"}, now=_NOW
    )

    assert (handed, orphaned) == (0, 0)
    assert {rec.symbol for rec in store.records_pending_reconcile()} == {"000660"}


def test_void_orphan_entry_aborts_entered_without_position(tmp_path):
    store, reloader, recs = _ledger(tmp_path, _holding_candidate("000660"))
    pb = recs["000660"].playbook
    reloader.fire_entry("000660", pb, "leg1", now=_NOW)
    assert len(store.records_pending_reconcile()) == 1
    assert reloader.void_orphan_entry("000660", pb, now=_NOW, reason="orphan_no_position") is True
    assert store.records_pending_reconcile() == []
    # void sets cooldown -> same symbol x playbook re-enqueue blocked
    fresh = scenarios_from_candidates([_holding_candidate("000660")])[0]
    assert store.enqueue(fresh, now=_NOW) is None
