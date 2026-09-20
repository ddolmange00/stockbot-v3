"""계획 페이지 판독기(`plan.v1`) — PLAN·STATUS·CHANGELOG 직독 파서와 `/api/plan` 라우트.

커버리지: ① ID 범위 표기 전개(`STR-3~18`·`S3-a·b·c·d`·`S4`) ② 슬라이스 완료/진행 판정
③ CHANGELOG 근거 done 승계(PLAN 에서 지워진 닫힌 항목) ④ 진행률 분자·분모 ⑤ 파일 부재·표
부재·관련 ID 미발견의 정직한 ``errors`` ⑥ mtime 변경 시 TTL 무시 재파싱 ⑦ 실 PLAN.md 스모크.

라우트 계약은 `tests/unit/test_dashboard_routes.py::TestPlanPage` 가 맡는다.
"""
from __future__ import annotations

from pathlib import Path

import pytest

from stockbot.surface.dashboard.plan_reader import (
    PlanReader,
    expand_related_ids,
    parse_atlas_sections,
    parse_changelog,
    parse_plan,
    parse_status_cursor,
)

_REPO_ROOT = Path(__file__).resolve().parents[2]

_PLAN_FIXTURE = """# PLAN — 열린 작업만

## 0. 큰 그림 (테스트 고정)

모드 Shadow. 현재 커서 = `aibrain/state/STATUS.md`.

| BP | 목표 | 완성 기준 | 관련 ID |
|---|---|---|---|
| BP-1 | 전략 배선 | 미구현 0 | S3-a·b·c·d, STR-3~5 |
| BP-2 | 데이터 수집 | 결손 0 | DAT-0~2 |
| BP-3 | 닫힌 항목 승계 | 결정 종결 | OWN-4, MEA-9 |
| BP-4 | 출처 없는 칸 | prior 표 | STRATEGY §15 [U] 10건 |

## 1. 슬라이스 순서

| # | 슬라이스 | 내용 | 승인 |
|---|---|---|---|
| S1 | 문서 재편 | **완료 2026-09-14** | 승인 2026-09-14 |
| S3-a | 매매 규칙 정합 | **진행 중 2026-09-15**: STR-3 · STR-4 | 승인 2026-09-15 |
| S3-b | 서킷·안전 | STR-5 (safety-auditor 필수) | 승인 2026-09-15 |
| S3-c | 자본·일과 | STR-1 잔여 | 승인 2026-09-15 |
| S3-d | 채점·LLM | STR-17 | 승인 2026-09-15 |
| S4 | 백테스트 하네스 | 리플레이 + 홀드아웃 | S3 후 |

## 2. STR — 전략 배선

- [ ] STR-3 단타 폐기: DAY 슬리브 제거.
  - 잔여(S2-B 후): 하위 메모는 항목이 아니다.
- [x] STR-4 스타터 + 사다리 배선 완료.
- [ ] STR-5 서킷 경고화.

## 3. DAT — 데이터

- [ ] DAT-0 완결성 감사.
- [ ] DAT-1 외국인·기관 순매수 검증.
- [ ] DAT-2 섹터 RS 수치축.

## 4. MEA — 측정

- [ ] MEA-9 US 역행 강도 분포.

## 7. OWN — 대표님 결정 대기

(열린 결정 없음)
"""

_STATUS_FIXTURE = """# STATUS — 커서

## 커서

현재: **[2026-09-15 KST — S3-a 진행 중]**
가동: 러너(PID 1)·대시보드 가동.
다음: ① STR-3 ② STR-4
결정 대기: `PLAN.md` §7 없음.

## backlog 요약
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | 후보 | backlog | P2 |
"""

_CHANGELOG_FIXTURE = """# CHANGELOG — 완료·폐기 기록

## 2026-09-15 — 큰 그림 확정 · OWN-4 종결

- OWN-4(LLM 판단 계층) 종결: LLM = 해석·표시만.

## 2026-09-14 — 문서 재편

- 구 계획 141건 판정.
"""

_ATLAS_FIXTURE = """<html><body>
  <h2 id="overview">한 장으로 본 흐름</h2>
  <h2 id="funnel">D. 스캔 깔때기 — <b>11</b>단계</h2>
</body></html>
"""


@pytest.fixture
def plan_root(tmp_path: Path) -> Path:
    (tmp_path / "PLAN.md").write_text(_PLAN_FIXTURE, encoding="utf-8")
    (tmp_path / "aibrain" / "state").mkdir(parents=True)
    (tmp_path / "aibrain" / "state" / "STATUS.md").write_text(_STATUS_FIXTURE, encoding="utf-8")
    (tmp_path / "CHANGELOG.md").write_text(_CHANGELOG_FIXTURE, encoding="utf-8")
    (tmp_path / "atlas.html").write_text(_ATLAS_FIXTURE, encoding="utf-8")
    return tmp_path


@pytest.fixture
def reader(plan_root: Path) -> PlanReader:
    # learning_dir 를 tmp 루트로 고정한다 — 기본값이 저장소 DATA_LEARNING_DIR 라서, 실제
    # 완결성 리포트가 생기면 픽스처 기반 기대값에 `progress.data_gaps` 가 섞여 들어온다
    # (실측 2026-09-16: BP-2 progress 가 {done,total} 외에 data_gaps 를 달고 실패).
    return PlanReader(
        plan_root, atlas_template=plan_root / "atlas.html", learning_dir=plan_root / "data" / "learning"
    )


# ── 순수 파서 ──────────────────────────────────────────────────────────────────────
class TestIdRangeExpansion:
    """관련 ID 칸의 축약 표기를 개별 항목으로 전개한다 — 전개 실패는 진행률 분모를 조용히 줄인다."""

    @pytest.mark.parametrize(("cell", "expected"), [
        ("DAT-6·7·9", ["DAT-6", "DAT-7", "DAT-9"]),
        ("STR-3~6", ["STR-3", "STR-4", "STR-5", "STR-6"]),
        ("DAT-0~2", ["DAT-0", "DAT-1", "DAT-2"]),
        ("S3-a·b·c·d", ["S3-a", "S3-b", "S3-c", "S3-d"]),
        ("S4, MEA-10", ["S4", "MEA-10"]),
        ("OPS-9~11, LIVE-1~2", ["OPS-9", "OPS-10", "OPS-11", "LIVE-1", "LIVE-2"]),
        ("S3-a·b·c·d, STR-3~4", ["S3-a", "S3-b", "S3-c", "S3-d", "STR-3", "STR-4"]),
        ("S2-B 잔여", ["S2-B"]),
        ("STRATEGY §15 [U] 10건", []),
    ])
    def test_expansion(self, cell: str, expected: list[str]) -> None:
        assert expand_related_ids(cell) == expected

    def test_duplicates_collapse_in_first_seen_order(self) -> None:
        assert expand_related_ids("S4, MEA-10, S4") == ["S4", "MEA-10"]


class TestParsePlan:
    def test_tables_and_checkboxes(self) -> None:
        plan = parse_plan(_PLAN_FIXTURE)
        assert [bp["id"] for bp in plan["big_picture"]] == ["BP-1", "BP-2", "BP-3", "BP-4"]
        assert plan["big_picture"][0]["related_ids"][:5] == [
            "S3-a", "S3-b", "S3-c", "S3-d", "STR-3",
        ]
        assert [(s["id"], s["status"]) for s in plan["slices"]] == [
            ("S1", "done"), ("S3-a", "in_progress"), ("S3-b", "open"),
            ("S3-c", "open"), ("S3-d", "open"), ("S4", "open"),
        ]
        assert plan["slices"][0]["approval"] == "승인 2026-09-14"
        assert list(plan["open_items"]) == ["STR", "DAT", "MEA", "OWN"]
        assert [(r["id"], r["status"]) for r in plan["open_items"]["STR"]] == [
            ("STR-3", "open"), ("STR-4", "done"), ("STR-5", "open"),
        ]
        assert plan["open_items"]["OWN"] == []  # 절은 있고 열린 결정이 없다(빈 배열 ≠ 누락)

    def test_indented_sub_bullet_is_not_an_item(self) -> None:
        ids = [r["id"] for r in parse_plan(_PLAN_FIXTURE)["open_items"]["STR"]]
        assert ids == ["STR-3", "STR-4", "STR-5"]

    def test_unparseable_related_cell_is_reported(self) -> None:
        plan = parse_plan(_PLAN_FIXTURE)
        assert plan["big_picture"][3]["related_ids"] == []
        assert any("BP-4 관련 ID 파싱 0건" in e for e in plan["errors"])

    def test_missing_tables_are_errors_not_empty_success(self) -> None:
        plan = parse_plan("# PLAN\n\n본문만 있고 표가 없다.\n")
        assert plan["big_picture"] == [] and plan["slices"] == []
        joined = " ".join(plan["errors"])
        assert "§0" in joined and "§1" in joined and "체크박스" in joined


class TestParseStatusCursor:
    def test_four_cursor_lines_are_kept_as_markdown(self) -> None:
        out = parse_status_cursor(_STATUS_FIXTURE)
        assert out["cursor"]["now"] == "**[2026-09-15 KST — S3-a 진행 중]**"
        assert out["cursor"]["running"].startswith("러너(PID 1)")
        assert out["cursor"]["next"] == "① STR-3 ② STR-4"
        assert out["cursor"]["decisions"] == "`PLAN.md` §7 없음."
        assert out["errors"] == []

    def test_backlog_table_outside_cursor_section_is_ignored(self) -> None:
        assert "AB-0002" not in str(parse_status_cursor(_STATUS_FIXTURE)["cursor"])

    def test_missing_section_is_an_error(self) -> None:
        out = parse_status_cursor("# STATUS\n\n## 다른 절\n\n본문\n")
        assert all(v is None for v in out["cursor"].values())
        assert out["errors"] and "커서" in out["errors"][0]


class TestParseChangelogAndAtlas:
    def test_recent_sections(self) -> None:
        out = parse_changelog(_CHANGELOG_FIXTURE)
        assert out["recent_done"] == [
            {"date": "2026-09-15", "title": "큰 그림 확정 · OWN-4 종결"},
            {"date": "2026-09-14", "title": "문서 재편"},
        ]
        assert out["errors"] == []

    def test_limit_keeps_newest_first(self) -> None:
        out = parse_changelog(_CHANGELOG_FIXTURE, limit=1)
        assert [r["date"] for r in out["recent_done"]] == ["2026-09-15"]

    def test_atlas_h2_ids_become_anchors(self) -> None:
        out = parse_atlas_sections(_ATLAS_FIXTURE)
        assert out["atlas_sections"] == [
            {"id": "overview", "title": "한 장으로 본 흐름", "url": "/atlas#overview"},
            {"id": "funnel", "title": "D. 스캔 깔때기 — 11단계", "url": "/atlas#funnel"},
        ]

    def test_atlas_without_headings_is_an_error(self) -> None:
        out = parse_atlas_sections("<html><body><p>본문</p></body></html>")
        assert out["atlas_sections"] == [] and out["errors"]


# ── 조립 ──────────────────────────────────────────────────────────────────────────
class TestPlanReaderReport:
    def test_contract_shape(self, reader: PlanReader) -> None:
        doc = reader.report()
        assert doc["schema_version"] == "plan.v1"
        assert doc["generated_at_utc"].endswith("+00:00")
        assert set(doc["cursor"]) == {"now", "running", "next", "decisions"}
        assert doc["recent_done"][0]["date"] == "2026-09-15"
        assert doc["atlas_sections"][0]["url"] == "/atlas#overview"

    def test_progress_counts_done_related_items(self, reader: PlanReader) -> None:
        by_id = {bp["id"]: bp for bp in reader.report()["big_picture"]}
        # BP-1 = S3-a·b·c·d(완료 0) + STR-3(open)·STR-4(done)·STR-5(open) -> 1/7
        assert by_id["BP-1"]["progress"] == {"done": 1, "total": 7}
        assert by_id["BP-2"]["progress"] == {"done": 0, "total": 3}
        assert by_id["BP-4"]["progress"] == {"done": 0, "total": 0}

    def test_closed_item_is_counted_done_from_changelog(self, reader: PlanReader) -> None:
        """PLAN 에서 지워진 항목(OWN-4)은 CHANGELOG 근거로 done 으로 센다 — 미발견으로 떨구지 않는다."""
        bp3 = next(bp for bp in reader.report()["big_picture"] if bp["id"] == "BP-3")
        own = next(row for row in bp3["items"] if row["id"] == "OWN-4")
        assert own["status"] == "done" and own["section"] == "CHANGELOG"
        assert "OWN-4" in own["title"]
        assert bp3["progress"] == {"done": 1, "total": 2}  # MEA-9 는 열린 항목

    def test_related_id_absent_everywhere_is_reported_and_excluded(self, plan_root: Path) -> None:
        text = (plan_root / "PLAN.md").read_text(encoding="utf-8")
        (plan_root / "PLAN.md").write_text(
            text.replace("| OWN-4, MEA-9 |", "| OWN-4, MEA-9, STR-99 |"), encoding="utf-8"
        )
        reader = PlanReader(plan_root, atlas_template=plan_root / "atlas.html")
        doc = reader.report()
        bp3 = next(bp for bp in doc["big_picture"] if bp["id"] == "BP-3")
        assert bp3["missing_ids"] == ["STR-99"]
        assert bp3["progress"]["total"] == 2
        assert any("STR-99" in e for e in doc["errors"])

    def test_totals_count_only_open_checkboxes(self, reader: PlanReader) -> None:
        doc = reader.report()
        assert doc["totals"] == {"open": 6, "done_recent": 2}  # STR-4 는 [x] 라 제외

    def test_missing_files_are_errors(self, tmp_path: Path) -> None:
        doc = PlanReader(tmp_path, atlas_template=tmp_path / "nope.html").report()
        joined = " ".join(doc["errors"])
        for label in ("PLAN.md 없음", "aibrain/state/STATUS.md 없음", "CHANGELOG.md 없음",
                      "atlas.html 없음"):
            assert label in joined, label
        assert doc["big_picture"] == [] and doc["open_items"] == {}
        assert doc["totals"] == {"open": 0, "done_recent": 0}

    def test_mtime_change_bypasses_the_ttl(self, plan_root: Path) -> None:
        reader = PlanReader(plan_root, atlas_template=plan_root / "atlas.html", ttl_seconds=3600.0)
        first = reader.report()
        assert first["totals"]["open"] == 6
        plan_file = plan_root / "PLAN.md"
        plan_file.write_text(
            plan_file.read_text(encoding="utf-8") + "- [ ] DAT-3 새 열린 항목.\n", encoding="utf-8"
        )
        assert reader.report()["totals"]["open"] == 7

    def test_unchanged_files_reuse_the_cached_object(self, reader: PlanReader) -> None:
        assert reader.report() is reader.report()


# ── 실 문서 스모크 ────────────────────────────────────────────────────────────────
class TestRealRepositoryDocuments:
    """실 PLAN.md·STATUS.md·CHANGELOG.md·atlas.html 을 그대로 판독한다(형상 드리프트 잠금)."""

    @pytest.fixture(scope="class")
    @staticmethod
    def doc() -> dict:
        return PlanReader(_REPO_ROOT).report()

    def test_big_picture_rows(self, doc: dict) -> None:
        assert [bp["id"] for bp in doc["big_picture"]] == [f"BP-{n}" for n in range(1, 11)]
        assert all(bp["goal"] and bp["done_when"] for bp in doc["big_picture"])

    def test_slices_and_open_items(self, doc: dict) -> None:
        assert len(doc["slices"]) >= 7
        assert {s["status"] for s in doc["slices"]} <= {"done", "in_progress", "open"}
        # 슬라이스 사이(하나 완료·다음 미착수)에는 in_progress 가 0 일 수 있다 — 존재를 강제하지 않는다.
        assert any(s["status"] == "done" for s in doc["slices"])
        assert any(s["status"] == "open" for s in doc["slices"])
        for section in ("STR", "DAT", "MEA", "OPS", "LIVE"):
            assert doc["open_items"][section], section
        assert doc["totals"]["open"] > 0

    def test_cursor_and_recent_done(self, doc: dict) -> None:
        assert doc["cursor"]["now"] and doc["cursor"]["next"]
        assert len(doc["recent_done"]) == 5
        assert all(r["date"] and r["title"] for r in doc["recent_done"])

    def test_atlas_sections_and_commit(self, doc: dict) -> None:
        ids = [s["id"] for s in doc["atlas_sections"]]
        assert len(ids) == len(set(ids)) and len(ids) > 20
        for anchor in ("pipeline", "funnel", "goal"):
            assert anchor in ids, anchor
        assert doc["source_commit"] and len(doc["source_commit"]) >= 7

    def test_only_known_parse_gaps_remain(self, doc: dict) -> None:
        """실 문서는 판독 오류 0 이어야 한다(BP 표의 관련 ID 는 전부 PLAN ID).

        파일 부재·표 부재·ID 미발견·관련 ID 파싱 0건이 하나라도 생기면 즉시 red — 그것들은 화면이
        계획을 조용히 빼먹는 경로다.
        """
        assert doc["errors"] == [], doc["errors"]


class TestPlanTopics:
    """`plan/<주제>.md` 병합 — 세부 열린 항목이 주제 문서에 있어도 계획 페이지가 같은 계층으로 읽는다."""

    def test_topic_items_merge_and_resolve_big_picture(self, plan_root: Path) -> None:
        from stockbot.surface.dashboard.plan_reader import merge_plan_topics, parse_plan

        topic = "\n".join([
            "# plan/STR",
            "",
            "## 2. STR — 배선",
            "",
            "- [ ] STR-90 `[100·C]` 주제 문서 항목",
            "  - 40 D: 단계 세부",
            "",
        ])
        plan = parse_plan((plan_root / "PLAN.md").read_text(encoding="utf-8"))
        merged = merge_plan_topics(plan, [("plan/STR.md", topic)])
        rows = {row["id"]: row for row in merged["open_items"]["STR"]}
        assert "STR-90" in rows
        assert rows["STR-90"]["source"] == "plan/STR.md"
        assert rows["STR-90"]["substeps"] == ["40 D: 단계 세부"]
        assert not [e for e in merged["errors"] if "체크박스 항목 0건" in e]

    def test_duplicate_id_across_documents_is_an_error(self, plan_root: Path) -> None:
        from stockbot.surface.dashboard.plan_reader import merge_plan_topics, parse_plan

        plan = parse_plan((plan_root / "PLAN.md").read_text(encoding="utf-8"))
        first_id = next(iter(plan["open_items"].values()))[0]["id"]
        dup = "\n".join(["## 2. STR — x", "", f"- [ ] {first_id} 중복", ""])
        merged = merge_plan_topics(plan, [("plan/DUP.md", dup)])
        assert any("중복 ID" in e for e in merged["errors"])

    def test_reader_reads_topic_directory(self, plan_root: Path) -> None:
        (plan_root / "plan").mkdir()
        (plan_root / "plan" / "DAT.md").write_text(
            "\n".join(["## 3. DAT — 데이터", "", "- [ ] DAT-77 `[R]` 주제 문서 데이터 항목", ""]),
            encoding="utf-8",
        )
        doc = PlanReader(plan_root, atlas_template=plan_root / "atlas.html").report()
        ids = {row["id"] for rows in doc["open_items"].values() for row in rows}
        assert "DAT-77" in ids
