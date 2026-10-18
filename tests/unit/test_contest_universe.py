"""대회 유니버스(U8) — 저장된 목록의 읽기 API :func:`load_contest_universe`.

목록의 수집기(KRX 지수 홈페이지 구성종목)는 2026-10-18 약관으로 지웠다 — 여기는 저장된 간선을 읽는 규칙만 시험한다. 간선은
그 수집기가 쓰던 모양 그대로 테스트 안에서 만들어 ``stockcore.lake_commit_rows`` 로 테스트 임시 lake 에 커밋한다(실 ``data/`` 에
쓰지 않는다). 건수는 작은 시험용 대회 정의(지수마다 2)로 본다 — 실제 정의(201 · 150)는 상수만 확인한다.
"""

from __future__ import annotations

import hashlib
from datetime import date
from pathlib import Path

import pytest
import stockcore
from stockbot_io.contest_universe import (
    HANTOO_MTB_2026,
    INDEX_NODES,
    SOURCE_ID,
    ContestDefinition,
    ContestUniverseError,
    load_contest_universe,
    partition_of,
)
from stockbot_io.normalize.relations import merge_relations, relation_row

if not hasattr(stockcore, "lake_commit_rows") or not hasattr(stockcore, "relations_partition"):
    pytest.skip(
        "stockcore without the relations.v1 lake bindings (an older wheel)", allow_module_level=True
    )

TINY = ContestDefinition(
    contest_id="tiny", base_date=date(2026, 9, 21), expected={"KOSPI200": 2, "KOSDAQ150": 2}
)
PERIOD = TINY.period
URL = "https://index.krx.co.kr/contents/IDX/99/IDX99000001.jspx?schdate=20260921"
AT = 1_791_000_000_000_000_000


def _sha(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def _edges(label: str, members: dict[str, str], sha: str, at: int, ids=None) -> list[dict]:
    ids = ids or {}
    return [
        relation_row(
            source_id=SOURCE_ID,
            source_edge_id=f"{label}:{PERIOD}:{code}",
            relation_kind="OTHER",
            source_relation_kind="INDEX_CONSTITUENT",
            src_node=INDEX_NODES[label],
            dst_node=f"krx:{code}",
            dst_instrument_id=ids.get(code),
            period=PERIOD,
            attrs={
                "index": label,
                "code": code,
                "name": name,
                "base_date": PERIOD,
                "source_url": URL,
                "response_sha256": sha,
            },
            ingested_at_ns=at,
            available_at_ns=at,
        )
        for code, name in members.items()
    ]


def _commit(root: Path, rows: list[dict], revisions: list[str]) -> int:
    """수집기가 하던 병합(같은 간선 · 다른 내용 = 다음 revision) → 다음 generation."""
    partition = partition_of(TINY)
    current = stockcore.lake_current_generation(str(root), "relations", partition)
    existing, held = [], []
    if current is not None:
        read = stockcore.lake_read_rows(str(root), "relations", partition)
        existing, held = read["rows"], list(read["source_revisions"])
    merged = merge_relations(existing, rows)
    result = stockcore.lake_commit_rows(
        str(root), "relations", partition, merged.snapshot, writer_id="test",
        source_revisions=sorted(set(held) | set(revisions)), expected_prev=current or 0,
    )  # fmt: skip
    return int(result["generation"])


K200 = {"005930": "삼성전자", "0220W0": "한화머시너리앤서비스홀딩스"}
Q150 = {"247540": "에코프로비엠", "196170": "알테오젠"}
SHA_K, SHA_Q = _sha("k200"), _sha("q150")


def _first(root: Path) -> None:
    rows = [
        *_edges("KOSPI200", K200, SHA_K, AT, ids={"005930": "KR-000000335"}),
        *_edges("KOSDAQ150", Q150, SHA_Q, AT),
    ]
    _commit(root, rows, [f"{SOURCE_ID}:KOSPI200:{PERIOD}:sha256={SHA_K}", "other:x"])


def test_stored_contract_constants() -> None:
    assert HANTOO_MTB_2026.base_date == date(2026, 9, 21)
    assert dict(HANTOO_MTB_2026.expected) == {"KOSPI200": 201, "KOSDAQ150": 150}
    assert partition_of(HANTOO_MTB_2026) == "source=krx_index/period=2026"
    assert INDEX_NODES == {"KOSPI200": "krx_index:KOSPI200", "KOSDAQ150": "krx_index:KOSDAQ150"}


def test_load_committed_list(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    _first(root)
    universe = load_contest_universe(root, TINY)
    assert len(universe) == 4
    assert "0220W0" in universe and "005930" in universe and "999999" not in universe
    by_code = {m.code: m for m in universe}
    assert by_code["005930"].instrument_id == "KR-000000335"
    assert by_code["0220W0"].instrument_id is None  # 판정 못 해도 목록에서 빠지지 않는다
    assert by_code["0220W0"].name == "한화머시너리앤서비스홀딩스"
    assert [m.index for m in universe] == ["KOSPI200", "KOSPI200", "KOSDAQ150", "KOSDAQ150"]
    assert all(m.base_date == TINY.base_date and m.source_url == URL for m in universe)
    assert universe.source_revisions == (f"{SOURCE_ID}:KOSPI200:{PERIOD}:sha256={SHA_K}",)


def test_not_committed_refuses(tmp_path: Path) -> None:
    with pytest.raises(ContestUniverseError, match="커밋되지 않았다"):
        load_contest_universe(tmp_path / "lake" / "canonical", TINY)


def test_count_mismatch_refuses(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    _commit(
        root,
        [
            *_edges("KOSPI200", {"005930": "삼성전자"}, SHA_K, AT),
            *_edges("KOSDAQ150", Q150, SHA_Q, AT),
        ],
        [],
    )
    with pytest.raises(ContestUniverseError, match="1개 ≠ 계약 2개"):
        load_contest_universe(root, TINY)


def test_cross_index_duplicate_refuses(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    rows = [
        *_edges("KOSPI200", K200, SHA_K, AT),
        *_edges("KOSDAQ150", {"005930": "x", "196170": "y"}, SHA_Q, AT),
    ]
    _commit(root, rows, [])
    with pytest.raises(ContestUniverseError, match="같은 종목코드"):
        load_contest_universe(root, TINY)


def test_changed_response_reads_as_latest_list(tmp_path: Path) -> None:
    """나중 응답에서 한 종목이 빠지고 다른 종목이 들어오면 빠진 종목의 간선은 옛 sha 로 남는다 — 읽기는 마지막 응답의 목록."""
    root = tmp_path / "lake" / "canonical"
    _first(root)
    changed = {"247540": "에코프로비엠", "ZZZ999": "가상"}
    sha = _sha("q150-changed")
    _commit(root, _edges("KOSDAQ150", changed, sha, AT + 1_000_000_000), [])
    universe = load_contest_universe(root, TINY)
    assert len(universe) == 4
    assert "ZZZ999" in universe and "196170" not in universe
    assert {m.response_sha256 for m in universe if m.index == "KOSDAQ150"} == {sha}
    assert {m.response_sha256 for m in universe if m.index == "KOSPI200"} == {SHA_K}
