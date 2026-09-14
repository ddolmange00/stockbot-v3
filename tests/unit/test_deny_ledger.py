"""W5-L2 entry-deny 원장 — 스키마 round-trip·fail-soft·shadow 루프 배선(armed-but-denied 영속).

order 루프 동형 배선(_evaluate_and_submit_entry 의 BLOCK/REJECT 기록)은 test_order_loop_entry.py 가
그 하네스(order_tick)에서 검증한다(양 루프 동형)."""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from threading import Event, Thread

import stockbot.learning.deny_ledger as deny_ledger_module
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.deny_ledger import (
    DENY_ACTIONS,
    DENY_STAGE_ENTRY_GATE,
    DENY_STAGE_RESCUE_STOP,
    DENY_STAGE_RETEST_CONFIRM,
    DenyLedger,
    EntryDenyRecord,
    build_deny_record,
    deny_stage,
    filter_deny_stage,
    parse_deny_record,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.atomic_json import read_jsonl
from stockbot.shared.utils.time_utils import market_trading_date

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-deny"
_EQUITY = 20_000_000.0


def _read_deny(log_dir: Path) -> list[dict]:
    """log_dir 아래 일자 파티션 entry_deny-*.jsonl 을 모두 읽어 합친다(테스트 판독)."""
    out: list[dict] = []
    for p in sorted(Path(log_dir).glob("entry_deny-*.jsonl")):
        out.extend(read_jsonl(p))
    return out


# ═══════════════════════════════════════════ (A) 모듈: 스키마 round-trip + fail-soft
def test_record_roundtrip() -> None:
    rec = EntryDenyRecord(
        at_utc="2026-06-26T01:00:00+00:00", trading_date="2026-06-26", symbol="005930",
        source="order", action="BLOCK", reason="daily_loss_limit", hard_block="daily_loss_limit",
        playbook="INTRADAY_ORB", situation="breakout_retest", would_trigger=True,
        features={"risk_score": 0.4, "regime_state": "bull"},
    )
    assert parse_deny_record(rec.to_dict()) == rec


def test_build_deny_record_strips_none_features() -> None:
    rec = build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="order", action="REJECT",
        reason="not_sizable",
        features={"risk_score": 0.5, "activation_state": None, "regime_state": None},
    )
    assert rec.features == {"risk_score": 0.5}  # None 값 제거(honest blank)
    assert rec.would_trigger is True  # 기본 = armed-but-denied
    assert rec.hard_block is None


def test_deny_ledger_writes_dated_jsonl(tmp_path) -> None:
    ledger = DenyLedger(tmp_path)
    ledger.record(build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="shadow", action="REJECT",
        reason="rr_too_low", at_utc="2026-06-26T01:00:00+00:00",
    ))
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    assert rows[0]["symbol"] == "005930" and rows[0]["action"] == "REJECT"
    assert rows[0]["schema_version"] == "entry_deny.v1"


def test_deny_ledger_failsoft_on_unwritable_base(tmp_path) -> None:
    """base_dir 가 파일(디렉토리 생성 불가)이면 record 는 예외를 삼키고 진입 평가를 막지 않는다."""
    bad = tmp_path / "not_a_dir"
    bad.write_text("x")  # 파일 → 하위 파티션 생성 실패
    ledger = DenyLedger(bad / "sub")
    assert ledger.health().tracking_status == "UNKNOWN"
    # 예외가 새어나오지 않아야 함(fail-soft) — 호출 성공 = 통과.
    ledger.record(build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="order", action="BLOCK",
        reason="x", hard_block="x",
    ))


def test_deny_ledger_write_failure_is_durably_counted_and_restored(tmp_path, monkeypatch) -> None:
    """deny append 실패는 진입을 막지 않되 별도 health 파일에 단조 총계·최근 표본을 남긴다."""
    import stockbot.learning.deny_ledger as module

    ledger = DenyLedger(tmp_path)
    rec = build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="order", action="BLOCK",
        reason="daily_loss_limit", hard_block="daily_loss_limit",
        at_utc="2026-06-26T01:00:00+00:00",
    )

    def fail_append(*_args, **_kwargs):
        raise OSError("disk-full")

    monkeypatch.setattr(module, "append_dated_jsonl", fail_append)
    ledger.record(rec)  # fail-soft public contract: must not raise

    health = deny_ledger_module.read_deny_ledger_health(tmp_path)
    assert health.tracking_status == "BROKEN"
    assert health.write_failure_total == 1
    assert len(health.recent_failures) == 1
    assert health.recent_failures[0]["symbol"] == "005930"
    assert health.recent_failures[0]["action"] == "BLOCK"
    assert health.recent_failures[0]["error_type"] == "OSError"
    assert health.integrity_counts() == {"deny_write_failure_total": 1}

    restored = DenyLedger(tmp_path)
    assert restored.health().write_failure_total == 1

    external = restored.health()
    external.recent_failures[0]["symbol"] = "MUTATED"
    assert restored.health().recent_failures[0]["symbol"] == "005930"


def test_deny_ledger_health_exists_before_first_record(tmp_path) -> None:
    """sidecar 부재를 실패 0으로 날조하지 않게 생성 시 TRACKED/0 기준선을 물리적으로 만든다."""
    DenyLedger(tmp_path)
    health = deny_ledger_module.read_deny_ledger_health(tmp_path)
    assert health.tracking_status == "TRACKED"
    assert health.write_failure_total == 0
    assert health.recent_failures == ()


def test_corrupt_deny_health_is_unknown_and_never_reset_to_tracked(tmp_path) -> None:
    """손상 health를 TRACKED/0으로 덮으면 과거 실패를 세탁하므로 UNKNOWN을 보존한다."""
    path = tmp_path / "entry_deny_health.json"
    path.write_text("{broken", encoding="utf-8")

    ledger = DenyLedger(tmp_path)

    assert ledger.health().tracking_status == "UNKNOWN"
    assert path.read_text(encoding="utf-8") == "{broken"


def test_two_ledger_instances_do_not_lose_failure_in_read_modify_write(tmp_path, monkeypatch) -> None:
    import stockbot.learning.deny_ledger as module

    first = DenyLedger(tmp_path)
    second = DenyLedger(tmp_path)  # 동일 health=0을 본 stale 인스턴스

    def fail_append(*_args, **_kwargs):
        raise OSError("disk-full")

    monkeypatch.setattr(module, "append_dated_jsonl", fail_append)
    rec = build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="order", action="REJECT",
        reason="not_sizable", at_utc="2026-06-26T01:00:00+00:00",
    )
    first.record(rec)
    second.record(rec)

    health = deny_ledger_module.read_deny_ledger_health(tmp_path)
    assert health.write_failure_total == 2
    assert len(health.recent_failures) == 2


def test_failed_health_write_retries_after_next_successful_append(tmp_path, monkeypatch) -> None:
    import stockbot.learning.deny_ledger as module

    ledger = DenyLedger(tmp_path)
    real_append = module.append_dated_jsonl
    real_write = module.write_json
    writes = 0

    def fail_append(*_args, **_kwargs):
        raise OSError("transient-append")

    def fail_health_once(*args, **kwargs):
        nonlocal writes
        writes += 1
        if writes == 1:
            raise OSError("transient-health")
        return real_write(*args, **kwargs)

    monkeypatch.setattr(module, "append_dated_jsonl", fail_append)
    monkeypatch.setattr(module, "write_json", fail_health_once)
    rec = build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="order", action="REJECT",
        reason="not_sizable", at_utc="2026-06-26T01:00:00+00:00",
    )
    ledger.record(rec)
    assert deny_ledger_module.read_deny_ledger_health(tmp_path).write_failure_total == 0

    monkeypatch.setattr(module, "append_dated_jsonl", real_append)
    ledger.record(rec)  # 정상 append 경로가 미저장 health를 재시도
    assert deny_ledger_module.read_deny_ledger_health(tmp_path).write_failure_total == 1


def test_same_ledger_instance_threads_do_not_clear_each_others_pending_failure(
    tmp_path, monkeypatch,
) -> None:
    import stockbot.learning.deny_ledger as module

    ledger = DenyLedger(tmp_path)
    real_write = module.write_json
    first_health_write = Event()
    release_first = Event()
    second_append = Event()
    append_calls = 0

    def fail_append(*_args, **_kwargs):
        nonlocal append_calls
        append_calls += 1
        if append_calls == 2:
            second_append.set()
        raise OSError("disk-full")

    def block_first_health_write(*args, **kwargs):
        data = args[1]
        if data.get("write_failure_total") == 1 and not first_health_write.is_set():
            first_health_write.set()
            assert release_first.wait(timeout=2.0)
        return real_write(*args, **kwargs)

    monkeypatch.setattr(module, "append_dated_jsonl", fail_append)
    monkeypatch.setattr(module, "write_json", block_first_health_write)
    rec = build_deny_record(
        symbol="005930", trading_date="2026-06-26", source="order", action="REJECT",
        reason="not_sizable", at_utc="2026-06-26T01:00:00+00:00",
    )
    t1 = Thread(target=ledger.record, args=(rec,))
    t2 = Thread(target=ledger.record, args=(rec,))
    t1.start()
    assert first_health_write.wait(timeout=2.0)
    t2.start()
    second_append.wait(timeout=0.2)  # 구 구현이면 pending=2로 교차; mutex 구현이면 release 뒤 진행
    release_first.set()
    t1.join(timeout=2.0)
    t2.join(timeout=2.0)
    assert not t1.is_alive() and not t2.is_alive()

    health = deny_ledger_module.read_deny_ledger_health(tmp_path)
    assert health.write_failure_total == 2
    assert ledger.health().write_failure_total == 2


def test_deny_actions_are_block_reject() -> None:
    assert DENY_ACTIONS == ("BLOCK", "REJECT")


# ═══════════════════════════════════════════ (B) shadow 루프 배선: armed-but-denied 영속
def _cand(symbol="005930", *, risk_flags=(), playbooks=("INTRADAY_ORB",)) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=playbooks,
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _snap(symbol="005930", *, price=72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path, **kw) -> ShadowBook:
    kw.setdefault("session_date", market_trading_date("KR", _NOW))
    kw.setdefault("max_stop_pct_day", 0.49)
    kw.setdefault("max_stop_pct_swing", 0.49)
    # R1: daily-loss BLOCK deny 기록은 enforce 모드 거동(record 기본에선 차단 자체가 없음).
    kw.setdefault("capital_halt_mode", "enforce")
    return ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), **kw)


def test_shadow_disclosure_block_records_deny(tmp_path) -> None:
    book = _book(tmp_path)
    ok = book.consider_entry(
        _cand(risk_flags=("disclosure_block",)), _snap(), would_trigger=True, now=_NOW, atr=1000.0,
    )
    assert ok is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    r = rows[0]
    assert r["source"] == "shadow" and r["action"] == "BLOCK"
    assert r["hard_block"] == "disclosure_block"
    assert r["symbol"] == "005930" and r["would_trigger"] is True
    assert r["playbook"] == "INTRADAY_ORB" and r["situation"] == "breakout_retest"


def test_shadow_daily_loss_records_block_deny(tmp_path) -> None:
    book = _book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY  # daily-loss 게이트 발화
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0) is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    assert rows[0]["action"] == "BLOCK" and rows[0]["source"] == "shadow"


def test_shadow_successful_entry_records_no_deny(tmp_path) -> None:
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0) is True
    assert _read_deny(tmp_path) == []  # 진입 성공 = deny 원장 미기입


def test_shadow_dedup_is_not_a_deny(tmp_path) -> None:
    """이미 보유(같은 symbol/strategy) 재진입 시도 = dedup(중복) → deny 아님(원장 미기입)."""
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0) is True
    # 같은 setup 재시도 → has_setup dedup → False, but not a deny.
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0) is False
    assert _read_deny(tmp_path) == []


def test_shadow_not_sizable_deny_carries_the_sizer_reason(tmp_path) -> None:
    """왜 못 샀는지(사이저 사유)를 deny 원장까지 승계 — order path ``not_sizable: <reason>`` 동형.

    구 코드는 참여율 상한·명목 상한·예산 소진을 전부 ``"not_sizable"`` 한 단어로 뭉개, 원장만 보면
    원인 분해가 불가능했다(shadow deny 는 '왜 진입이 0 이었나'의 유일한 사후 근거다).
    """
    book = _book(tmp_path)
    # 1주(72,000)조차 ADV 100만 x 1% = 1만원을 넘는다 → 참여율 상한이 무진입 사유.
    ok = book.consider_entry(
        _cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0,
        avg_daily_turnover_krw=1_000_000.0,
    )
    assert ok is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    assert rows[0]["action"] == "REJECT" and rows[0]["source"] == "shadow"
    assert rows[0]["reason"] == "not_sizable: participation_cap_below_one_share"


def test_shadow_not_sizable_deny_carries_the_liquidity_denominator(tmp_path) -> None:
    """L1-3: "참여율 때문에 못 샀다"의 **분모와 그 출처**가 거부 행에 남는다.

    사유 문자열만 있으면 그 판정이 어떤 하루 거래대금(그리고 공식값인지 근사인지)을 분모로
    했는지 사후에 알 수 없다 — 같은 사유가 분모 오류 때문일 수도 있기 때문이다.
    """
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0,
        avg_daily_turnover_krw=1_000_000.0,
        liquidity_meta={
            "avg_daily_turnover_krw": 1_000_000.0,
            "adv_basis": "official",
            "adv_official_days": 20,
            "adv_proxy_days": 0,
        },
    ) is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    liquidity = rows[0]["features"]["liquidity"]
    assert liquidity["avg_daily_turnover_krw"] == 1_000_000.0
    assert liquidity["adv_basis"] == "official"


def test_shadow_entry_journal_carries_the_applied_participation_cap(tmp_path) -> None:
    """L1-3: 실제 적용된 상한(비율·어느 상한이 물었나)이 진입 저널에 영속된다.

    구 코드는 사이저 로그에만 남아 세션 감사가 원장만으로 셀 수 없었다.
    """
    import json

    from stockbot.learning.exit_attribution import trade_event_partition_paths

    book = _book(tmp_path)
    # ADV 1억 x 1% = 100만 → 72,000원짜리 40주(288만)가 13주(93.6만)로 clip.
    assert book.consider_entry(
        _cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0,
        avg_daily_turnover_krw=1.0e8,
        liquidity_meta={"avg_daily_turnover_krw": 1.0e8, "adv_basis": "mixed",
                        "adv_official_days": 12, "adv_proxy_days": 8},
    ) is True
    events = [
        json.loads(line)
        for path in trade_event_partition_paths(tmp_path)
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    snap = next(e for e in events if e["event_type"] == "ENTRY_SNAPSHOT")
    liquidity = snap["payload"]["feature_snapshot"]["entry_meta"]["liquidity"]
    assert liquidity["adv_basis"] == "mixed"
    assert liquidity["capped_by"] == "participation"
    assert liquidity["participation_pct"] <= 1.0
    assert liquidity["max_participation_pct"] == 1.0


def test_shadow_arm_limit_not_sizable_deny_carries_the_sizer_reason(tmp_path) -> None:
    """ARM(PULLBACK_LIMIT) 경로도 같은 승계 — 한 경로만 고치면 원장이 두 어휘로 갈린다."""
    book = _book(tmp_path)
    ok = book.consider_arm_limit(
        _cand(), _snap(), limit_price=71000.0, now=_NOW, atr=1000.0,
        avg_daily_turnover_krw=1_000_000.0,
    )
    assert ok is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    assert rows[0]["reason"] == "not_sizable: participation_cap_below_one_share"


# ═══════════════════════════════════════ (C) W5-L2b: 나머지 shadow 진입 경로 deny 배선(동형)
def test_shadow_arm_disclosure_block_records_deny(tmp_path) -> None:
    """consider_arm_limit(PULLBACK_LIMIT ARM) 의 disclosure 게이트도 deny 원장에 기입(consider_entry 동형)."""
    book = _book(tmp_path)
    ok = book.consider_arm_limit(
        _cand(risk_flags=("disclosure_block",)), _snap(), limit_price=71000.0, now=_NOW, atr=1000.0,
    )
    assert ok is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    r = rows[0]
    assert r["source"] == "shadow" and r["action"] == "BLOCK"
    assert r["hard_block"] == "disclosure_block" and r["would_trigger"] is True
    assert r["situation"] == "breakout_retest"  # S01_orb(INTRADAY_ORB) primary


def test_shadow_arm_limit_not_finite_records_deny(tmp_path) -> None:
    """arm 고유 게이트: 무장 앵커(limit_price) 부재 = REJECT limit_not_finite(consider_entry price_not_finite 동형)."""
    book = _book(tmp_path)
    assert book.consider_arm_limit(_cand(), _snap(), limit_price=None, now=_NOW, atr=1000.0) is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    assert rows[0]["action"] == "REJECT" and rows[0]["reason"] == "limit_not_finite"


def test_shadow_plan_disclosure_block_records_deny(tmp_path) -> None:
    """consider_plan_entry(2-leg 눌림 사다리) 의 disclosure 게이트도 deny 원장에 기입(동형)."""
    book = _book(tmp_path)
    ok = book.consider_plan_entry(
        _cand(risk_flags=("disclosure_block",), playbooks=("INTRADAY_PULLBACK_RETEST",)),
        _snap(), now=_NOW, atr=1000.0,
    )
    assert ok is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    r = rows[0]
    assert r["source"] == "shadow" and r["action"] == "BLOCK"
    assert r["hard_block"] == "disclosure_block" and r["situation"] == "pullback_ladder"


def test_shadow_retest_disclosure_block_records_deny(tmp_path) -> None:
    """consider_breakout_retest_plan(리테스트 사다리) 의 disclosure 게이트도 deny 원장에 기입(동형)."""
    book = _book(tmp_path)
    ok = book.consider_breakout_retest_plan(
        _cand(risk_flags=("disclosure_block",)),  # INTRADAY_MOMENTUM type = breakout family
        _snap(), now=_NOW, breakout_trigger=72500.0, atr=1000.0,
    )
    assert ok is False
    rows = _read_deny(tmp_path)
    assert len(rows) == 1
    assert rows[0]["action"] == "BLOCK" and rows[0]["hard_block"] == "disclosure_block"


def test_shadow_ladder_dedup_is_not_a_deny(tmp_path) -> None:
    """사다리 경로도 dedup(같은 symbol/strategy 보유)은 deny 아님(원장 미기입·consider_entry 동형)."""
    book = _book(tmp_path)
    # INTRADAY_ORB 로 먼저 진입 성공(같은 strategy S01_orb 보유).
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW, atr=1000.0) is True
    # 같은 (symbol, strategy) 로 리테스트 사다리 시도 → has_setup dedup → False, not a deny.
    assert book.consider_breakout_retest_plan(
        _cand(), _snap(), now=_NOW, breakout_trigger=72500.0, atr=1000.0,
    ) is False
    assert _read_deny(tmp_path) == []


# ══════════════ A2: (거래일, 심볼, 사유, source) 1회 dedup — 원장 sink 앞단 ═══════════════


def _degraded(symbol: str = "000660", *, reason: str = "bar_integrity_degraded",
              date: str = "2026-06-26", source: str = "shadow") -> EntryDenyRecord:
    return build_deny_record(
        symbol=symbol, trading_date=date, source=source, action="REJECT", reason=reason,
        would_trigger=False, features={"stage": DENY_STAGE_RETEST_CONFIRM}, at_utc=_TS,
    )


def test_record_once_per_day_writes_first_and_suppresses_repeats(tmp_path) -> None:
    ledger = DenyLedger(tmp_path)
    assert ledger.record_once_per_day(_degraded()) is True
    for _ in range(50):
        assert ledger.record_once_per_day(_degraded()) is False
    assert len(_read_deny(tmp_path)) == 1


def test_record_once_per_day_separates_symbol_reason_date_and_source(tmp_path) -> None:
    """dedup 키는 4축 전부 — 다른 심볼/사유/거래일/소스는 각자 1행씩 남아야 한다(정보 유실 0)."""
    ledger = DenyLedger(tmp_path)
    assert ledger.record_once_per_day(_degraded()) is True
    assert ledger.record_once_per_day(_degraded(symbol="005930")) is True
    assert ledger.record_once_per_day(_degraded(reason="other_reason")) is True
    assert ledger.record_once_per_day(_degraded(date="2026-06-25")) is True
    assert ledger.record_once_per_day(_degraded(source="order")) is True
    assert len(_read_deny(tmp_path)) == 5


def test_record_once_per_day_survives_new_instance_and_restart(tmp_path) -> None:
    """스탬프 = 원장 파일 자신. 프로세스 메모리를 비워도(재시작) 그 날짜 행이 다시 쌓이지 않는다."""
    assert DenyLedger(tmp_path).record_once_per_day(_degraded()) is True
    # 같은 프로세스의 새 인스턴스(호출부가 pass 마다 sink 를 만든다)
    assert DenyLedger(tmp_path).record_once_per_day(_degraded()) is False
    # 재시작 재현: 모듈 스코프 메모리를 비운다 → 파일에서 승계해야 한다
    deny_ledger_module._ONCE_KEYS.clear()
    assert DenyLedger(tmp_path).record_once_per_day(_degraded()) is False
    assert len(_read_deny(tmp_path)) == 1


def test_plain_record_is_never_deduped(tmp_path) -> None:
    """진입 게이트 결정(record)은 틱마다 새로 내려진 판단이라 dedup 대상이 아니다(기존 계약 보존)."""
    ledger = DenyLedger(tmp_path)
    for _ in range(3):
        ledger.record(_degraded())
    assert len(_read_deny(tmp_path)) == 3


# ══════════════ A3: stage 판독 — 성격이 다른 갈래를 한 수로 합산하지 않는다 ═══════════════


def test_deny_stage_defaults_to_entry_gate_for_legacy_rows() -> None:
    """stage 키가 없는 구 행 = 진입 게이트 결정(하위호환 기본값)."""
    assert deny_stage({"features": {}}) == DENY_STAGE_ENTRY_GATE
    assert deny_stage({}) == DENY_STAGE_ENTRY_GATE
    assert deny_stage(_degraded()) == DENY_STAGE_RETEST_CONFIRM


def test_filter_deny_stage_defaults_to_entry_gate_only() -> None:
    rows = [
        {"reason": "gate", "features": {}},
        {"reason": "hold", "features": {"stage": DENY_STAGE_RETEST_CONFIRM}},
        {"reason": "rescue", "features": {"stage": DENY_STAGE_RESCUE_STOP}},
    ]
    assert [r["reason"] for r in filter_deny_stage(rows)] == ["gate"]
    assert [r["reason"] for r in filter_deny_stage(rows, stage=DENY_STAGE_RESCUE_STOP)] == [
        "rescue"
    ]
    assert len(filter_deny_stage(rows, stage=None)) == 3
