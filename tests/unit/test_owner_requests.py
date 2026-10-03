"""owner 요청 채널 — 원장 계약 · 3 생산자 · API · 데스크 렌더 회귀 락.

봇이 못 하고 **사람만 할 수 있는 일**(MDC 로그인 세션 CSV 재수집·발행처 약관 확인)을 owner 에게
전달하는 경로다. 잠그는 계약:

  ① 같은 사정의 재발화는 항목을 늘리지 않는다(결정론 id · ``last_seen_utc`` 만 갱신 · ``since_utc`` 보존)
  ② 해소는 **각인**이지 삭제가 아니고, 생산자가 **판정하지 못한** 축은 조용히 해소되지 않는다
  ③ 보존 상한은 resolved 만 자른다(열린 요청은 상한과 무관하게 전건 보존)
  ④ 알림은 ACTION/URGENT 신규 1회(재발화 재전송 0 · 전송 실패는 다음 회차 재시도)
  ⑤ 3 생산자 각각의 발화/해소 케이스 — 판정 소스는 provider 신선도 계약·수집 게이트·마지막 회차 스탬프
  ⑥ 워커 슬롯은 **주입된 루트 안에서만** 쓴다(저장소 ``data/`` 무접촉)
  ⑦ API 는 부재/손상/정상을 서로 다른 status 로 낸다(빈 카드 위장 금지)
  ⑧ 데스크가 그 키를 실제로 읽는다(node 런타임 + 키 rename 뮤테이션으로 값이 사라지는 것까지)
"""
from __future__ import annotations

import copy
import importlib.util
import json
import shutil
import subprocess
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest
from fastapi.testclient import TestClient

from stockbot.shared.paths import krx_short_balance_ledger_dir, owner_requests_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.surface.dashboard.app import create_app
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
_HTML = (_REPO / "stockbot/surface/dashboard/templates/desk.html").read_text(encoding="utf-8")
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
# ③ 생산자 3종 (워커 슬롯)
# --------------------------------------------------------------------------- #
def _worker_module():
    spec = importlib.util.spec_from_file_location("owner_request_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path, settings: dict[str, str] | None = None):
    state, observe = tmp_path / "state", tmp_path / "observe"
    for path in (state, observe):
        path.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, tmp_path / "ledger"))
    monkeypatch.setattr(worker, "_surface_settings", lambda: Settings(dict(settings or {}), "test"))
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


def test_aaii_producer_fires_while_the_gate_is_closed_or_the_last_pass_failed(
    monkeypatch, tmp_path,
) -> None:
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)

    closed = worker._owner_request_aaii_terms(_NOW)
    assert closed is not None and closed.severity == SEVERITY_ACTION
    assert closed.evidence["enabled"] is False
    assert closed.evidence["license_status"] == "TOS_UNVERIFIED_BOT_WALL"

    monkeypatch.setattr(
        worker, "_surface_settings", lambda: Settings({"AAII_SENTIMENT_ENABLED": "true"}, "test"),
    )
    assert worker._owner_request_aaii_terms(_NOW) is None    # 켜졌고 아직 회차 없음 = 할 일 없음

    write_json(observe / "aaii_sentiment_refresh.json", {
        "status": "PARTIAL", "refresh_date": "2026-09-04", "blank_reason": "봇 벽 403",
    })
    blocked = worker._owner_request_aaii_terms(_NOW)
    assert blocked is not None and "PARTIAL" in blocked.reason and "봇 벽 403" in blocked.reason

    write_json(observe / "aaii_sentiment_refresh.json", {"status": "OK", "refresh_date": "2026-09-04"})
    assert worker._owner_request_aaii_terms(_NOW) is None


def test_spdr_producer_is_info_only_and_clears_once_the_gate_is_open(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)

    request = worker._owner_request_spdr_terms(_NOW)
    assert request is not None and request.severity == SEVERITY_INFO
    assert request.evidence["license_status"] == "PUBLISHER_TERMS_UNVERIFIED"

    monkeypatch.setattr(
        worker, "_surface_settings",
        lambda: Settings({"SPDR_SECTOR_HOLDINGS_ENABLED": "true"}, "test"),
    )
    assert worker._owner_request_spdr_terms(_NOW) is None


def test_the_worker_slot_writes_only_under_the_injected_observe_root(monkeypatch, tmp_path) -> None:
    worker = _worker_module()
    _state, observe = _wire(worker, monkeypatch, tmp_path)
    repo_ledger = owner_requests_path()                     # 저장소 기본 경로(data/observe)
    before = repo_ledger.read_bytes() if repo_ledger.exists() else None

    assert worker._refresh_owner_requests(now=_NOW, force=True) is True
    payload = json.loads(owner_requests_path(observe).read_text(encoding="utf-8"))
    kinds = sorted(row["kind"] for row in payload["requests"])
    assert kinds == ["AAII_SENTIMENT_TERMS", "KRX_MDC_SHORT_BALANCE_RECOLLECT",
                     "SPDR_SECTOR_HOLDINGS_TERMS"]
    after = repo_ledger.read_bytes() if repo_ledger.exists() else None
    assert after == before                                  # 저장소 data/ 무접촉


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
# ④ API
# --------------------------------------------------------------------------- #
@pytest.fixture
def client(tmp_path):
    state, logs, observe = tmp_path / "state", tmp_path / "logs", tmp_path / "observe"
    for path in (state, logs, observe):
        path.mkdir()
    api = TestClient(create_app(
        state, logs, surface_snapshot_path=observe / "surface_snapshot.json", observe_dir=observe,
    ))
    return api, observe


def test_api_reports_absent_and_then_projects_the_open_requests(client) -> None:
    api, observe = client
    empty = api.get("/api/owner_requests")
    assert empty.status_code == 200 and empty.json()["status"] == "MISSING"
    assert empty.json()["blank_reason"]

    record_owner_requests(
        [_request("K1")], evaluated_kinds=["K1"], observe_dir=observe, now="2026-09-04T00:00:00+00:00",
    )
    live = api.get("/api/owner_requests").json()
    assert live["status"] == "OK" and live["open_count"] == 1 and live["attention_count"] == 1
    row = live["requests"][0]
    assert row["title"] == "K1 제목" and row["how_to"] == ["첫 단계", "둘째 단계"]
    assert row["since_utc"] == "2026-09-04T00:00:00+00:00"


# --------------------------------------------------------------------------- #
# ⑤ 데스크 렌더(node 런타임 + 뮤테이션)
# --------------------------------------------------------------------------- #
def _fn(name: str) -> str:
    start = _HTML.index(f"\nfunction {name}(")
    return _HTML[start : _HTML.index("\nfunction ", start + 1)]


def _var(name: str) -> str:
    start = _HTML.index(f"\nvar {name}=")
    return _HTML[start + 1 : _HTML.index("\n", start + 1)] + "\n"


_STUBS = r"""
function esc(v){return String(v==null?'':v).replace(/[&<>"']/g,function(c){
  return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
function fmtKstStamp(v){return v==null||v===''?'시각 미확인':String(v);}
function cardT(tier,title,asof,body){return '<div class="card">'+esc(title)+'|'+esc(asof)+'|'+body+'</div>';}
"""


def _render(tmp_path: Path, fns: list[str], case: str, *, extra: str = "") -> str:
    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — 데스크 요청 카드 런타임 검증 미실행")
    source = tmp_path / "owner_request_case.js"
    source.write_text(_STUBS + extra + "".join(_fn(name) for name in fns) + "\n" + case, encoding="utf-8")
    proc = subprocess.run([node, str(source)], capture_output=True, text=True, encoding="utf-8")
    assert proc.returncode == 0, f"요청 카드 런타임 실패:\n{proc.stderr}"
    return proc.stdout


def _view(tmp_path: Path) -> dict[str, Any]:
    record_owner_requests(
        [_request("K1", severity=SEVERITY_ACTION), _request("K2", severity=SEVERITY_URGENT)],
        evaluated_kinds=["K1", "K2"], observe_dir=tmp_path, now="2026-09-04T00:00:00+00:00",
    )
    return project_owner_requests(load_owner_requests(tmp_path))


def test_desk_card_renders_the_reason_and_every_step_from_the_real_projection(tmp_path) -> None:
    view = _view(tmp_path)
    out = _render(
        tmp_path, ["ownerRequestCard"],
        f"process.stdout.write(ownerRequestCard({json.dumps(view, ensure_ascii=False)}));",
        extra=_var("OWNREQ_SEV_KO"),
    )
    assert "대기 2건" in out and "K2 제목" in out and "긴급" in out
    assert "첫 단계" in out and "둘째 단계" in out                  # 절차를 접지 않는다
    assert "출처 tests" in out

    # 뮤테이션: 절차 키를 바꾸면 단계가 사라져야 한다(다른 키에서 주워 오는 폴백 0).
    mutated = copy.deepcopy(view)
    mutated["requests"][0]["steps"] = mutated["requests"][0].pop("how_to")
    out2 = _render(
        tmp_path, ["ownerRequestCard"],
        f"process.stdout.write(ownerRequestCard({json.dumps(mutated, ensure_ascii=False)}));",
        extra=_var("OWNREQ_SEV_KO"),
    )
    assert "둘째 단계" in out2 and out2.count("첫 단계") < out.count("첫 단계")


def test_desk_card_states_the_reason_when_there_is_nothing_to_do(tmp_path) -> None:
    view = project_owner_requests(load_owner_requests(tmp_path))   # MISSING
    out = _render(
        tmp_path, ["ownerRequestCard"],
        f"process.stdout.write(ownerRequestCard({json.dumps(view, ensure_ascii=False)}));",
        extra=_var("OWNREQ_SEV_KO"),
    )
    assert "대기 0건" in out and "분석 워커 요청 슬롯 미가동" in out


def test_desk_card_refuses_to_read_an_unknown_payload_as_zero_requests(tmp_path) -> None:
    """라우트 부재(404 본문)·구버전 응답을 "요청 없음"으로 둔갑시키지 않는다(§3-O② 조용한 폴백)."""
    out = _render(
        tmp_path, ["ownerRequestCard"],
        'process.stdout.write(ownerRequestCard({detail:"Not Found"}));',
        extra=_var("OWNREQ_SEV_KO"),
    )
    assert "응답 형상 미상" in out and "요청 없음" not in out


def test_header_badge_counts_only_attention_requests_and_links_to_the_system_view(tmp_path) -> None:
    view = _view(tmp_path)
    out = _render(
        tmp_path, ["ownerRequestBadgeHtml"],
        f"process.stdout.write(ownerRequestBadgeHtml({json.dumps(view, ensure_ascii=False)}));",
    )
    # W13-C3: 요청 목록 자리는 시스템 화면 최상단 하나뿐 — 배지는 그곳으로 간다(지도 화면 카드 이관).
    assert "요청 2" in out and "nav('system')" in out and "badge err" in out   # URGENT → err 톤

    info_only = copy.deepcopy(view)
    info_only["attention_count"] = 0
    quiet = _render(
        tmp_path, ["ownerRequestBadgeHtml"],
        f"process.stdout.write(ownerRequestBadgeHtml({json.dumps(info_only, ensure_ascii=False)}));",
    )
    assert quiet == ""                                       # 할 일이 없으면 배지도 없다

    broken = _render(
        tmp_path, ["ownerRequestBadgeHtml"],
        'process.stdout.write(ownerRequestBadgeHtml({status:"UNREADABLE",blank_reason:"손상"}));',
    )
    assert "요청 원장 손상" in broken

    unreachable = _render(
        tmp_path, ["ownerRequestBadgeHtml"],
        'process.stdout.write(ownerRequestBadgeHtml({status:"UNREACHABLE",attention_count:0,'
        'requests:[],blank_reason:"HTTP 404"}));',
    )
    assert "요청 채널 오류" in unreachable          # 조회 실패를 "요청 0건"으로 숨기지 않는다


def test_desk_boots_and_polls_the_owner_request_channel() -> None:
    """생산자만 만들고 화면이 안 부르는 결함(§3-O)의 회귀 락 — 부팅·15초 폴 양쪽에 배선."""
    assert _HTML.count("loadOwnerRequests()") >= 3           # boot · 폴 · 시스템 화면 첫 진입
    assert "ownerRequestBadgeHtml(_OWNREQ)" in _HTML         # 헤더가 실제로 배지를 붙인다
    assert "ownerRequestCard(_OWNREQ)" in _HTML              # 시스템 화면이 실제로 카드를 붙인다
    fetch_body = _HTML[_HTML.index("function loadOwnerRequests("):]
    assert "if(!r.ok) throw" in fetch_body[: fetch_body.index(chr(10) + "function ")]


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
