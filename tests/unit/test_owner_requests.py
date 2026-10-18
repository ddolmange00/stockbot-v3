"""owner 요청 채널 — 원장 계약 · 생산자 · API · 데스크 렌더 회귀 락.

봇이 못 하고 **사람만 할 수 있는 일**(MDC 로그인 세션 CSV 재수집)을 owner 에게
전달하는 경로다. 잠그는 계약:

  ① 같은 사정의 재발화는 항목을 늘리지 않는다(결정론 id · ``last_seen_utc`` 만 갱신 · ``since_utc`` 보존)
  ② 해소는 **각인**이지 삭제가 아니고, 생산자가 **판정하지 못한** 축은 조용히 해소되지 않는다
  ③ 보존 상한은 resolved 만 자른다(열린 요청은 상한과 무관하게 전건 보존)
  ④ 알림은 ACTION/URGENT 신규 1회(재발화 재전송 0 · 전송 실패는 다음 회차 재시도)
  ⑤ 생산자의 발화/해소 케이스 — 판정 소스는 provider 신선도 계약. AAII · SPDR 약관 생산자는 수집기와
     함께 빠졌고(리드 2026-10-18, 약관 부록 C9 · C10) 그 kind 는 '판정됨 · 발화 없음'으로 해소된다
  ⑥ 워커 슬롯은 **주입된 루트 안에서만** 쓴다(저장소 ``data/`` 무접촉)
  ⑦ API 는 부재/손상/정상을 서로 다른 status 로 낸다(빈 카드 위장 금지)
  ⑧ 데스크가 그 키를 실제로 읽는다(node 런타임 + 키 rename 뮤테이션으로 값이 사라지는 것까지)
"""
from __future__ import annotations

import importlib.util
import json
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

from stockbot.shared.paths import krx_short_balance_ledger_dir, owner_requests_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.owner_requests import (
    MAX_RETAINED,
    SEVERITY_ACTION,
    SEVERITY_INFO,
    SEVERITY_URGENT,
    OwnerRequest,
    load_owner_requests,
    project_owner_requests,
    record_owner_requests,
)

_REPO = Path(__file__).resolve().parents[2]
_WORKER = _REPO / "scripts/ops/data_jobs/_worker_slots.py"
_JOB = _REPO / "scripts/ops/data_jobs/owner_requests.py"
#: 2026-09-04 12:00 UTC = 9/4(금) 21:00 KST.
_NOW = datetime(2026, 9, 4, 12, 0, tzinfo=UTC)


def _request(
    kind: str = "K1", *, severity: str = SEVERITY_ACTION, reason: str = "사유", key: str = "",
) -> OwnerRequest:
    return OwnerRequest(
        kind=kind, title=f"{kind} 제목", reason=reason, how_to=("첫 단계", "둘째 단계"),
        severity=severity, source="tests", key=key, evidence={"n": 1},
    )


def _rows(observe: Path) -> list[dict[str, Any]]:
    return json.loads(owner_requests_path(observe).read_text(encoding="utf-8"))["requests"]


# --------------------------------------------------------------------------- #
# ① 값 계약
# --------------------------------------------------------------------------- #
def test_request_id_is_deterministic_from_kind_and_key() -> None:
    assert _request("K1").request_id == "K1"
    assert _request("K1", key="KOSPI").request_id == "K1:KOSPI"


def test_a_request_without_steps_or_with_an_unknown_severity_is_refused() -> None:
    with pytest.raises(ValueError, match="how_to"):
        OwnerRequest(kind="K", title="t", reason="r", how_to=(), severity=SEVERITY_ACTION, source="s")
    with pytest.raises(ValueError, match="severity"):
        OwnerRequest(kind="K", title="t", reason="r", how_to=("a",), severity="LOUD", source="s")


# --------------------------------------------------------------------------- #
# ② 원장 정산(멱등 · 해소 · 보존 · 알림)
# --------------------------------------------------------------------------- #
def test_refiring_the_same_request_keeps_one_row_and_only_moves_last_seen(tmp_path) -> None:
    first = record_owner_requests(
        [_request()], evaluated_kinds=["K1"], observe_dir=tmp_path, now="2026-09-04T00:00:00+00:00",
    )
    assert first["opened"] == ["K1"] and first["open_count"] == 1

    again = record_owner_requests(
        [_request(reason="사유가 바뀌었다")], evaluated_kinds=["K1"], observe_dir=tmp_path,
        now="2026-09-04T01:00:00+00:00",
    )
    assert again["opened"] == [] and again["reopened"] == []
    rows = _rows(tmp_path)
    assert len(rows) == 1                                   # 중복 0
    assert rows[0]["since_utc"] == "2026-09-04T00:00:00+00:00"   # 대기 시작은 보존
    assert rows[0]["last_seen_utc"] == "2026-09-04T01:00:00+00:00"
    assert rows[0]["reason"] == "사유가 바뀌었다"            # 가변 사실은 최신으로
    assert rows[0]["resolved_utc"] is None


def test_a_kind_that_was_evaluated_and_no_longer_fires_is_stamped_resolved(tmp_path) -> None:
    record_owner_requests([_request()], evaluated_kinds=["K1"], observe_dir=tmp_path, now="T0")
    summary = record_owner_requests([], evaluated_kinds=["K1"], observe_dir=tmp_path, now="T1")
    assert summary["resolved"] == ["K1"] and summary["open_count"] == 0
    rows = _rows(tmp_path)
    assert len(rows) == 1 and rows[0]["resolved_utc"] == "T1"   # 삭제가 아니라 각인


def test_a_kind_that_could_not_be_evaluated_is_never_silently_resolved(tmp_path) -> None:
    record_owner_requests([_request()], evaluated_kinds=["K1"], observe_dir=tmp_path, now="T0")
    summary = record_owner_requests([], evaluated_kinds=[], observe_dir=tmp_path, now="T1")
    assert summary["resolved"] == [] and summary["open_count"] == 1
    assert _rows(tmp_path)[0]["resolved_utc"] is None


def test_a_resolved_request_that_fires_again_reopens_with_a_new_waiting_start(tmp_path) -> None:
    record_owner_requests([_request()], evaluated_kinds=["K1"], observe_dir=tmp_path, now="T0")
    record_owner_requests([], evaluated_kinds=["K1"], observe_dir=tmp_path, now="T1")
    summary = record_owner_requests(
        [_request()], evaluated_kinds=["K1"], observe_dir=tmp_path, now="T2",
    )
    assert summary["reopened"] == ["K1"]
    rows = _rows(tmp_path)
    assert len(rows) == 1
    assert rows[0]["since_utc"] == "T2" and rows[0]["resolved_utc"] is None


def test_retention_trims_resolved_rows_but_never_the_open_ones(tmp_path) -> None:
    many = [_request(f"K{i:03d}") for i in range(MAX_RETAINED + 5)]
    record_owner_requests(many, evaluated_kinds=[r.kind for r in many], observe_dir=tmp_path, now="T0")
    assert len(_rows(tmp_path)) == MAX_RETAINED + 5          # open 은 상한과 무관하게 전건

    # 전건 해소 → resolved 만 남고 상한이 걸린다.
    record_owner_requests([], evaluated_kinds=[r.kind for r in many], observe_dir=tmp_path, now="T1")
    assert len(_rows(tmp_path)) == MAX_RETAINED


def test_attention_requests_notify_once_and_info_never_notifies(tmp_path) -> None:
    sent: list[str] = []
    record_owner_requests(
        [_request("A"), _request("I", severity=SEVERITY_INFO)],
        evaluated_kinds=["A", "I"], observe_dir=tmp_path, now="T0", notify=sent.append,
    )
    assert len(sent) == 1 and sent[0].startswith("[owner 요청 · ACTION] A 제목")
    assert "첫 단계" in sent[0]

    record_owner_requests(
        [_request("A"), _request("I", severity=SEVERITY_INFO)],
        evaluated_kinds=["A", "I"], observe_dir=tmp_path, now="T1", notify=sent.append,
    )
    assert len(sent) == 1                                   # 재발화 재전송 0
    by_id = {row["request_id"]: row for row in _rows(tmp_path)}
    assert by_id["A"]["notified_utc"] == "T0" and by_id["I"]["notified_utc"] is None


def test_a_failing_notifier_leaves_the_request_unnotified_for_the_next_pass(tmp_path) -> None:
    def boom(_message: str) -> None:
        raise RuntimeError("telegram down")

    summary = record_owner_requests(
        [_request("A")], evaluated_kinds=["A"], observe_dir=tmp_path, now="T0", notify=boom,
    )
    assert summary["notified"] == [] and _rows(tmp_path)[0]["notified_utc"] is None

    sent: list[str] = []
    record_owner_requests(
        [_request("A")], evaluated_kinds=["A"], observe_dir=tmp_path, now="T1", notify=sent.append,
    )
    assert len(sent) == 1 and _rows(tmp_path)[0]["notified_utc"] == "T1"


def test_projection_separates_absent_broken_and_ordered_open_rows(tmp_path) -> None:
    assert project_owner_requests(load_owner_requests(tmp_path))["status"] == "MISSING"

    owner_requests_path(tmp_path).write_text("{ not json", encoding="utf-8")
    broken = project_owner_requests(load_owner_requests(tmp_path))
    assert broken["status"] == "UNREADABLE" and broken["blank_reason"]

    record_owner_requests(
        [_request("INFO_ONE", severity=SEVERITY_INFO), _request("URGENT_ONE", severity=SEVERITY_URGENT),
         _request("ACTION_ONE", severity=SEVERITY_ACTION)],
        evaluated_kinds=["INFO_ONE", "URGENT_ONE", "ACTION_ONE"], observe_dir=tmp_path, now="T0",
    )
    view = project_owner_requests(load_owner_requests(tmp_path))
    assert view["status"] == "OK" and view["open_count"] == 3
    assert view["attention_count"] == 2                     # INFO 는 배지에서 빠진다
    assert [row["kind"] for row in view["requests"]] == ["URGENT_ONE", "ACTION_ONE", "INFO_ONE"]


# --------------------------------------------------------------------------- #
# ③ 생산자 (워커 슬롯)
# --------------------------------------------------------------------------- #
def _worker_module():
    spec = importlib.util.spec_from_file_location("owner_request_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path):
    state, observe = tmp_path / "state", tmp_path / "observe"
    for path in (state, observe):
        path.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, tmp_path / "ledger"))
    return state, observe


def _short_balance_ledger(state: Path, published_for: str) -> None:
    write_json(
        krx_short_balance_ledger_dir(state) / f"KR_short_balance_{published_for}.json",
        {"version": 1, "published_for": published_for, "bars": {"005930": [
            {"date": published_for, "short_ratio_pct": 1.23, "balance_qty": 1000.0},
        ]}},
    )


def test_short_balance_producer_fires_when_the_ledger_is_absent(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    request = worker._owner_request_short_balance(_NOW)
    assert request is not None
    assert request.kind == "KRX_MDC_SHORT_BALANCE_RECOLLECT"
    assert request.severity == SEVERITY_ACTION
    assert request.evidence["state"] == "UNSUPPORTED"
    assert request.evidence["checked_for_trading_date"] == "20260904"
    assert any("data/inbox/krx_mdc/short_balance/" in step for step in request.how_to)


def test_short_balance_producer_fires_on_a_stale_ledger_and_clears_on_a_fresh_one(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    state, _observe = _wire(worker, monkeypatch, tmp_path)

    _short_balance_ledger(state, "20260820")                # 신선도 계약(3 거래일) 초과
    stale = worker._owner_request_short_balance(_NOW)
    assert stale is not None and stale.evidence["state"] == "STALE"
    assert stale.evidence["last_published_for"] == "20260820"

    _short_balance_ledger(state, "20260902")                # T+2 공표 = 정상 지연
    assert worker._owner_request_short_balance(_NOW) is None


def test_the_worker_slot_writes_only_under_the_injected_observe_root(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)
    repo_ledger = owner_requests_path()                     # 저장소 기본 경로(data/observe)
    before = repo_ledger.read_bytes() if repo_ledger.exists() else None

    assert worker._refresh_owner_requests(now=_NOW, force=True) is True
    payload = json.loads(owner_requests_path(observe).read_text(encoding="utf-8"))
    kinds = sorted(row["kind"] for row in payload["requests"])
    assert kinds == ["KRX_MDC_SHORT_BALANCE_RECOLLECT"]
    after = repo_ledger.read_bytes() if repo_ledger.exists() else None
    assert after == before                                  # 저장소 data/ 무접촉


def test_an_open_request_of_a_retired_kind_resolves_on_the_next_pass(monkeypatch, tmp_path) -> None:
    """리드 2026-10-18: AAII · SPDR 약관 생산자는 수집기와 함께 빠졌다. 그 kind 의 열린 옛 요청은
    미판정 축으로 남지 않고 다음 회차에 해소로 각인된다(행은 지우지 않는다)."""
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)
    record_owner_requests(
        [_request(kind, severity=severity) for kind, severity in (
            ("AAII_SENTIMENT_TERMS", SEVERITY_ACTION), ("SPDR_SECTOR_HOLDINGS_TERMS", SEVERITY_INFO),
        )],
        evaluated_kinds=("AAII_SENTIMENT_TERMS", "SPDR_SECTOR_HOLDINGS_TERMS"),
        observe_dir=observe, now="2026-09-01T00:00:00+00:00",
    )

    assert worker._refresh_owner_requests(now=_NOW, force=True) is True
    rows = {row["request_id"]: row for row in _rows(observe)}
    for kind in ("AAII_SENTIMENT_TERMS", "SPDR_SECTOR_HOLDINGS_TERMS"):
        assert rows[kind]["resolved_utc"] == _NOW.isoformat()
        assert rows[kind]["since_utc"] == "2026-09-01T00:00:00+00:00"
    assert rows["KRX_MDC_SHORT_BALANCE_RECOLLECT"]["resolved_utc"] is None


def test_a_producer_that_raises_leaves_its_open_request_untouched(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)
    assert worker._refresh_owner_requests(now=_NOW, force=True) is True

    def boom(_now):
        raise RuntimeError("ledger dir unreadable")

    monkeypatch.setattr(worker, "_OWNER_REQUEST_PRODUCERS", (
        ("KRX_MDC_SHORT_BALANCE_RECOLLECT", boom),
    ))
    assert worker._refresh_owner_requests(now=_NOW, force=True) is True
    rows = {row["request_id"]: row for row in
            json.loads(owner_requests_path(observe).read_text(encoding="utf-8"))["requests"]}
    assert rows["KRX_MDC_SHORT_BALANCE_RECOLLECT"]["resolved_utc"] is None


# --------------------------------------------------------------------------- #
# ⑨ 텔레그램 sink(W12-A 잔여) — seam 에 실제 전송 구현을 붙인다
# --------------------------------------------------------------------------- #
def test_no_notifier_is_built_without_a_credential_file(monkeypatch, tmp_path, capsys) -> None:
    """채널 미설정은 **정직한 미가동**이다 — 요청은 원장·데스크로 계속 간다."""
    worker = _worker_module()

    assert worker.build_owner_request_notifier("") is None
    assert "원장·데스크 카드로만" in capsys.readouterr().err


def test_placeholder_credentials_do_not_produce_a_sender(tmp_path, capsys) -> None:
    worker = _worker_module()
    env = tmp_path / "t.env"
    env.write_text(
        "TELEGRAM_BOT_TOKEN=your-token\nTELEGRAM_CHAT_ID=your-chat\n", encoding="utf-8",
    )

    assert worker.build_owner_request_notifier(str(env)) is None
    assert "placeholder" in capsys.readouterr().err


def test_an_unreadable_credential_file_is_reported_without_leaking_the_path(tmp_path, capsys) -> None:
    worker = _worker_module()

    assert worker.build_owner_request_notifier(str(tmp_path / "absent.env")) is None
    error = capsys.readouterr().err
    assert "unavailable" in error
    assert "absent.env" not in error       # 경로·토큰 노출 0


def _stub_notifier(worker, monkeypatch, *, sent: list[str], ok: bool):
    import stockbot.surface.telegram.notifier as telegram

    class _Stub:
        enabled = True

        @classmethod
        def from_settings(cls, _settings, **_kw):
            return cls()

        def send(self, text: str) -> bool:
            sent.append(text)
            return ok

    monkeypatch.setattr(telegram, "TelegramNotifier", _Stub)


def _env(tmp_path) -> str:
    env = tmp_path / "t.env"
    env.write_text("TELEGRAM_BOT_TOKEN=real-token\nTELEGRAM_CHAT_ID=42\n", encoding="utf-8")
    return str(env)


def test_a_new_attention_request_is_sent_once_and_never_resent(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)
    sent: list[str] = []
    _stub_notifier(worker, monkeypatch, sent=sent, ok=True)
    monkeypatch.setattr(
        worker, "_owner_request_notifier", worker.build_owner_request_notifier(_env(tmp_path)),
    )

    assert worker._refresh_owner_requests(now=_NOW, force=True) is True
    first = list(sent)
    assert worker._refresh_owner_requests(now=_NOW, force=True) is True

    assert sent == first                      # 재발화 재전송 0
    assert first and all(text.startswith("[owner 요청 · ") for text in first)
    assert all("INFO" not in text for text in first)   # 배지 등급만 전송
    assert all("token" not in text.lower() for text in first)
    rows = {row["request_id"]: row for row in _rows(observe)}
    assert rows["KRX_MDC_SHORT_BALANCE_RECOLLECT"]["notified_utc"] == _NOW.isoformat()


def test_a_rejected_send_leaves_the_request_unnotified_for_the_next_pass(
    monkeypatch, tmp_path,
) -> None:
    """뮤테이션: 전송 실패를 삼키면 '보냈다'고 거짓 각인된다 — 실패는 예외로 올라야 한다."""
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)
    sent: list[str] = []
    _stub_notifier(worker, monkeypatch, sent=sent, ok=False)
    monkeypatch.setattr(
        worker, "_owner_request_notifier", worker.build_owner_request_notifier(_env(tmp_path)),
    )

    assert worker._refresh_owner_requests(now=_NOW, force=True) is True

    assert sent                               # 시도는 했다
    rows = {row["request_id"]: row for row in _rows(observe)}
    assert rows["KRX_MDC_SHORT_BALANCE_RECOLLECT"]["notified_utc"] is None


def test_the_slot_has_no_send_capability_unless_main_assembled_one() -> None:
    """부팅하지 않은 프로세스(테스트 포함)는 알림 능력이 없다 — 조립은 owner_requests 잡 main() 소유."""
    worker = _worker_module()
    source = _WORKER.read_text(encoding="utf-8")

    assert worker._owner_request_notifier is None
    assert "notify=_owner_request_notifier," in source
    assert "worker.build_owner_request_notifier()" in _JOB.read_text(encoding="utf-8")


def _hold_marker(state: Path, doc: object) -> Path:
    path = state / "us_identity" / "archive" / "nasdaqtrader.hold.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(doc if isinstance(doc, str) else json.dumps(doc), encoding="utf-8")
    return path


def test_a_held_symbol_master_day_raises_until_its_marker_goes(monkeypatch, tmp_path) -> None:
    """리드 2026-10-18: 상시 실행의 보류 표지가 있는 동안 ACTION 요청(날짜마다 한 행), 표지가 없어지면 해소."""
    worker = _worker_module()
    state, observe = _wire(worker, monkeypatch, tmp_path)
    assert worker._owner_request_symbol_master_hold(_NOW) is None
    marker = _hold_marker(state, {
        "schema": "nasdaqtrader_hold.v1", "date_et": "2026-10-07",
        "failed_gates": "gate 5 runner universe: IBM RENAMED (CikPair)", "report": "daily/2026-10-07.json",
        "resolve": "stock-migrate symbols us-daily --day 2026-10-07 --evidence <filings.csv> --apply",
    })
    request = worker._owner_request_symbol_master_hold(_NOW)
    assert request is not None
    assert (request.request_id, request.severity) == ("SYMBOL_MASTER_GATE_HOLD:2026-10-07", SEVERITY_ACTION)
    assert "gate 5" in request.reason
    assert any("--evidence <filings.csv>" in step for step in request.how_to)
    assert worker._refresh_owner_requests(now=_NOW, force=True) is True
    rows = {row["request_id"]: row for row in _rows(observe)}
    assert rows["SYMBOL_MASTER_GATE_HOLD:2026-10-07"]["resolved_utc"] is None
    marker.unlink()
    later = datetime(2026, 9, 4, 13, 0, tzinfo=UTC)
    assert worker._refresh_owner_requests(now=later, force=True) is True
    rows = {row["request_id"]: row for row in _rows(observe)}
    assert rows["SYMBOL_MASTER_GATE_HOLD:2026-10-07"]["resolved_utc"] == later.isoformat()
    _hold_marker(state, "{")
    unreadable = worker._owner_request_symbol_master_hold(_NOW)
    assert unreadable is not None and unreadable.request_id == "SYMBOL_MASTER_GATE_HOLD:unreadable"
