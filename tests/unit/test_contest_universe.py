"""대회 유니버스(U8) — KRX 지수 구성종목 원천 파싱 · 수집 job · 읽기 API.

원천 응답 = 2026-10-04 실호출로 받은 2026-09-21 기준 코스피 200 · 코스닥 150 구성종목 본문 그대로(fixture). HTTP 는
`httpx.MockTransport`, lake 는 테스트 임시 폴더 — 실 ``data/`` 에 쓰지 않는다.
"""

from __future__ import annotations

import hashlib
import itertools
import json
from collections.abc import Callable
from pathlib import Path
from urllib.parse import parse_qs

import httpx
import pytest
import stockcore
from stockbot_io.contest_universe import (
    HANTOO_MTB_2026,
    ContestUniverseError,
    load_contest_universe,
    partition_of,
)
from stockbot_io.jobs import collect_contest_universe as job
from stockbot_io.providers.base import ProviderError
from stockbot_io.providers.kr.krx_index_constituents import parse_constituents

FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"
BODIES = {
    "K2G01P": (FIXTURES / "krx_index_constituents_kospi200_2026_09_21.json").read_bytes(),
    "Q5G01P": (FIXTURES / "krx_index_constituents_kosdaq150_2026_09_21.json").read_bytes(),
}
SHA = {k: hashlib.sha256(v).hexdigest() for k, v in BODIES.items()}
OTP = "otp-" + "a" * 40
#: 실행 사이에도 흐르는 가짜 시계(재실행의 수신 시각이 앞 실행보다 늦다).
CLOCK = itertools.count(1_791_000_000_000_000_000, 1_000_000_000)


def _router(
    bodies: dict[str, bytes], calls: list[dict[str, str]]
) -> Callable[[httpx.Request], httpx.Response]:
    def handle(request: httpx.Request) -> httpx.Response:
        params = {k: v[0] for k, v in parse_qs(request.url.query.decode()).items()}
        calls.append({"path": request.url.path, **params})
        if request.url.path == "/contents/COM/GenerateOTP.jspx":
            return httpx.Response(200, content=OTP.encode())
        if request.url.path == "/contents/IDX/99/IDX99000001.jspx":
            assert params["code"] == OTP and params["schdate"] == "20260921"
            return httpx.Response(200, content=bodies[params["idx_id"]])
        return httpx.Response(404)

    return handle


def _run(root: Path, *extra: str, bodies: dict[str, bytes] | None = None, calls=None) -> int:
    calls = [] if calls is None else calls
    client = httpx.Client(transport=httpx.MockTransport(_router(bodies or BODIES, calls)))
    return job.main(
        ["--canonical-root", str(root), "--commit", "--no-gc", *extra],
        client=client,
        now_ns=lambda: next(CLOCK),
        sleep=lambda _s: None,
    )


@pytest.fixture
def resolver(monkeypatch):
    calls: list[tuple[str, int]] = []

    def resolve(root, market, symbols, *, provider, at_ns, venue=None):
        calls.append((market, at_ns))
        return [
            {
                "symbol": s,
                "status": "RESOLVED",
                "instrument_id": f"KR-{int(hashlib.md5(s.encode()).hexdigest()[:8], 16) % 10**9:09d}",
            }
            if s != "0220W0"
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return calls


def test_parse_real_responses_counts_and_alnum_code() -> None:
    k200 = parse_constituents(BODIES["K2G01P"], "k200")
    q150 = parse_constituents(BODIES["Q5G01P"], "q150")
    # 코스피 200 = 201: 2026-08-26 한화머시너리앤서비스홀딩스(0220W0) 제외 없는 편입(분할 신설).
    assert (len(k200), len(q150)) == (201, 150)
    codes = {m.code: m.name for m in k200}
    assert codes["0220W0"] == "한화머시너리앤서비스홀딩스"
    assert codes["005930"] == "삼성전자"
    assert not {m.code for m in k200} & {m.code for m in q150}


@pytest.mark.parametrize(
    ("body", "fragment"),
    [
        (b"<html><script>alert('login')</script></html>", "JSON"),
        (b"LOGOUT", "JSON"),
        (b'{"output": []}', "0행"),
        (b'{"result": []}', "output"),
        (b'{"output": [{"isu_cd": "05930", "isu_nm": "x"}]}', "6자"),
        (b'{"output": [{"isu_cd": "a05930", "isu_nm": "x"}]}', "6자"),
        (b'{"output": [{"isu_cd": "005930", "isu_nm": " "}]}', "종목명"),
        (
            b'{"output": [{"isu_cd": "005930", "isu_nm": "a"}, {"isu_cd": "005930", "isu_nm": "a"}]}',
            "두 번",
        ),
    ],
)
def test_parse_rejects_malformed(body: bytes, fragment: str) -> None:
    with pytest.raises(ProviderError, match=fragment):
        parse_constituents(body, "t")


def test_collect_commit_then_load(tmp_path: Path, resolver) -> None:
    root = tmp_path / "lake" / "canonical"
    calls: list[dict[str, str]] = []
    assert _run(root, "--symbol-master", str(root), calls=calls) == 0
    # 지수마다 일회용 코드 → 조회, 기준일 고정.
    assert [c["path"].rsplit("/", 1)[-1] for c in calls] == [
        "GenerateOTP.jspx",
        "IDX99000001.jspx",
        "GenerateOTP.jspx",
        "IDX99000001.jspx",
    ]
    assert {resolver_call[1] for resolver_call in resolver} == {job.base_close_ns(HANTOO_MTB_2026)}

    universe = load_contest_universe(root)
    assert len(universe) == 351
    assert "005930" in universe and "0220W0" in universe and "999999" not in universe
    by_code = {m.code: m for m in universe}
    assert by_code["0220W0"].instrument_id is None  # 판정 못 해도 목록에서 빠지지 않는다
    assert by_code["005930"].instrument_id is not None
    assert {m.response_sha256 for m in universe if m.index == "KOSPI200"} == {SHA["K2G01P"]}
    assert {m.response_sha256 for m in universe if m.index == "KOSDAQ150"} == {SHA["Q5G01P"]}
    assert all(m.base_date.isoformat() == "2026-09-21" for m in universe)
    assert by_code["005930"].source_url.startswith(
        "https://index.krx.co.kr/contents/IDX/99/IDX99000001.jspx?"
    )
    assert f"krx_index:KOSPI200:2026-09-21:sha256={SHA['K2G01P']}" in universe.source_revisions
    assert partition_of(HANTOO_MTB_2026) == "source=krx_index/period=2026"


def test_rerun_same_bytes_is_noop(tmp_path: Path) -> None:
    root = tmp_path / "lake" / "canonical"
    assert _run(root) == 0
    first = stockcore.lake_current_generation(str(root), "relations", partition_of(HANTOO_MTB_2026))
    assert _run(root) == 0  # 같은 응답 바이트 = 간선 전부 재관측, 새 세대 없음
    assert (
        stockcore.lake_current_generation(str(root), "relations", partition_of(HANTOO_MTB_2026))
        == first
    )


def test_count_mismatch_writes_nothing(tmp_path: Path, capsys) -> None:
    root = tmp_path / "lake" / "canonical"
    rows = json.loads(BODIES["K2G01P"])["output"]
    short = {**BODIES, "K2G01P": json.dumps({"output": rows[:200]}).encode()}
    assert _run(root, bodies=short) == job.EXIT_PROVIDER
    assert "200개 ≠ 계약 201개" in capsys.readouterr().err
    assert (
        stockcore.lake_current_generation(str(root), "relations", partition_of(HANTOO_MTB_2026))
        is None
    )
    with pytest.raises(ContestUniverseError, match="커밋되지 않았다"):
        load_contest_universe(root)


def test_cross_index_duplicate_writes_nothing(tmp_path: Path, capsys) -> None:
    root = tmp_path / "lake" / "canonical"
    q = json.loads(BODIES["Q5G01P"])["output"]
    q[0] = {**q[0], "isu_cd": "005930"}
    assert (
        _run(root, bodies={**BODIES, "Q5G01P": json.dumps({"output": q}).encode()})
        == job.EXIT_PROVIDER
    )
    assert "둘 다에 있다" in capsys.readouterr().err
    assert (
        stockcore.lake_current_generation(str(root), "relations", partition_of(HANTOO_MTB_2026))
        is None
    )


def test_changed_response_reads_as_latest_list(tmp_path: Path) -> None:
    """나중 응답에서 한 종목이 빠지고 다른 종목이 들어오면 빠진 종목의 간선은 옛 sha 로 남는다 — 읽기는 마지막 응답의 목록."""
    root = tmp_path / "lake" / "canonical"
    assert _run(root) == 0
    rows = json.loads(BODIES["Q5G01P"])["output"]
    dropped = rows[-1]["isu_cd"]
    rows[-1] = {**rows[-1], "isu_cd": "ZZZ999", "isu_nm": "가상"}
    changed = json.dumps({"output": rows}).encode()
    assert _run(root, bodies={**BODIES, "Q5G01P": changed}) == 0
    universe = load_contest_universe(root)
    assert len(universe) == 351
    assert "ZZZ999" in universe and dropped not in universe
    sha = hashlib.sha256(changed).hexdigest()
    assert {m.response_sha256 for m in universe if m.index == "KOSDAQ150"} == {sha}
    assert {m.response_sha256 for m in universe if m.index == "KOSPI200"} == {SHA["K2G01P"]}
