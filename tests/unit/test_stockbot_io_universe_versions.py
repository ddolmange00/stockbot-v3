"""매달 만드는 US 유니버스 판본(`US_LIQUIDITY_FLOOR@<valid_from>.json`)을 날짜로 고르는 판독기 —
`stockbot_io.universe.latest_valid` · `resolve_universe_path` · `load_universe(폴더)`.

고정하는 계약(Rust `stock_host::us_universe::latest_valid` 와 같은 규칙):

* 날짜에 유효한 판본 = ``valid_from`` ≤ 날짜 중 가장 늦은 것, 아직 없으면 None(폴더를 읽는 쪽은 오류 — 빈 유니버스가 아니다)
* 증거 파일(``*.evidence.parquet``)·임시 파일은 판본이 아니다
* 이름과 내용(``universe_id`` · ``valid_from``)이 다른 판본, 두 유니버스가 섞인 폴더는 오류 — 추측하지 않는다
"""

from __future__ import annotations

import json
import sys
from datetime import date
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

from stockbot_io.universe import (  # noqa: E402
    UniverseError,
    latest_valid,
    load_universe,
    resolve_universe_path,
)


def _version(
    folder: Path, valid_from: str, symbols: list[str], *, universe_id: str = "US_LIQUIDITY_FLOOR"
) -> Path:
    doc = {
        "schema": "stockbot_universe.v1",
        "universe_id": universe_id,
        "version": valid_from,
        "market": "US",
        "id_scheme": "raw",
        "valid_from": valid_from,
        "members": [{"instrument_id": s, "symbol": s, "kis_excd": "NAS"} for s in symbols],
    }
    path = folder / f"{universe_id}@{valid_from}.json"
    path.write_text(json.dumps(doc), encoding="utf-8")
    return path


def test_the_version_valid_on_a_date_is_the_latest_that_began_by_then(tmp_path: Path) -> None:
    october = _version(tmp_path, "2026-10-01", ["AAPL"])
    november = _version(tmp_path, "2026-11-02", ["AAPL", "MSFT"])
    (tmp_path / "US_LIQUIDITY_FLOOR@2026-11-02.0123456789abcdef.evidence.parquet").write_bytes(
        b"PAR1"
    )
    (tmp_path / ".US_LIQUIDITY_FLOOR@2026-12-01.json.7.1.tmp").write_bytes(b"{")

    assert latest_valid(tmp_path, date(2026, 9, 30)) is None
    assert latest_valid(tmp_path, date(2026, 10, 1)) == october
    assert latest_valid(tmp_path, date(2026, 11, 1)) == october
    assert latest_valid(tmp_path, date(2026, 11, 2)) == november
    assert latest_valid(tmp_path, date(2027, 3, 1)) == november

    assert resolve_universe_path(tmp_path, date(2026, 10, 15)) == october
    assert resolve_universe_path(october) == october
    with pytest.raises(UniverseError, match="유효한 판본이 없다"):
        resolve_universe_path(tmp_path, date(2026, 9, 1))


def test_a_folder_reads_as_the_version_valid_today(tmp_path: Path) -> None:
    _version(tmp_path, "2026-01-02", ["AAPL", "MSFT"])
    universe = load_universe(tmp_path)
    assert universe.ref.startswith("US_LIQUIDITY_FLOOR@2026-01-02#")
    assert universe.symbols() == ("AAPL", "MSFT")


def test_a_renamed_version_or_two_universes_in_one_folder_is_refused(tmp_path: Path) -> None:
    held = _version(tmp_path, "2026-10-01", ["AAPL"])
    (tmp_path / "US_LIQUIDITY_FLOOR@2026-11-02.json").write_bytes(held.read_bytes())
    with pytest.raises(UniverseError, match="이름을 바꾼 판본"):
        latest_valid(tmp_path, date(2026, 11, 5))
    # The renamed copy is not chosen before its own date either: the original still reads.
    assert latest_valid(tmp_path, date(2026, 10, 20)) == held

    other = tmp_path / "other"
    other.mkdir()
    _version(other, "2026-10-01", ["AAPL"])
    _version(other, "2026-10-01", ["AAPL"], universe_id="US_OTHER")
    with pytest.raises(UniverseError, match="섞여 있다"):
        latest_valid(other, date(2026, 10, 20))
