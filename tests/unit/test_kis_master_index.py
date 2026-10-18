"""KOSPI200 · KOSDAQ150 구성종목 — KIS 종목 마스터 지수 표지 파싱 · 스냅샷 간선 · 수집 job · PIT 읽기 · 분석 커버리지.

마스터는 테스트 안에서 바이트 그대로 만든다(머리 = 단축코드 9 · 표준코드 12 · cp949 이름, 꼬리 = KOSPI 227 · KOSDAQ 221 바이트,
표지는 공식 파서 칸 폭으로 계산한 오프셋). 네트워크 없음(HTTP 는 ``httpx.MockTransport``), lake 는 테스트 임시 폴더 — 실
``data/`` 에 쓰지 않는다. 이 fixture 는 파싱 기계를 확인할 뿐 실제 마스터의 오프셋을 증명하지 않는다 — 그건 첫 dry-run 의 건수가 한다.
"""

from __future__ import annotations

import hashlib
import io
import itertools
import json
import zipfile
from datetime import UTC, date, datetime
from pathlib import Path

import httpx
import pytest
import stockcore
from stockbot_io import kr_index_membership as reader
from stockbot_io.jobs import collect_kr_index_membership as job
from stockbot_io.jobs._open_commit import split_lineage
from stockbot_io.providers.kr import kis_master_index as km
from stockbot_io.providers.public_http import Fetched

KOSPI_TAIL, KOSDAQ_TAIL = 227, 221
SMALL_BOUNDS = {"KOSPI200": (2, 2), "KOSDAQ150": (2, 2)}


def _record(code: str, name: str, tail_len: int, flags: dict[int, str], group: str = "ST") -> bytes:
    head = (
        code.encode("ascii").ljust(9, b" ")
        + f"KR7{code}00".encode("ascii").ljust(12, b"0")
        + name.encode("cp949")
    )
    tail = bytearray(b"0" * tail_len)
    tail[0:2] = group.encode("ascii")
    for offset, value in flags.items():
        tail[offset : offset + 1] = value.encode("ascii")
    return head + bytes(tail)


def _kospi(rows=None) -> bytes:
    off = km.INDEXES["KOSPI200"].offset
    rows = rows or [
        ("005930", "삼성전자", "A", "ST"),
        ("000660", "SK하이닉스", "A", "ST"),
        ("005380", "현대차", "0", "ST"),
        ("069500", "KODEX 200", "1", "EF"),  # 주식이 아닌 행의 표지 — 넣지 않고 센다
    ]
    return b"\n".join(_record(c, n, KOSPI_TAIL, {off: f}, g) for c, n, f, g in rows) + b"\n"


def _kosdaq(rows=None) -> bytes:
    off = km.INDEXES["KOSDAQ150"].offset
    rows = rows or [
        ("247540", "에코프로비엠", "Y", "ST"),
        ("196170", "알테오젠", "Y", "ST"),
        ("035900", "JYP Ent.", "N", "ST"),
        ("293490", "카카오게임즈", " ", "ST"),
    ]
    return b"\n".join(_record(c, n, KOSDAQ_TAIL, {off: f}, g) for c, n, f, g in rows) + b"\n"


def _zip(name: str, raw: bytes) -> bytes:
    """고정 시각의 zip — 같은 내용이면 같은 바이트(같은 sha)."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as archive:
        archive.writestr(zipfile.ZipInfo(name, date_time=(2026, 10, 19, 0, 0, 0)), raw)
    return buf.getvalue()


def _fetched(body: bytes, at: int) -> Fetched:
    return Fetched(
        url_label="x", status=200, received_ns=at, sha256=hashlib.sha256(body).hexdigest(), size=len(body),
        last_modified_ns=None, headers={}, body=body,
    )  # fmt: skip


def _ns(*args: int) -> int:
    """KST 벽시계 → ns."""
    return int((datetime(*args, tzinfo=km.KST)).timestamp()) * 1_000_000_000


def _snapshot(
    at: int, kospi: bytes | None = None, kosdaq: bytes | None = None
) -> km.MembershipSnapshot:
    return km.build_snapshot({
        "KOSPI": _fetched(_zip("kospi_code.mst", kospi or _kospi()), at - 1_000_000_000),
        "KOSDAQ": _fetched(_zip("kosdaq_code.mst", kosdaq or _kosdaq()), at),
    })  # fmt: skip


@pytest.fixture(autouse=True)
def small_bounds(monkeypatch):
    monkeypatch.setattr(km, "COUNT_BOUNDS", SMALL_BOUNDS)


# ── 파싱 ────────────────────────────────────────────────────────────────


def test_offsets_follow_the_official_layout() -> None:
    # 공식 파서 칸 폭: KOSPI 그룹2·시총1·대4·중4·소4·제조업·저유동성·지배구조 → KOSPI200섹터업종 = 18,
    # KOSDAQ 그룹2·시총1·대4·중4·소4 + 1바이트 표지 20개(벤처 … 운송) → KOSDAQ150지수여부 = 35.
    assert km.INDEXES["KOSPI200"].offset == 18
    assert km.INDEXES["KOSDAQ150"].offset == 35


def test_parse_byte_exact_masters() -> None:
    k200 = km.parse_index_flags(_kospi(), km.INDEXES["KOSPI200"])
    assert [(m.code, m.name, m.flag) for m in k200.members] == [
        ("005930", "삼성전자", "A"),
        ("000660", "SK하이닉스", "A"),
    ]
    assert k200.non_stock_flagged == 1
    q150 = km.parse_index_flags(_kosdaq(), km.INDEXES["KOSDAQ150"])
    assert [(m.code, m.name) for m in q150.members] == [
        ("247540", "에코프로비엠"),
        ("196170", "알테오젠"),
    ]
    assert q150.non_stock_flagged == 0


@pytest.mark.parametrize(
    ("label", "raw", "cause"),
    [
        ("KOSPI200", b"005930   short\n", "MASTER_TAIL_UNPARSED"),
        ("KOSPI200", _kospi([("005930", "삼성전자", "Y", "ST"), ("000660", "SK하이닉스", "A", "ST")]), "INDEX_FLAG_UNEXPECTED"),
        ("KOSDAQ150", _kosdaq([("247540", "에코프로비엠", "1", "ST"), ("196170", "알테오젠", "Y", "ST")]), "INDEX_FLAG_UNEXPECTED"),
        ("KOSPI200", _kospi([("005930", "삼성전자", "A", "ST"), ("000660", "SK하이닉스", "0", "ST")]), "INDEX_COUNT_IMPLAUSIBLE"),
        ("KOSPI200", _kospi([("069500", "KODEX 200", "1", "EF")]), "MASTER_TAIL_UNPARSED"),
        ("KOSPI200", _kospi([("05930", "삼성전자", "A", "ST"), ("000660", "SK하이닉스", "A", "ST")]), "MASTER_TAIL_UNPARSED"),
        ("KOSPI200", _kospi([("005930", "", "A", "ST"), ("000660", "SK하이닉스", "A", "ST")]), "MEMBER_NAME_EMPTY"),
    ],
)  # fmt: skip
def test_parse_refuses_with_a_cause(label: str, raw: bytes, cause: str) -> None:
    with pytest.raises(km.KisMasterIndexError) as caught:
        km.parse_index_flags(raw, km.INDEXES[label])
    assert caught.value.cause == cause


def test_unreadable_zip_refuses() -> None:
    with pytest.raises(km.KisMasterIndexError) as caught:
        km.build_snapshot(
            {"KOSPI": _fetched(b"<html>", 1), "KOSDAQ": _fetched(_zip("k.mst", _kosdaq()), 2)}
        )
    assert caught.value.cause == "MASTER_ZIP_UNREADABLE"


# ── 스냅샷 → 간선 ───────────────────────────────────────────────────────


def test_snapshot_edges_share_one_receipt() -> None:
    at = _ns(2026, 10, 19, 18, 30)
    snapshot = _snapshot(at)
    assert snapshot.as_of == date(2026, 10, 19) and snapshot.received_ns == at
    assert snapshot.masters["KOSPI"].received_ns == at - 1_000_000_000
    assert snapshot.masters["KOSDAQ"].mst_size == len(_kosdaq())
    rows = km.edge_rows(snapshot, {"005930": "KR-000000335"})
    assert len(rows) == 4
    assert {r["ingested_at_ns"] for r in rows} == {at} and {r["available_at_ns"] for r in rows} == {
        at
    }
    first = rows[0]
    assert first["source_id"] == "kis_master_index"
    assert first["source_edge_id"] == "KOSPI200:2026-10-19:005930"
    assert (
        first["source_relation_kind"] == "INDEX_CONSTITUENT" and first["relation_kind"] == "OTHER"
    )
    assert (first["src_node"], first["dst_node"]) == ("kis_master_index:KOSPI200", "krx:005930")
    assert first["period"] == "2026-10-19" and first["dst_instrument_id"] == "KR-000000335"
    assert rows[1]["dst_instrument_id"] is None
    master = snapshot.masters["KOSPI"]
    assert (
        first["_rev"]
        == f"kis_master_index:KOSPI:2026-10-19:sha256={master.sha256}:bytes={master.size}"
    )
    attrs = json.loads(first["attrs_json"])
    assert attrs == {
        "index": "KOSPI200",
        "code": "005930",
        "name": "삼성전자",
        "flag": "A",
        "as_of": "2026-10-19",
        "master_sha256": master.sha256,
        "source_url": km.MASTER_URLS["KOSPI"],
        "snapshot_sha256": snapshot.sha256,
    }
    assert (
        stockcore.relations_partition(km.SOURCE_ID, "2026-10-19")
        == "source=kis_master_index/period=2026"
    )


# ── PIT 읽기 ────────────────────────────────────────────────────────────

needs_lake = pytest.mark.skipif(
    not hasattr(stockcore, "lake_commit_rows"),
    reason="stockcore without lake_commit_rows (an older wheel)",
)


def _commit(root: Path, snapshot: km.MembershipSnapshot) -> None:
    """수집기의 병합 규칙(같은 간선 · 다른 내용 = 다음 revision)으로 다음 generation — job 의 Rust 병합 경로 없이 읽기만 시험."""
    from stockbot_io.normalize.relations import merge_relations

    rows, lineage = split_lineage(km.edge_rows(snapshot))
    partition = reader.partition_of(snapshot.as_of)
    current = stockcore.lake_current_generation(str(root), "relations", partition)
    existing, held = [], []
    if current is not None:
        read = stockcore.lake_read_rows(str(root), "relations", partition)
        existing, held = read["rows"], list(read["source_revisions"])
    merged = merge_relations(existing, rows)
    stockcore.lake_commit_rows(
        str(root), "relations", partition, merged.snapshot, writer_id="test",
        source_revisions=sorted(set(held) | lineage), expected_prev=current or 0,
    )  # fmt: skip


@needs_lake
def test_reader_takes_the_newest_snapshot_at_the_decision_time(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    day1, day2 = _ns(2026, 10, 19, 18, 30), _ns(2026, 10, 20, 18, 30)
    _commit(root, _snapshot(day1))
    changed = _kosdaq(
        [
            ("247540", "에코프로비엠", "Y", "ST"),
            ("196170", "알테오젠", "N", "ST"),
            ("035900", "JYP Ent.", "Y", "ST"),
        ]
    )
    second = _snapshot(day2, kosdaq=changed)
    _commit(root, second)

    with pytest.raises(reader.IndexMembershipError) as caught:
        reader.load_index_membership(root, day1 - 1)
    assert caught.value.cause == "NO_SNAPSHOT"

    between = reader.load_index_membership(root, day1 + 3_600 * 1_000_000_000)
    assert between.as_of == date(2026, 10, 19) and between.received_ns == day1
    assert [m.code for m in between.of("KOSDAQ150")] == ["196170", "247540"]
    assert [m.code for m in between.of("KOSPI200")] == ["000660", "005930"]
    assert (
        between.describe() == "KIS 종목마스터 지수 표지 2026-10-19 스냅샷(KOSPI200 2 · KOSDAQ150 2)"
    )

    after = reader.load_index_membership(root, day2)
    assert after.as_of == date(2026, 10, 20) and after.snapshot_sha256 == second.sha256
    assert [m.code for m in after.of("KOSDAQ150")] == ["035900", "247540"]
    assert all(rev.split(":")[2] == "2026-10-20" for rev in after.source_revisions)

    # 1월 초의 판정은 전 해 파티션의 마지막 스냅샷을 쓴다.
    january = reader.load_index_membership(root, _ns(2027, 1, 2, 9, 0))
    assert january.as_of == date(2026, 10, 20)


@needs_lake
def test_same_day_changed_bytes_supersede_and_a_flip_back_reads_whole(tmp_path: Path) -> None:
    """같은 날 바이트가 A → B → A 로 바뀌면 그날 간선 전부가 새 revision 이 되고, B 에서 빠졌다 돌아온 종목도 A 목록에 있다."""
    root = tmp_path / "lake" / "canonical"
    t1, t2, t3 = (_ns(2026, 10, 19, 18, 30 + i) for i in range(3))
    dropped = _kospi(
        [
            ("005930", "삼성전자", "A", "ST"),
            ("000660", "SK하이닉스", "0", "ST"),
            ("005380", "현대차", "1", "ST"),
        ]
    )
    _commit(root, _snapshot(t1))
    _commit(root, _snapshot(t2, kospi=dropped))
    assert [m.code for m in reader.load_index_membership(root, t2).of("KOSPI200")] == [
        "005380",
        "005930",
    ]
    _commit(root, _snapshot(t3))
    back = reader.load_index_membership(root, t3)
    assert [m.code for m in back.of("KOSPI200")] == ["000660", "005930"]
    assert back.snapshot_sha256 == _snapshot(t3).sha256


@needs_lake
def test_reader_refuses_without_a_snapshot(tmp_path: Path) -> None:
    with pytest.raises(reader.IndexMembershipError) as caught:
        reader.load_index_membership(tmp_path / "lake" / "canonical", _ns(2026, 10, 19, 20, 0))
    assert caught.value.cause == "NO_SNAPSHOT"


# ── 분석 커버리지 ───────────────────────────────────────────────────────


@needs_lake
def test_coverage_set_reads_the_snapshot_at_the_decision_time(tmp_path: Path) -> None:
    from stockbot.analysis.analysis_refresh_universe import kr_index_constituents

    root = tmp_path / "lake" / "canonical"
    with pytest.raises(reader.IndexMembershipError, match="NO_SNAPSHOT"):
        kr_index_constituents(root, now=datetime(2026, 10, 19, 12, tzinfo=UTC))
    _commit(root, _snapshot(_ns(2026, 10, 19, 18, 30)))
    codes, label = kr_index_constituents(root, now=datetime(2026, 10, 19, 12, tzinfo=UTC))
    assert codes == ["000660", "005930", "196170", "247540"]
    assert (
        label
        == "KOSPI200+KOSDAQ150 구성종목 4 — KIS 종목마스터 지수 표지 2026-10-19 스냅샷(KOSPI200 2 · KOSDAQ150 2)"
    )


# ── 수집 job ────────────────────────────────────────────────────────────

CLOCK = itertools.count(_ns(2026, 10, 19, 18, 30), 1_000_000_000)


def _run(root: Path, *extra: str, kospi: bytes | None = None) -> int:
    bodies = {
        "/common/master/kospi_code.mst.zip": _zip("kospi_code.mst", kospi or _kospi()),
        "/common/master/kosdaq_code.mst.zip": _zip("kosdaq_code.mst", _kosdaq()),
    }

    def handle(request: httpx.Request) -> httpx.Response:
        body = bodies.get(request.url.path)
        return httpx.Response(200, content=body) if body is not None else httpx.Response(404)

    client = httpx.Client(transport=httpx.MockTransport(handle))
    return job.main(
        ["--canonical-root", str(root), "--no-gc", *extra],
        client=client,
        now_ns=lambda: next(CLOCK),
        sleep=lambda _s: None,
    )


def test_job_layout_failure_writes_nothing(tmp_path: Path, capsys) -> None:
    root = tmp_path / "lake" / "canonical"
    bad = _kospi([("005930", "삼성전자", "Y", "ST"), ("000660", "SK하이닉스", "A", "ST")])
    assert _run(root, "--commit", kospi=bad) == job.EXIT_PROVIDER
    assert "INDEX_FLAG_UNEXPECTED" in capsys.readouterr().err
    assert (
        stockcore.lake_current_generation(
            str(root), "relations", "source=kis_master_index/period=2026"
        )
        is None
    )


@pytest.mark.skipif(
    not hasattr(stockcore, "rows_snapshot_commit"),
    reason="stockcore without rows_snapshot_commit (an older wheel)",
)
def test_job_commit_then_same_bytes_is_noop(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    partition = "source=kis_master_index/period=2026"
    assert _run(root, "--commit") == 0
    first = stockcore.lake_current_generation(str(root), "relations", partition)
    assert first is not None
    assert _run(root, "--commit") == 0  # 같은 날 같은 바이트 = 간선 전부 재관측, 새 세대 없음
    assert stockcore.lake_current_generation(str(root), "relations", partition) == first
    stored = reader.load_index_membership(root, next(CLOCK))
    assert len(stored) == 4 and stored.as_of == date(2026, 10, 19)
