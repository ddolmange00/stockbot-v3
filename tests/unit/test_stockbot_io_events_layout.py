"""DAT-24c events 원천 계열 배치(``market/source/period``) — 옛 배치 이관 도구와 쓰기·읽기 job 의 이관 대기 멈춤.

옛 배치 lake 는 DAT-24c 이전 stockcore 로만 만들 수 있어(지금 바이너리는 그 파티션 커밋을 거부한다) 커밋된 fixture
(``tests/fixtures/events_legacy_layout``, 만든 방법 = 그 폴더의 ``make_fixture.py``)를 임시 폴더로 복사해 쓴다. 실 ``data/``
에 쓰지 않는다. 보는 것: 모든 행이 바뀌지 않고 옮겨진다(해를 넘는 정정의 ``supersedes`` 포함) · 옛 파티션의 모든 generation 이
그대로다 · dry-run 은 아무것도 쓰지 않는다 · 재실행 = 할 일 없음 · 옛 파티션이 다시 커지면 늘어난 만큼만 · 충돌은 기록하지
않는다 · 이관 전에는 events 를 쓰는·읽는 job 이 원천을 부르기 전에 멈춘다.
"""

from __future__ import annotations

import json
import shutil
from pathlib import Path
from typing import Any

import httpx
import pytest
import stockcore
from stockbot_io import events_layout
from stockbot_io.jobs import commit_corporate_actions as ca_job
from stockbot_io.jobs import ingest_kr_events
from stockbot_io.jobs import migrate_events_layout as migrate
from stockbot_io.normalize.events import canonical_json

from ._open_data_harness import Router, run
from ._open_data_harness import resolver as resolver

FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "events_legacy_layout" / "lake"
LEGACY = {
    "market=GLOBAL/period=2026": 1,
    "market=KR/period=2026": 1,
    "market=US/period=2025": 1,
    "market=US/period=2026": 1,
}
TARGETS = [
    "market=GLOBAL/source=luxalgo_mt_fed_communication/period=2026",
    "market=KR/source=dart_ds005/period=2026",
    "market=KR/source=kis_vi/period=2026",
    "market=US/source=alpha_vantage/period=2026",
    "market=US/source=luxalgo_mt_insider_transaction/period=2026",
    "market=US/source=massive_ca/period=2025",
    "market=US/source=massive_ca/period=2026",
]
RUN = 1_791_100_000 * 1_000_000_000


@pytest.fixture
def lake(tmp_path: Path) -> Path:
    shutil.copytree(FIXTURE, tmp_path / "lake")
    return tmp_path / "lake" / "canonical"


def all_rows(root: Path, partitions) -> list[dict[str, Any]]:
    out = [
        row for p in partitions for row in stockcore.lake_read_rows(str(root), "events", p)["rows"]
    ]
    return sorted(out, key=lambda r: r["event_id"])


def current_files(root: Path) -> dict[str, bytes]:
    base = root / "events"
    return {
        str(p.relative_to(base)): p.read_bytes()
        for legacy in LEGACY
        for p in (base / legacy).rglob("*")
        if p.is_file()
    }


def test_migration_moves_every_row_and_keeps_every_legacy_generation(lake, capsys):
    before_rows = all_rows(lake, LEGACY)
    before_files = current_files(lake)
    assert events_layout.legacy_partitions(lake) == LEGACY
    assert events_layout.committed_partitions(lake) == []

    # dry-run: 아무것도 쓰지 않는다(새 파티션·기록·job manifest 없음).
    assert migrate.main(["--lake-root", str(lake), "--dry-run"], now_ns=lambda: RUN) == 0
    assert events_layout.committed_partitions(lake) == []
    assert not events_layout.record_path(lake).exists()
    assert not (lake.parent / "jobs").exists()
    capsys.readouterr()

    assert migrate.main(["--lake-root", str(lake), "--commit"], now_ns=lambda: RUN) == 0
    assert events_layout.committed_partitions(lake) == TARGETS
    assert (
        all_rows(lake, TARGETS) == before_rows
    )  # event_id·revision·supersedes·payload·가용 시각 그대로
    corrected = next(r for r in all_rows(lake, ["market=US/source=massive_ca/period=2026"]))
    assert corrected["revision"] == 1 and corrected["supersedes"].endswith(
        ":0"
    )  # 2025 행을 가리킨 채로
    # 세대 보존: 옛 파티션의 CURRENT·manifest·parquet 바이트가 그대로.
    assert current_files(lake) == before_files
    assert events_layout.legacy_partitions(lake) == LEGACY
    lineage = stockcore.lake_generation_lineage(str(lake), "events", TARGETS[1])["source_revisions"]
    assert lineage == ["events_layout_migration:v1:market=KR/period=2026@gen1"]
    record = json.loads(events_layout.record_path(lake).read_text(encoding="utf-8"))
    assert record["schema"] == "events_layout_migration.v1"
    assert {k: v["generation"] for k, v in record["legacy"].items()} == LEGACY
    assert record["legacy"]["market=US/period=2026"]["targets"] == {
        "market=US/source=alpha_vantage/period=2026": 1,
        "market=US/source=luxalgo_mt_insider_transaction/period=2026": 1,
        "market=US/source=massive_ca/period=2026": 1,
    }
    events_layout.require_migrated(lake)  # 멈추지 않는다
    manifests = [
        json.loads(p.read_text(encoding="utf-8")) for p in (lake.parent / "jobs").glob("*.json")
    ]
    assert sorted(m["partition"] for m in manifests) == TARGETS

    # 재실행 = 할 일 없음(새 generation 없음).
    capsys.readouterr()
    assert migrate.main(["--lake-root", str(lake), "--commit"], now_ns=lambda: RUN + 1) == 0
    assert "이미 이관됨" in capsys.readouterr().out
    assert all(stockcore.lake_current_generation(str(lake), "events", p) == 1 for p in TARGETS)


def test_a_legacy_generation_not_in_the_record_is_migrated_again_incrementally(lake, capsys):
    assert migrate.main(["--lake-root", str(lake), "--commit"], now_ns=lambda: RUN) == 0
    # 옛 코드가 옛 파티션에 한 번 더 썼다(= 기록과 다른 generation) — 같은 상태를 기록을 되돌려 만든다.
    doc = events_layout.read_record(lake)
    doc["legacy"]["market=KR/period=2026"]["generation"] = 0
    events_layout.write_record(lake, doc)
    with pytest.raises(events_layout.LayoutPending, match="market=KR/period=2026 gen 1"):
        events_layout.require_migrated(lake)
    capsys.readouterr()
    assert migrate.main(["--lake-root", str(lake), "--commit"], now_ns=lambda: RUN + 1) == 0
    out = capsys.readouterr().out
    assert "market=KR/period=2026 gen 1: 행 2 → 파티션 2 기록" in out
    # 행이 이미 같은 내용으로 있으니 새 generation 없이 기록만.
    assert (
        stockcore.lake_current_generation(
            str(lake), "events", "market=KR/source=dart_ds005/period=2026"
        )
        == 1
    )
    events_layout.require_migrated(lake)


def test_a_conflicting_row_is_reported_and_its_legacy_partition_not_recorded(lake, capsys):
    (dart,) = [
        r
        for r in stockcore.lake_read_rows(str(lake), "events", "market=KR/period=2026")["rows"]
        if r["source_id"] == "dart_ds005"
    ]
    payload = canonical_json({"report_nm": "다른 내용"})
    import hashlib

    forged = {
        **dart,
        "payload_json": payload,
        "payload_sha256": hashlib.sha256(payload.encode()).hexdigest(),
    }
    stockcore.lake_commit_rows(
        str(lake), "events", "market=KR/source=dart_ds005/period=2026", [forged],
        writer_id="test", source_revisions=["test"], expected_prev=0,
    )  # fmt: skip
    assert (
        migrate.main(["--lake-root", str(lake), "--commit"], now_ns=lambda: RUN)
        == migrate.EXIT_CONFLICT
    )
    assert "다른 내용으로 있다" in capsys.readouterr().err
    pending = events_layout.pending_legacy(lake)
    assert list(pending) == ["market=KR/period=2026"]  # 다른 옛 파티션은 기록됐다


def test_events_jobs_stop_before_any_call_until_the_layout_is_migrated(
    lake, tmp_path, resolver, capsys
):
    # 열린 원천(luxalgo_mt) — HTTP 를 한 번도 부르지 않고 lake 실패(3).
    router = Router({})
    assert run(tmp_path, router, "--source", "luxalgo_mt", now=RUN) == 3
    assert router.calls == []
    assert "이관 필요" in capsys.readouterr().err
    # DART 수집기 — 키를 쓰기 전에 멈춘다.
    called: list = []

    def transport(request: httpx.Request) -> httpx.Response:
        called.append(request)
        return httpx.Response(500)

    code = ingest_kr_events.main(
        ["--provider", "dart_ds005", "--lake-root", str(lake), "--symbol-master", "master", "--dry-run"],
        client=httpx.Client(transport=httpx.MockTransport(transport)),
        environ={"DART_API_KEY": "k"},
    )  # fmt: skip
    assert code == ingest_kr_events.EXIT_LAKE and called == []
    # 원장 커밋 job(읽기) — 새 배치만 읽으면 옛 사건을 놓친다.
    assert (
        ca_job.main(["--market", "KR", "--lake-root", str(lake), "--dry-run"], now_ns=lambda: RUN)
        == 3
    )
    capsys.readouterr()

    assert migrate.main(["--lake-root", str(lake), "--commit"], now_ns=lambda: RUN) == 0
    assert (
        ca_job.main(["--market", "KR", "--lake-root", str(lake), "--dry-run"], now_ns=lambda: RUN)
        == 0
    )
    manifest = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    # 기업행위 원천 계열만 연다(kis_vi 파티션은 읽지 않는다).
    read = [r for r in manifest["source_revisions"] if r.startswith("events:")]
    assert read == ["events:market=KR/source=dart_ds005/period=2026:gen1"]


@pytest.mark.parametrize(
    ("payload", "expected"),
    [
        # Python's json.dumps writes 3.125e-05; serde_json (the lake's check) writes the decimal.
        ({"splitFactor": 0.00003125, "date": "2026-07-17"}, '{"date":"2026-07-17","splitFactor":0.00003125}'),
        ({"x": 1e-07}, '{"x":1e-7}'),
        ({"x": 1e16}, '{"x":1e+16}'),
        ({"b": 2, "a": [1.5, "가"], "c": None}, '{"a":[1.5,"가"],"b":2,"c":null}'),
    ],
)
def test_canonical_json_is_the_lakes_own_reserialization(payload: dict[str, Any], expected: str) -> None:
    from stockbot_io.normalize.events import canonical_json

    text = canonical_json(payload)
    assert text == expected
    # The lake's check: re-serializing the parsed content gives the same text.
    assert stockcore.canonical_json(text) == text
