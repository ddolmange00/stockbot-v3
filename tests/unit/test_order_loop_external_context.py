"""DK-8 외부 컨텍스트 counterfactual 스탬프 — order 진입 결정 저널 배선(관측 전용).

검증 계약 4종:
  ⓐ 스탬프 실림 — durable 번들이 있으면 진입 결정이 ``entry_meta["external_context"]`` 를 달고
    ENTRY_SNAPSHOT ``feature_snapshot`` 까지 영속된다(진입 단위 counterfactual 근거).
  ⓑ **행동 불변(절대 계약)** — 번들 유무·counterfactual True/False 전 조합에서 EntryDecision 의
    action·qty·entry/limit/stop 가격과 실제 제출 주문이 **동일**하다(뮤테이션 대조).
  ⓒ fail-soft — 파손 문서면 진입은 그대로 진행되고 스탬프만 없다(위장·빈 dict 날조 금지).
  ⓓ 거절 결정(REJECT/BLOCK)도 deny 원장 features 로 같은 스탬프를 받는다.

픽스처 관례는 tests/unit/test_order_loop_entry.py 를 따른다(prod-armed MockTransport · stub
indicators). 번들 문서 봉투는 실제 생산자 :func:`build_external_context_bundles` 로 만들어
(스키마 드리프트 방지) 심볼 번들만 증거 있는 것으로 교체한다.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from types import SimpleNamespace

import httpx

from stockbot.analysis.decision_feature_bundle import build_decision_feature_bundle
from stockbot.analysis.external_context_features import (
    build_external_context_bundles,
    load_external_context_bundles,
)
from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    _EXTERNAL_CONTEXT_CACHE,
    build_order_runtime,
    order_tick,
)
from stockbot.entry.conviction import ConvictionParams
from stockbot.learning.trade_journal_sink import TradeJournalSink
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.trade_journal import TradeEventType
from stockbot.shared.paths import external_context_bundles_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings

PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"
TARGET = "000660"
_EQUITY = 10_000_000.0
_FRI_MIDDAY = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)
_CUTOFF = "2026-05-29T00:00:00+00:00"

_POLICY = {
    "schema": "external_context_policy.v1",
    "version": "test.v1",
    "authority": "SHADOW_DECISION",
    "groups": {"flow": {"weight": 1.0, "mandatory_for_entry": True}},
    "min_entry_coverage": 1.0,
    "llm_max_abs_delta": 10.0,
}


class _StubIndicators:
    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        return 2.0

    def get_atr(self, symbol: str) -> float | None:
        return 1000.0

    def get_rsi(self, symbol: str) -> float | None:
        return None


def _price_body(price: float) -> dict:
    return {
        "rt_cd": "0",
        "output": {
            "stck_prpr": str(int(price)),
            "wghn_avrg_stck_prc": str(int(price)),
            "stck_hgpr": str(int(price + 1000)),
            "stck_lwpr": str(int(price - 1000)),
            "acml_vol": "1000000",
            "vi_cls_code": "N",
            "ovtm_vi_cls_code": "N",
        },
    }


def _balance_row(symbol: str, qty: int, avg: float = 72600.0) -> dict[str, str]:
    return {
        "pdno": symbol, "hldg_qty": str(qty), "pchs_avg_pric": str(int(avg)),
        "prpr": str(int(avg)), "ord_psbl_qty": str(qty),
    }


def _router(*, holdings_box, price: float = 72600.0) -> httpx.MockTransport:
    order_seq = {"n": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(200, json={
                "rt_cd": "0", "output1": list(holdings_box["rows"]),
                "output2": [{"tot_evlu_amt": str(int(_EQUITY)), "dnca_tot_amt": str(int(_EQUITY))}],
            })
        if "inquire-price" in path:
            return httpx.Response(200, json=_price_body(price))
        if "inquire-asking-price" in path:
            return httpx.Response(200, json={
                "rt_cd": "0",
                "output1": {"bidp1": str(int(price - 50)), "askp1": str(int(price + 50))},
            })
        if "order-cash" in path:
            n = order_seq["n"]
            order_seq["n"] += 1
            return httpx.Response(200, json={
                "rt_cd": "0", "msg_cd": "APBK0013",
                "output": {"ODNO": f"{117057 + n:010d}", "KRX_FWDG_ORD_ORGNO": "91252",
                           "ORD_TMD": "121052"},
            })
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _settings(root) -> Settings:
    return Settings(
        {
            "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL,
            "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
            "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
            "ENABLE_TRADING": "true", "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
            "DATA_STATE_DIR": str(root / "state"),
            "DATA_LEDGER_DIR": str(root / "logs"),
        },
        "test",
    )


def _candidate(*, risk_flags: tuple[str, ...] = ()) -> CandidateItem:
    return CandidateItem(
        symbol=TARGET, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        # STR-3: 돌파 트리거는 S04 trigger_chain 2순위(prior_high). ``resistance`` 는 그 셋업의
        # stop_source 라 값이 있으면 사이저가 구조 스톱으로 전환돼 스톱 기하가 갈린다.
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=risk_flags, engine_votes=(),
    )


def _bundle(*, usable: bool):
    """usable=True → 증거 있는 USABLE 번들(counterfactual 적격). False → 증거 0(INSUFFICIENT)."""
    sources = {
        "flow": [{
            "evidence_id": "flow-1",
            "received_at_utc": "2026-05-28T06:30:00+00:00",
            "score": 0.4,
            "confidence": 1.0,
        }]
    } if usable else {"flow": []}
    return build_decision_feature_bundle(
        symbol=TARGET, market="KR", pit_cutoff=_CUTOFF, sources=sources, policy=_POLICY,
    )


def _write_bundles(root, *, usable: bool):
    """실제 생산자로 문서 봉투를 만들고 심볼 번들만 교체(봉투 스키마 드리프트 방지)."""
    doc = build_external_context_bundles(
        {}, [TARGET], now=datetime.fromisoformat(_CUTOFF), policy=_POLICY,
    )
    bundle = _bundle(usable=usable)
    doc["symbols"][TARGET]["bundle"] = bundle.to_dict()
    path = external_context_bundles_path(root / "state")
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)
    # 판독 계약 자기점검: 생산자 문서가 공개 판독기를 통과해야 스탬프가 성립한다.
    assert load_external_context_bundles(root / "state") is not None
    return bundle


def _rt(root, *, holdings_box=None):
    _EXTERNAL_CONTEXT_CACHE.clear()  # 케이스마다 파일이 다르다(모듈 캐시 격리)
    box = holdings_box if holdings_box is not None else {"rows": []}
    http = httpx.Client(transport=_router(holdings_box=box))
    runtime = build_live_runtime(_settings(root), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(
        runtime, indicators=_StubIndicators(),
        conviction_params=ConvictionParams(grade_a_min=-1, grade_b_min=-2),
    )
    return runtime, rt, box


def _entry_decision(rt, sub):
    """제출된 주문의 sidecar 에 실린 EntryDecision(진입 결정 원본)."""
    return rt.sidecar.get(sub.osm_order_id).decision


def _submit_once(tmp_path, case: str, *, bundles: str | None):
    """한 케이스의 진입 1회 실행 → (submission row, decision, order record).

    ``bundles`` = None(문서 없음) | "usable" | "unusable" | "corrupt".
    """
    root = tmp_path / case
    root.mkdir(parents=True, exist_ok=True)
    if bundles in ("usable", "unusable"):
        _write_bundles(root, usable=(bundles == "usable"))
    elif bundles == "corrupt":
        path = external_context_bundles_path(root / "state")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("{not json at all", encoding="utf-8")
    runtime, rt, _box = _rt(root)
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate()], account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    sub = report.submissions[TARGET]
    assert sub.submitted is True
    return sub, _entry_decision(rt, sub), rt.observe.osm.get(sub.osm_order_id)


# --------------------------- ⓐ 스탬프 영속 ---------------------------


def test_entry_journal_carries_external_context_counterfactual(tmp_path):
    """durable 번들 → 진입 결정 → ENTRY_SNAPSHOT.feature_snapshot 까지 counterfactual 스탬프 관통."""
    root = tmp_path / "stamp"
    root.mkdir()
    bundle = _write_bundles(root, usable=True)
    runtime, rt, box = _rt(root)
    journal = TradeJournalSink(runtime.partition.log_dir)
    managed: dict = {}

    r1 = order_tick(runtime, rt, managed, candidates=[_candidate()], account_equity=_EQUITY,
                    now=_FRI_MIDDAY, journal=journal)
    sub = r1.submissions[TARGET]
    stamp = _entry_decision(rt, sub).entry_meta["external_context"]
    assert stamp["bundle_id"] == bundle.bundle_id
    assert stamp["policy_version"] == "test.v1"
    assert stamp["authority"] == "SHADOW_DECISION"
    assert stamp["mode"] == runtime.mode.value
    assert stamp["counterfactual_allowed"] is True   # SHADOW 권한 = 반사실 적격
    assert stamp["applied_to_entry"] is False        # 진입에는 적용되지 않는다(현행 권한)
    assert stamp["allowed"] is True
    assert stamp["size_multiplier"] == 1.0
    assert "EXTERNAL_CONTEXT_NOT_APPLIED" in stamp["reason_codes"]
    assert stamp["aggregate_score"] == bundle.aggregate_score

    # 체결이 다음 틱 잔고에 나타나면 ENTRY_SNAPSHOT 이 영속된다.
    box["rows"] = [_balance_row(TARGET, sub.qty)]
    order_tick(runtime, rt, managed, candidates=[_candidate()], account_equity=_EQUITY,
               now=_FRI_MIDDAY, journal=journal)

    # 저널은 세션 날짜 파티션(order_tick 이 trading_date 로 bind)이라 파일명을 고정하지 않는다.
    events = [
        json.loads(line)
        for path in sorted(runtime.partition.log_dir.glob("trade_events*.jsonl"))
        for line in path.read_text(encoding="utf-8").splitlines()
        if line
    ]
    snaps = [e for e in events if e["event_type"] == TradeEventType.ENTRY_SNAPSHOT.value]
    assert len(snaps) == 1
    persisted = snaps[0]["payload"]["feature_snapshot"]["entry_meta"]["external_context"]
    assert persisted == stamp


def test_no_bundle_leaves_no_stamp_instead_of_faking_one(tmp_path):
    """번들 문서 부재 = honest 결측 — 빈 dict·중립값을 만들어 채우지 않는다."""
    _sub, decision, _order = _submit_once(tmp_path, "absent", bundles=None)
    assert (decision.entry_meta or {}).get("external_context") is None


def test_unusable_bundle_records_counterfactual_false(tmp_path):
    """증거 0(INSUFFICIENT_COVERAGE) 번들도 스탬프는 남고 counterfactual 은 False 로 정직하게 기록."""
    _sub, decision, _order = _submit_once(tmp_path, "unusable", bundles="unusable")
    stamp = decision.entry_meta["external_context"]
    assert stamp["counterfactual_allowed"] is False
    assert stamp["quality_status"] == "INSUFFICIENT_COVERAGE"
    assert stamp["aggregate_score"] is None
    assert "INSUFFICIENT_COVERAGE" in stamp["reason_codes"]


# --------------------------- ⓑ 행동 불변(뮤테이션) ---------------------------


def _behaviour(case: tuple) -> tuple:
    sub, decision, order = case
    return (
        sub.submitted, sub.action, sub.qty, sub.reason,
        decision.action.value, decision.qty, decision.entry_price, decision.stop_loss,
        decision.limit_price, decision.per_share_risk, decision.risk_amount_krw,
        decision.hard_block, decision.reason, decision.conviction_grade, decision.strategy_id,
        order.order_type.value, order.order_qty, order.limit_price,
    )


def test_entry_behaviour_is_identical_across_all_bundle_states(tmp_path):
    """절대 계약: 번들 유무·counterfactual True/False 어느 조합에서도 진입 액션·수량·가격이 같다.

    스탬프는 관측 sink 로만 흐르므로 이 등식이 깨지면 = 외부 컨텍스트가 주문 경계를 넘은 것이다.
    """
    absent = _submit_once(tmp_path, "b_absent", bundles=None)
    usable = _submit_once(tmp_path, "b_usable", bundles="usable")
    unusable = _submit_once(tmp_path, "b_unusable", bundles="unusable")
    corrupt = _submit_once(tmp_path, "b_corrupt", bundles="corrupt")

    baseline = _behaviour(absent)
    assert _behaviour(usable) == baseline
    assert _behaviour(unusable) == baseline
    assert _behaviour(corrupt) == baseline
    # 그리고 실제로 서로 다른 counterfactual 판정이 실렸는지(뮤테이션이 유효했는지) 확인.
    assert usable[1].entry_meta["external_context"]["counterfactual_allowed"] is True
    assert unusable[1].entry_meta["external_context"]["counterfactual_allowed"] is False


# --------------------------- ⓒ fail-soft ---------------------------


def test_corrupt_bundle_file_never_blocks_the_entry(tmp_path):
    """파손 문서: 진입은 정상 제출되고 스탬프만 없다(예외가 주문 경로로 새지 않는다)."""
    _sub, decision, _order = _submit_once(tmp_path, "corrupt", bundles="corrupt")
    assert (decision.entry_meta or {}).get("external_context") is None


def test_stamp_failure_is_swallowed(tmp_path, monkeypatch):
    """스탬프 산출이 예외를 던져도 진입 흐름은 무영향(fail-soft 경로 직접 가격)."""
    from stockbot.app.runtime import order_loop as ol

    def _boom(_state_root):
        raise RuntimeError("bundle read exploded")

    monkeypatch.setattr(ol, "_external_context_bundles", _boom)
    sub, decision, _order = _submit_once(tmp_path, "boom", bundles="usable")
    assert sub.submitted is True
    assert (decision.entry_meta or {}).get("external_context") is None


# --------------------------- ⓓ 거절 결정 원장 ---------------------------


def test_denied_entry_records_the_same_stamp_in_the_deny_ledger(tmp_path):
    """BLOCK(low_liquidity hard block)도 deny 원장 features 에 같은 counterfactual 스탬프를 싣는다."""
    root = tmp_path / "deny"
    root.mkdir()
    bundle = _write_bundles(root, usable=True)
    runtime, rt, _box = _rt(root)
    # low_liquidity = RiskEngine hard block(LIQUIDITY_TOO_LOW) → EntryAction.BLOCK = deny 원장 대상.
    report = order_tick(
        runtime, rt, {}, candidates=[_candidate(risk_flags=("low_liquidity",))],
        account_equity=_EQUITY, now=_FRI_MIDDAY,
    )
    assert report.orders_submitted == 0

    rows = [
        json.loads(line)
        for path in sorted(runtime.partition.log_dir.glob("entry_deny*.jsonl"))
        for line in path.read_text(encoding="utf-8").splitlines()
        if line
    ]
    denied = [row for row in rows if row["symbol"] == TARGET]
    assert denied, f"deny 원장 비어있음: {rows}"
    stamp = denied[-1]["features"]["external_context"]
    assert stamp["bundle_id"] == bundle.bundle_id
    assert stamp["counterfactual_allowed"] is True
    assert stamp["applied_to_entry"] is False


# --------------------------- 판독 캐시 ---------------------------


def test_bundle_document_is_read_once_per_file_version(tmp_path):
    """진입 평가마다 디스크를 다시 읽지 않는다(mtime 캐시) — 파일이 바뀌면 다음 호출에서 갱신."""
    from stockbot.app.runtime import order_loop as ol

    root = tmp_path / "cache"
    root.mkdir()
    _EXTERNAL_CONTEXT_CACHE.clear()
    _write_bundles(root, usable=True)
    calls = {"n": 0}
    real = ol.load_external_context_bundles

    def _counted(state_dir):
        calls["n"] += 1
        return real(state_dir)

    ol.load_external_context_bundles = _counted
    try:
        state_root = root / "state"
        first = ol._external_context_bundles(state_root)
        second = ol._external_context_bundles(state_root)
        assert calls["n"] == 1
        assert second is first
        assert set(first) == {TARGET}
    finally:
        ol.load_external_context_bundles = real
        _EXTERNAL_CONTEXT_CACHE.clear()


def test_wrong_schema_bundle_is_skipped(tmp_path):
    """번들 payload 스키마가 다르면 스탬프를 만들지 않는다(추정 금지)."""
    from stockbot.app.runtime import order_loop as ol

    assert ol._decision_bundle_or_none({"schema": "something.else"}) is None
    assert ol._decision_bundle_or_none(None) is None
    good = _bundle(usable=True).to_dict()
    restored = ol._decision_bundle_or_none(good)
    assert restored is not None
    assert restored.bundle_id == good["bundle_id"]
    assert restored.authority.value == good["authority"]
    assert restored.aggregate_score == good["aggregate_score"]
    broken = dict(good)
    broken.pop("bundle_id")
    assert ol._decision_bundle_or_none(broken) is None


def test_stamp_helper_is_pure_observation(tmp_path):
    """스탬프 헬퍼는 런타임의 어떤 주문 표면도 만지지 않는다(입력 = partition/mode 뿐)."""
    from stockbot.app.runtime import order_loop as ol

    root = tmp_path / "pure"
    root.mkdir()
    bundle = _write_bundles(root, usable=True)
    _EXTERNAL_CONTEXT_CACHE.clear()
    fake_runtime = SimpleNamespace(
        partition=SimpleNamespace(state_dir=root / "state" / "live"),
        mode=SimpleNamespace(value="live"),
    )
    stamp = ol._external_context_entry_stamp(fake_runtime, symbol=TARGET)
    assert stamp is not None
    assert stamp["bundle_id"] == bundle.bundle_id
    assert stamp["market"] == "KR"      # 이 루프의 시장 축이 각인된다(S3-3)
    assert "BUNDLE_IDENTITY_MISMATCH" not in stamp["reason_codes"]
    assert ol._external_context_entry_stamp(fake_runtime, symbol="999999") is None
    _EXTERNAL_CONTEXT_CACHE.clear()


def test_us_market_bundle_under_a_kr_symbol_is_flagged_not_adopted(tmp_path):
    """S3-3(safety-auditor 2026-08-23): 번들 문서는 심볼→번들 **평면 dict** 라 KR·US 가 한 파일에
    섞인다(실측 2026-08-23 = KR 177 · US 1). 시장 축을 안 넘기면 티커가 겹치는 순간 다른 시장
    번들이 KR 진입의 근거로 조용히 각인된다 — expected_market 대조가 그 경로를 닫는다."""
    from stockbot.app.runtime import order_loop as ol

    root = tmp_path / "market_axis"
    root.mkdir()
    doc = build_external_context_bundles(
        {}, [TARGET], now=datetime.fromisoformat(_CUTOFF), policy=_POLICY,
    )
    foreign = build_decision_feature_bundle(
        symbol=TARGET, market="US", pit_cutoff=_CUTOFF,
        sources={"flow": [{
            "evidence_id": "flow-1", "received_at_utc": "2026-05-28T06:30:00+00:00",
            "score": 0.4, "confidence": 1.0,
        }]},
        policy=_POLICY,
    )
    doc["symbols"][TARGET]["bundle"] = foreign.to_dict()
    path = external_context_bundles_path(root / "state")
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)
    _EXTERNAL_CONTEXT_CACHE.clear()
    fake_runtime = SimpleNamespace(
        partition=SimpleNamespace(state_dir=root / "state" / "live"),
        mode=SimpleNamespace(value="live"),
    )
    try:
        stamp = ol._external_context_entry_stamp(fake_runtime, symbol=TARGET)
        assert stamp is not None                       # 결측이 아니라 **불일치 각인**이다
        assert stamp["market"] == "KR"
        assert "BUNDLE_IDENTITY_MISMATCH" in stamp["reason_codes"]
        assert stamp["counterfactual_allowed"] is False
    finally:
        _EXTERNAL_CONTEXT_CACHE.clear()


def test_document_authority_above_policy_ceiling_is_clamped_before_the_verdict(tmp_path):
    """S2-2(safety-auditor 2026-08-23): 런타임 권위의 SSOT 는 커밋된 config 다.

    data 문서의 bundle.authority 를 LIVE_DECISION 으로 조작해도 스탬프는 config 상한
    (배포 정책 = SHADOW_DECISION)으로 강등해 판정한다 — mode=live 에서도 applied=False.
    이 케이스가 없으면 "config 락 테스트"는 문서 편집 경로를 못 지킨다.
    """
    from stockbot.app.runtime import external_context_stamp as ecs

    root = tmp_path / "clamp"
    root.mkdir()
    live_policy = {**_POLICY, "authority": "LIVE_DECISION"}
    doc = build_external_context_bundles(
        {}, [TARGET], now=datetime.fromisoformat(_CUTOFF), policy=_POLICY,
    )
    elevated = build_decision_feature_bundle(
        symbol=TARGET, market="KR", pit_cutoff=_CUTOFF,
        sources={"flow": [{
            "evidence_id": "flow-1", "received_at_utc": "2026-05-28T06:30:00+00:00",
            "score": 0.4, "confidence": 1.0,
        }]},
        policy=live_policy,
    )
    assert elevated.authority.value == "LIVE_DECISION"
    doc["symbols"][TARGET]["bundle"] = elevated.to_dict()
    path = external_context_bundles_path(root / "state")
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)

    ecs.EXTERNAL_CONTEXT_CACHE.clear()
    ecs._POLICY_CEILING_CACHE.clear()  # 실 config(배포 파일)에서 상한을 다시 읽게 한다
    try:
        stamp = ecs.external_context_entry_stamp(
            root / "state", mode="live", symbol=TARGET, market=ecs.MARKET_KR,
        )
        assert stamp is not None
        # 배포 config 의 상한이 곧 강등 결과다 — 상한 자체가 SHADOW 임은 정책 락 테스트가 지킨다.
        assert stamp["authority"] == "SHADOW_DECISION"
        assert stamp["authority_clamped"] is True
        assert stamp["applied_to_entry"] is False
        assert stamp["size_multiplier"] == 1.0
        assert "AUTHORITY_EXCEEDS_POLICY_CLAMPED" in stamp["reason_codes"]
    finally:
        ecs.EXTERNAL_CONTEXT_CACHE.clear()
        ecs._POLICY_CEILING_CACHE.clear()


def test_runtime_policy_ceiling_reads_the_deployed_config(tmp_path):
    """상한 로더가 배포 config 실파일을 직독하고, 정상 문서(상한 이하)는 강등 없이 통과한다."""
    from stockbot.app.runtime import external_context_stamp as ecs

    ecs._POLICY_CEILING_CACHE.clear()
    try:
        assert ecs.policy_authority_ceiling().value == "SHADOW_DECISION"
        root = tmp_path / "noclamp"
        root.mkdir()
        _write_bundles(root, usable=True)
        ecs.EXTERNAL_CONTEXT_CACHE.clear()
        stamp = ecs.external_context_entry_stamp(
            root / "state", mode="counterfactual", symbol=TARGET, market=ecs.MARKET_KR,
        )
        assert stamp is not None
        assert stamp["authority_clamped"] is False
        assert "AUTHORITY_EXCEEDS_POLICY_CLAMPED" not in stamp["reason_codes"]
    finally:
        ecs.EXTERNAL_CONTEXT_CACHE.clear()
        ecs._POLICY_CEILING_CACHE.clear()
