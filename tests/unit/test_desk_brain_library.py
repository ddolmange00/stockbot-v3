"""KN-3 — AI 두뇌 시각화 · 자료실 · 표 우쏠림 수리 테스트.

화면 코드(desk.html)는 파이썬 테스트로 실행할 수 없으므로 **구조를 소스로 검증**한다: 레일·뷰·
렌더 함수의 정합, rowsub colspan 이 그 표의 열 수와 맞는지, 수치 열이 문장을 품지 않는지.
데이터 축(지식 성장 시계열·자료실 목록)은 실제 함수로 검증한다.
"""
from __future__ import annotations

import re
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis.knowledge_base import growth_series, knowledge_summary, register_knowledge
from stockbot.shared.contracts.broker_report import (
    DOC_KIND_COMPANY_REPORT,
    DOC_KIND_STRATEGY_MATERIAL,
    SYMBOL_CONFIDENCE_HIGH,
    SYMBOL_CONFIDENCE_UNMATCHED,
    BrokerReport,
)
from stockbot.shared.contracts.knowledge_item import (
    KNOWLEDGE_KIND_STRATEGY_NOTE,
    KNOWLEDGE_KIND_SYMBOL_THESIS,
    KnowledgeItem,
)
from stockbot.shared.paths import broker_report_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app

_REPO = Path(__file__).resolve().parents[2]
_DESK = (_REPO / "stockbot/surface/dashboard/templates/desk.html").read_text(encoding="utf-8")


# ── 성장 시계열(두뇌 곡선 재료) ───────────────────────────────────────────────


def _item(item_id: str, day: str, kind: str = KNOWLEDGE_KIND_SYMBOL_THESIS) -> KnowledgeItem:
    return KnowledgeItem(
        item_id=item_id, kind=kind, title="t", content="c", source="s",
        registered_at=f"{day}T01:00:00+00:00",
        symbol="005930" if kind == KNOWLEDGE_KIND_SYMBOL_THESIS else None,
    )


def test_growth_series_is_cumulative_by_registration_day():
    series = growth_series([
        _item("a" * 32, "2026-08-01"), _item("b" * 32, "2026-08-01"),
        _item("c" * 32, "2026-08-03", KNOWLEDGE_KIND_STRATEGY_NOTE),
    ])
    assert series == [
        {"date": "2026-08-01", "added": 2, "total": 2},
        {"date": "2026-08-03", "added": 1, "total": 3},
    ]


def test_growth_series_is_empty_without_knowledge():
    assert growth_series([]) == []


def test_summary_carries_growth_and_first_registration(tmp_path):
    register_knowledge(_item("d" * 32, "2026-08-02"), knowledge_root=tmp_path)
    body = knowledge_summary(tmp_path)
    assert body["growth"] == [{"date": "2026-08-02", "added": 1, "total": 1}]
    assert body["first_registered_at"].startswith("2026-08-02")
    assert len(body["recent"]) == 1        # 피드는 최근 10건까지


# ── 자료실 ───────────────────────────────────────────────────────────────────


@pytest.fixture
def client(tmp_path):
    state, logs, observe = tmp_path / "state", tmp_path / "logs", tmp_path / "observe"
    for path in (state, logs, observe):
        path.mkdir()
    api = TestClient(create_app(
        state, logs, surface_snapshot_path=observe / "surface_snapshot.json",
        observe_dir=observe, inbox_dir=tmp_path / "inbox", knowledge_root=tmp_path / "knowledge",
    ))
    return api, observe


def _report(observe: Path, sha: str, *, kind: str, symbol: str | None) -> None:
    report = BrokerReport(
        source_file=f"{sha[:4]}.pdf", file_sha256=sha, registered_at=f"2026-08-05T0{sha[0]}:00:00+00:00",
        symbol=symbol,
        symbol_confidence=SYMBOL_CONFIDENCE_HIGH if symbol else SYMBOL_CONFIDENCE_UNMATCHED,
        doc_kind=kind, target_price_krw=92000 if symbol else None,
    )
    write_json(broker_report_path(observe, report.storage_symbol, sha), report.to_dict())


def test_library_lists_every_document_kind_with_counts(client):
    api, observe = client
    _report(observe, "1" * 64, kind=DOC_KIND_COMPANY_REPORT, symbol="005930")
    _report(observe, "2" * 64, kind=DOC_KIND_STRATEGY_MATERIAL, symbol=None)
    _report(observe, "3" * 64, kind="UNKNOWN", symbol=None)
    body = api.get("/api/reports/library").json()
    assert body["ok"] is True
    assert body["count"] == 3
    assert body["counts"] == {"COMPANY_REPORT": 1, "STRATEGY_MATERIAL": 1, "UNKNOWN": 1}
    # 최근 처리순(등록 시각 내림차순)
    assert [row["file_sha256"][0] for row in body["items"]] == ["3", "2", "1"]


def test_library_is_honest_when_empty(client):
    api, _observe = client
    body = api.get("/api/reports/library").json()
    assert body["status"] == "EMPTY"
    assert "업로드" in body["blank_reason"]


# ── 화면 구조(레일·뷰·렌더 함수 정합) ────────────────────────────────────────


def _fn(name: str) -> str:
    """desk.html 인라인 JS 의 최상위 ``function <name>(`` 한 개 본문."""
    start = _DESK.index(f"\nfunction {name}(")
    return _DESK[start : _DESK.index("\nfunction ", start + 1)]


def test_new_rails_have_a_view_and_a_render_function():
    """W13 C1 정정: 자료실은 레일 화면이 아니라 **지도·자료실 화면의 서브 화면**이다(레일 11칸 →
    8칸). 지켜야 할 사실은 "두 화면이 도달 가능하고 각자 뷰·렌더 함수를 갖는다"이지 "레일 칸이
    둘"이 아니다 — 서브 화면 탭(#subnav)이 자료실 입구를 소유하고 nav('library') 도 그대로 산다."""
    assert 'data-nav="brain"' in _DESK, "지도·자료실 레일 버튼 없음"
    assert 'data-nav="library"' not in _DESK, "자료실이 다시 레일 화면이 됐다"
    for view in ("brain", "learn", "library"):
        assert f'id="v-{view}"' in _DESK, f"{view} 뷰 컨테이너 없음"
    nav = re.search(r"var NAV = \[([^\]]+)\]", _DESK).group(1)
    assert "'brain'" in nav and "'library'" not in nav
    # W13 C3: 서브 화면 3개 — 지식 회로 · 학습 · 자료실.
    assert "brain:['brain','learn','library']" in _DESK, "서브 화면이 어느 칸에도 속하지 않는다"
    assert "library:'자료실'" in _DESK and "learn:'학습'" in _DESK, "서브 화면 탭 라벨이 없다"
    # 탭 이름은 타이틀바 도구('구조도' = /atlas 전체 파이프라인 페이지)와 겹치지 않는다.
    assert "brain:'지식 회로'" in _DESK
    dispatch = re.search(r"var RENDER_FNS=\{(.+?)\};", _DESK, re.S).group(1)
    assert "brain:renderBrain" in dispatch and "library:renderLibrary" in dispatch
    assert "learn:renderLearn" in dispatch
    for fn in ("function renderBrain(", "function renderLearn(", "function renderLibrary(",
               "function brainMapCard(", "function brainGrowthCard(",
               "function brainFeedCard(", "function brainSpecCard(",
               "function atlasIntroCard("):
        assert fn in _DESK, f"{fn} 정의 없음"
    # 성장 곡선·학습 피드는 학습 탭이 소유하고 구조도는 회로만 그린다(같은 카드가 두 화면에 서지
    # 않는다 — 인벤토리 §2 중복 표시 계열).
    learn = _fn("renderLearn")
    brain = _fn("renderBrain")
    for call in ("brainGrowthCard()", "brainFeedCard()"):
        assert call in learn and call not in brain
    for call in ("brainMapCard()", "atlasIntroCard()"):
        assert call in brain and call not in learn
    # owner 요청사항의 자리는 시스템 화면 하나다(지도에 사본을 남기지 않는다).
    assert "ownerRequestCard" not in brain and "ownerRequestCard(_OWNREQ)" in _fn("renderSystem")
    assert 'href="/atlas"' in _DESK
    assert "전체 파이프라인 열기" in _DESK


def test_existing_cards_are_not_removed():
    """기존 카드 소멸 0 — 새 레일이 기존 화면을 대체하지 않는다."""
    for fn in ("function renderBrief(", "function renderPortfolio(", "function renderSystem(",
               "function proposalsCard(", "function knowledgeCard(", "function renderWatch("):
        assert fn in _DESK


def test_brain_map_marks_unwired_axes_as_planned():
    """미배선은 회색 점선 + '예정' — 있는 척 금지. 미장 시세는 SU 이후 실선."""
    assert "'planned'" in _DESK
    assert "stroke-dasharray" in _DESK
    assert "예정" in _DESK
    assert "실선 = 실제 배선 · 점선 = 예정" in _DESK
    map_fn = _DESK[_DESK.index("function brainMapCard("):]
    map_fn = map_fn[:map_fn.index("\nfunction ")]
    assert "실주문 Live" in map_fn and "planned" in map_fn
    assert "미장 시세·지식" in map_fn
    assert "미배선" not in map_fn


def test_analysis_screen_upload_moved_to_the_library():
    """종목 화면은 조회 전용 — 업로드 버튼이 없고 자료실 링크가 있다."""
    assert "uploadBrokerReport" not in _DESK          # 종목 화면 업로드 핸들러 제거(죽은 코드 0)
    assert "자료실에서 업로드" in _DESK
    assert "function uploadLibraryFile(" in _DESK     # 업로드는 자료실 한 곳


# ── 우쏠림 수리 ──────────────────────────────────────────────────────────────


def test_numeric_cells_are_pinned_and_long_text_wraps():
    assert "tbody td.num, thead th.num{font-variant-numeric:tabular-nums; white-space:nowrap;}" in _DESK
    assert "tr.rowsub td{" in _DESK
    assert "td.reason{max-width:420px;}" in _DESK


def test_every_rowsub_colspan_matches_its_table_width():
    """열 수가 어긋나면 표가 깨진다 — 각 rowsub 의 colspan 을 그 표 헤더 열 수와 대조."""
    rows = list(re.finditer(r'rowsub"><td colspan="(\d+)"', _DESK))
    assert rows, "rowsub 수리가 사라졌다"
    for row in rows:
        fn_start = _DESK.rfind("\nfunction ", 0, row.start())
        fn_end = _DESK.find("\nfunction ", row.end())
        block = _DESK[fn_start : fn_end if fn_end >= 0 else len(_DESK)]
        headers = list(re.finditer(r"<thead><tr>.*?</tr></thead>", block, re.DOTALL))
        if not headers and fn_end >= 0:
            # Row helper(libDocRow)가 바로 다음 renderer(renderLibrary)에 주입되는 구조.
            next_fn_end = _DESK.find("\nfunction ", fn_end + 1)
            block = _DESK[fn_start : next_fn_end if next_fn_end >= 0 else len(_DESK)]
            headers = list(re.finditer(r"<thead><tr>.*?</tr></thead>", block, re.DOTALL))
        assert headers, "rowsub가 속한 renderer의 table header를 찾지 못했다"
        local_row_start = row.start() - fn_start
        header = min(headers, key=lambda match: abs(match.start() - local_row_start))
        width = len(re.findall(r"<th(?:\s|>)", header.group(0)))
        assert int(row.group(1)) == width, (
            f"rowsub colspan={row.group(1)} 이 직전 table header 열 수={width} 와 다르다"
        )


def test_forward_table_moved_the_pending_reason_out_of_the_numeric_row():
    """owner 스크린샷의 그 표 — 사유 문장이 수치 열을 밀지 않는다."""
    block = _DESK[_DESK.index("function csForwardBlock("):]
    block = block[:block.index("\nfunction ")]
    assert 'colspan="5"' not in block                  # 구 형태(사유가 수치 열을 통째로 차지)
    assert 'rowsub"><td colspan="6" class="reason"' in block
    assert "종가기준 IC" in block and "class=\"num\">'+(xs&&xs.n!=null?fmtNum(xs.n):'—')+'</td></tr>'" in block


def test_no_hanja_in_the_new_screens():
    """표기 규율 — 한글·영어만."""
    for fn_name in ("function renderBrain(", "function renderLibrary(", "function brainMapCard("):
        block = _DESK[_DESK.index(fn_name):]
        block = block[:block.index("\nfunction ")]
        assert re.search(r"[一-鿿]", block) is None, f"{fn_name} 에 한자"
