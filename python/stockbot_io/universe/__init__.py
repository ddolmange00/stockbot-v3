"""커밋된 스캔 유니버스 입력(`stockbot_universe.v1`) — 수집 job 과 shadow_config 생성기가 같은 파일을 읽는다.

유니버스는 코드 안의 목록이 아니라 **판본이 붙은 파일**이다. 파일 하나가 시장·id 표기·구성 규칙·
종목별 KIS 거래소 코드를 함께 말하므로, 일봉 수집(`ingest_bars --provider kis_us`)과 러너 배포
(`shadow_config` 의 `instrument_id`)가 서로 다른 목록을 들고 갈라질 수 없다.

현재 판본:

* ``us_legacy_chart_series.v1.json`` — US 135 종목. 레거시 분석 워커가 일봉 차트 시리즈를 남긴 종목
  전부(= `stock-migrate bars --market US` 가 옮길 수 있는 이력과 같은 집합)에 NASDAQ Symbol Directory
  의 상장 거래소를 붙였다. 선별된 유니버스가 아니라 레거시 선정을 물려받은 집합이다(파일의
  ``construction_rule``). 정본(STRATEGY §2)에는 US 하한(시총 3억 USD · 20일 ADV 1,000만 USD)만 있고
  멤버 목록은 없다.
* ``US_LIQUIDITY_FLOOR@<valid_from>.json`` — 그 §2 US 하한으로 매달 만드는 판본(대표님 2026-10-05,
  135 종목 대체). 생성기는 Rust ``us-universe build``(``rust/stock-host/src/us_universe.rs``), 판본은
  ``data/state/us_universe/`` 에 모두 남고 덮어쓰지 않는다. 판본 폴더를 넘기면 그날 유효한 판본
  (``valid_from`` ≤ 날짜 중 가장 늦은 것)을 읽는다 — :func:`latest_valid`, Rust ``us_universe::latest_valid``
  와 같은 규칙.

검증은 읽을 때 한다 — 파일이 틀리면 수집이 조용히 줄지 않고 오류다.
"""

from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass
from datetime import date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

SCHEMA = "stockbot_universe.v1"
#: KIS 해외 시세 TR 의 거래소 코드(`EXCD`). 미국은 이 셋뿐이다(`rust/stock-stream/src/hot.rs` `UsVenue`).
US_KIS_EXCD = frozenset({"NAS", "NYS", "AMS"})
#: 이 패키지에 커밋된 기본 US 유니버스.
US_DEFAULT_UNIVERSE = Path(__file__).with_name("us_legacy_chart_series.v1.json")


class UniverseError(ValueError):
    """유니버스 파일이 계약과 다르다."""


@dataclass(frozen=True)
class UniverseMember:
    """유니버스 한 종목."""

    #: lake·러너가 조인하는 id. ``id_scheme = raw`` 면 provider 심볼 그대로(`AAPL`).
    instrument_id: str
    #: provider 에 보내는 심볼.
    symbol: str
    #: KIS 해외 거래소 코드(US 만). KR 은 None.
    kis_excd: str | None


@dataclass(frozen=True)
class Universe:
    """판본이 붙은 유니버스."""

    universe_id: str
    version: str
    market: str
    id_scheme: str
    members: tuple[UniverseMember, ...]
    #: 파일 바이트의 sha256 — 어느 판본을 읽었는지의 증거(manifest·shadow_config 에 남길 값).
    sha256: str

    @property
    def ref(self) -> str:
        """``<universe_id>@<version>#<sha256 앞 16자>``."""
        return f"{self.universe_id}@{self.version}#{self.sha256[:16]}"

    def symbols(self) -> tuple[str, ...]:
        return tuple(member.symbol for member in self.members)

    def venues(self) -> dict[str, str]:
        """심볼 → KIS 거래소 코드. US 전용."""
        return {m.symbol: m.kis_excd for m in self.members if m.kis_excd is not None}


def _text(item: dict[str, Any], key: str, where: str) -> str:
    value = item.get(key)
    if not isinstance(value, str) or not value.strip() or value != value.strip():
        raise UniverseError(f"{where}: {key} 가 비었거나 앞뒤 공백이 있다")
    return value


def latest_valid(directory: Path | str, on: date) -> Path | None:
    """판본 폴더에서 ``on`` 에 유효한 판본 — ``<universe_id>@<valid_from>.json`` 중 ``valid_from`` ≤ ``on``
    인 가장 늦은 것. 아직 유효한 판본이 없으면 None.

    두 유니버스의 판본이 한 폴더에 있으면(어느 쪽인지 추측하지 않는다), 고른 파일의 이름과 내용
    (``universe_id`` · ``valid_from``)이 다르면(이름을 바꾼 판본) :class:`UniverseError`.
    """
    folder = Path(directory)
    ids: set[str] = set()
    best: tuple[date, str, Path] | None = None
    for path in folder.iterdir():
        if not path.is_file() or not path.name.endswith(".json") or "@" not in path.name:
            continue
        universe_id, _, day = path.name[: -len(".json")].rpartition("@")
        try:
            valid_from = datetime.strptime(day, "%Y-%m-%d").date()
        except ValueError:
            continue
        ids.add(universe_id)
        if valid_from <= on and (best is None or valid_from > best[0]):
            best = (valid_from, universe_id, path)
    if len(ids) > 1:
        raise UniverseError(
            f"{folder}: {len(ids)} 유니버스의 판본이 섞여 있다({sorted(ids)}) — 파일을 이름하라"
        )
    if best is None:
        return None
    valid_from, universe_id, path = best
    try:
        doc = json.loads(path.read_bytes().decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise UniverseError(f"{path}: JSON 이 아니다 ({type(exc).__name__})") from exc
    if (
        not isinstance(doc, dict)
        or doc.get("schema") != SCHEMA
        or doc.get("universe_id") != universe_id
        or doc.get("valid_from") != valid_from.isoformat()
    ):
        raise UniverseError(
            f"{path}: 이름은 {universe_id} {valid_from} 부터, 내용은 "
            f"{doc.get('universe_id') if isinstance(doc, dict) else None} "
            f"{doc.get('valid_from') if isinstance(doc, dict) else None} 부터 — 이름을 바꾼 판본은 읽지 않는다"
        )
    return path


def us_today() -> date:
    """뉴욕의 오늘 — 판본 폴더를 날짜 없이 읽을 때의 기준일(Rust ``us-universe latest`` 의 기본값과 같다)."""
    return datetime.now(ZoneInfo("America/New_York")).date()


def resolve_universe_path(path: Path | str, on: date | None = None) -> Path:
    """파일이면 그대로, 판본 폴더면 ``on``(기본 :func:`us_today`)에 유효한 판본. 유효한 판본이 없으면
    :class:`UniverseError` — 빈 유니버스로 읽지 않는다."""
    target = Path(path)
    if not target.is_dir():
        return target
    day = on if on is not None else us_today()
    found = latest_valid(target, day)
    if found is None:
        raise UniverseError(f"{target}: {day} 에 유효한 판본이 없다")
    return found


def load_universe(path: Path | str = US_DEFAULT_UNIVERSE) -> Universe:
    """파일을 읽어 검증한다(판본 폴더면 오늘 유효한 판본, :func:`resolve_universe_path`).
    형식·중복·거래소 코드 위반은 :class:`UniverseError`."""
    path = resolve_universe_path(path)
    raw = Path(path).read_bytes()
    try:
        doc = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise UniverseError(f"{path}: JSON 이 아니다 ({type(exc).__name__})") from exc
    if not isinstance(doc, dict) or doc.get("schema") != SCHEMA:
        raise UniverseError(f"{path}: schema 가 {SCHEMA} 가 아니다")
    market = _text(doc, "market", str(path))
    if market not in ("KR", "US"):
        raise UniverseError(f"{path}: market 은 KR·US 중 하나다 ({market!r})")
    id_scheme = _text(doc, "id_scheme", str(path))
    if id_scheme != "raw":
        # canonical 표기 유니버스는 symbol master 판정이 먼저다 — 지금 수집 경로는 raw 만 쓴다.
        raise UniverseError(f"{path}: id_scheme {id_scheme!r} 는 아직 지원하지 않는다(raw 만)")
    items = doc.get("members")
    if not isinstance(items, list) or not items:
        raise UniverseError(f"{path}: members 가 비어 있다")
    members: list[UniverseMember] = []
    seen_ids: set[str] = set()
    seen_symbols: set[str] = set()
    for index, item in enumerate(items):
        where = f"{path} members[{index}]"
        if not isinstance(item, dict):
            raise UniverseError(f"{where}: 객체가 아니다")
        instrument_id = _text(item, "instrument_id", where)
        symbol = _text(item, "symbol", where)
        if id_scheme == "raw" and instrument_id != symbol:
            raise UniverseError(
                f"{where}: raw 표기인데 instrument_id {instrument_id} ≠ symbol {symbol}"
            )
        excd = item.get("kis_excd")
        if market == "US":
            if excd not in US_KIS_EXCD:
                raise UniverseError(f"{where}: kis_excd {excd!r} 는 NAS·NYS·AMS 가 아니다")
        elif excd is not None:
            raise UniverseError(f"{where}: KR 종목에 kis_excd 가 있다")
        if instrument_id in seen_ids or symbol in seen_symbols:
            raise UniverseError(f"{where}: {symbol} 이 두 번 있다")
        seen_ids.add(instrument_id)
        seen_symbols.add(symbol)
        members.append(UniverseMember(instrument_id=instrument_id, symbol=symbol, kis_excd=excd))
    return Universe(
        universe_id=_text(doc, "universe_id", str(path)),
        version=_text(doc, "version", str(path)),
        market=market,
        id_scheme=id_scheme,
        members=tuple(members),
        sha256=hashlib.sha256(raw).hexdigest(),
    )


# ── 시장 방향 기준지수(benchmark) ─────────────────────────────────────────────

BENCHMARKS_SCHEMA = "stockbot_benchmarks.v1"
#: 이 패키지에 커밋된 기준지수 목록(`STRATEGY.md` §7-2 `BENCHMARK.MA50_MA200`).
DEFAULT_BENCHMARKS = Path(__file__).with_name("benchmarks.v1.json")
#: 기준지수 원천 — KR = KIS 업종 일별(`FHPUP02120000`), US = KIS 해외 기간별시세(`HHDFS76240000`).
BENCHMARK_SOURCES = {"KR": "kis_index_daily", "US": "kis_overseas_dailyprice"}


@dataclass(frozen=True)
class Benchmark:
    """한 시장의 기준지수. 스캔 유니버스가 아니라 맥락이다 — `shadow_config` 의 `instruments[]` 에
    넣지 않고 `runner.derivations.benchmarks` 가 같은 `instrument_id` 를 이름한다."""

    market: str
    #: lake `bars` 의 `instrument_id`. 종목 티커와 겹치지 않는다(KR `KOSPI` 는 6자리 코드가 아니다).
    instrument_id: str
    #: 원천 id(= 행의 `source_id`).
    source: str
    #: KR: KIS 업종 코드(`FID_INPUT_ISCD`). US: None.
    kis_index_code: str | None
    #: US: KIS 해외 거래소 코드. KR: None.
    kis_excd: str | None
    #: SB-56: 보드 기준지수(`board_benchmarks`)의 보드(KR ``KOSPI``·``KOSDAQ``) — 시장 방향 기준지수는 None.
    board: str | None = None


def load_benchmarks(path: Path | str = DEFAULT_BENCHMARKS) -> dict[str, Benchmark]:
    """시장 → 기준지수. 시장마다 하나, 원천·코드가 계약과 다르면 :class:`UniverseError`."""
    try:
        doc = json.loads(Path(path).read_bytes().decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise UniverseError(f"{path}: JSON 이 아니다 ({type(exc).__name__})") from exc
    if not isinstance(doc, dict) or doc.get("schema") != BENCHMARKS_SCHEMA:
        raise UniverseError(f"{path}: schema 가 {BENCHMARKS_SCHEMA} 가 아니다")
    items = doc.get("benchmarks")
    if not isinstance(items, list) or not items:
        raise UniverseError(f"{path}: benchmarks 가 비어 있다")
    out: dict[str, Benchmark] = {}
    for index, item in enumerate(items):
        where = f"{path} benchmarks[{index}]"
        if not isinstance(item, dict):
            raise UniverseError(f"{where}: 객체가 아니다")
        market = _text(item, "market", where)
        if market not in BENCHMARK_SOURCES:
            raise UniverseError(f"{where}: market {market!r} 는 KR·US 가 아니다")
        if market in out:
            raise UniverseError(f"{where}: {market} 기준지수가 둘이다")
        source = _text(item, "source", where)
        if source != BENCHMARK_SOURCES[market]:
            raise UniverseError(
                f"{where}: {market} 원천은 {BENCHMARK_SOURCES[market]} 다({source!r})"
            )
        code = item.get("kis_index_code")
        excd = item.get("kis_excd")
        if market == "KR" and not (isinstance(code, str) and code.isdigit() and excd is None):
            raise UniverseError(f"{where}: KR 기준지수는 kis_index_code(숫자)만 갖는다")
        if market == "US" and not (excd in US_KIS_EXCD and code is None):
            raise UniverseError(f"{where}: US 기준지수는 kis_excd(NAS·NYS·AMS)만 갖는다")
        out[market] = Benchmark(
            market=market,
            instrument_id=_text(item, "instrument_id", where),
            source=source,
            kis_index_code=code,
            kis_excd=excd,
        )
    return out


def load_board_benchmarks(path: Path | str = DEFAULT_BENCHMARKS) -> list[Benchmark]:
    """SB-56: 보드마다 그 보드 종목의 상대강도를 재는 지수(최상위 ``board_benchmarks``, 없으면 빈 목록).

    시장 방향 기준지수와 같은 지수를 이름하는 행(KR ``KOSPI``)은 그 원천·코드를 그대로 쓰고, 다른 지수(KR
    ``KOSDAQ`` = KIS 업종 ``1001``)는 시장 방향 행과 같은 규칙으로 원천·코드를 갖는다. 한 보드에 둘이면 오류."""
    direction = load_benchmarks(path)
    doc = json.loads(Path(path).read_bytes().decode("utf-8"))
    items = doc.get("board_benchmarks") or []
    if not isinstance(items, list):
        raise UniverseError(f"{path}: board_benchmarks 가 목록이 아니다")
    out: list[Benchmark] = []
    for index, item in enumerate(items):
        where = f"{path} board_benchmarks[{index}]"
        if not isinstance(item, dict):
            raise UniverseError(f"{where}: 객체가 아니다")
        market = _text(item, "market", where)
        board = _text(item, "board", where)
        instrument = _text(item, "instrument_id", where)
        if market not in BENCHMARK_SOURCES:
            raise UniverseError(f"{where}: market {market!r} 는 KR·US 가 아니다")
        if any(held.market == market and held.board == board for held in out):
            raise UniverseError(f"{where}: {market} {board} 기준지수가 둘이다")
        same = direction.get(market)
        if same is not None and same.instrument_id == instrument:
            out.append(
                Benchmark(
                    same.market,
                    same.instrument_id,
                    same.source,
                    same.kis_index_code,
                    same.kis_excd,
                    board,
                )
            )
            continue
        source = _text(item, "source", where)
        if source != BENCHMARK_SOURCES[market]:
            raise UniverseError(
                f"{where}: {market} 원천은 {BENCHMARK_SOURCES[market]} 다({source!r})"
            )
        code = item.get("kis_index_code")
        excd = item.get("kis_excd")
        if market == "KR" and not (isinstance(code, str) and code.isdigit() and excd is None):
            raise UniverseError(f"{where}: KR 기준지수는 kis_index_code(숫자)만 갖는다")
        if market == "US" and not (excd in US_KIS_EXCD and code is None):
            raise UniverseError(f"{where}: US 기준지수는 kis_excd(NAS·NYS·AMS)만 갖는다")
        out.append(Benchmark(market, instrument, source, code, excd, board))
    return out


REFERENCE_ETFS_SCHEMA = "stockbot_reference_etfs.v1"
#: 관측 전용 미장 맥락 ETF(QQQ·섹터 SPDR 11) — 기준지수도 유니버스도 아니다.
DEFAULT_REFERENCE_ETFS = Path(__file__).with_name("us_reference_etfs.v1.json")
#: 목록의 역할 값.
REFERENCE_ETF_ROLES = frozenset({"REGIME_BASIS_CANDIDATE", "SECTOR_OBSERVED"})


def load_reference_etfs(path: Path | str = DEFAULT_REFERENCE_ETFS) -> dict[str, Benchmark]:
    """instrument_id → 관측 ETF(``Benchmark`` 와 같은 수집 모양 — US·KIS 해외 일봉·거래소 코드).

    기준지수(:func:`load_benchmarks`)와 달리 시장에 여럿이다. 러너 규칙은 이 목록을 읽지 않는다 — 수집만."""
    try:
        doc = json.loads(Path(path).read_bytes().decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise UniverseError(f"{path}: JSON 이 아니다 ({type(exc).__name__})") from exc
    if not isinstance(doc, dict) or doc.get("schema") != REFERENCE_ETFS_SCHEMA:
        raise UniverseError(f"{path}: schema 가 {REFERENCE_ETFS_SCHEMA} 가 아니다")
    if doc.get("market") != "US" or doc.get("source") != BENCHMARK_SOURCES["US"]:
        raise UniverseError(f"{path}: market US · source {BENCHMARK_SOURCES['US']} 만 받는다")
    items = doc.get("etfs")
    if not isinstance(items, list) or not items:
        raise UniverseError(f"{path}: etfs 가 비어 있다")
    out: dict[str, Benchmark] = {}
    for index, item in enumerate(items):
        where = f"{path} etfs[{index}]"
        if not isinstance(item, dict):
            raise UniverseError(f"{where}: 객체가 아니다")
        instrument = _text(item, "instrument_id", where)
        if instrument in out:
            raise UniverseError(f"{where}: {instrument} 가 둘이다")
        excd = item.get("kis_excd")
        if excd not in US_KIS_EXCD:
            raise UniverseError(f"{where}: kis_excd 는 NAS·NYS·AMS 중 하나다({excd!r})")
        if item.get("role") not in REFERENCE_ETF_ROLES:
            raise UniverseError(f"{where}: role {item.get('role')!r} 를 모른다")
        out[instrument] = Benchmark(
            market="US",
            instrument_id=instrument,
            source=BENCHMARK_SOURCES["US"],
            kis_index_code=None,
            kis_excd=excd,
        )
    return out


REFERENCE_INDEXES_SCHEMA = "stockbot_reference_indexes.v1"
#: 국장 아틀라스 섹터의 KIS 업종지수 46(코스피 00xx · 코스닥 10xx) — 기준지수도 유니버스도 아니다.
DEFAULT_REFERENCE_INDEXES = Path(__file__).with_name("kr_sector_indexes.v1.json")
#: KR 섹터 지수 lane 의 `instrument_id` 머리(`KRIDX<업종 코드>`) — Rust `stock_analysis::compute::KR_SECTOR_INDEX_PREFIX`.
KR_SECTOR_INDEX_PREFIX = "KRIDX"
#: 목록의 시장 구분 값.
KR_INDEX_BOARDS = frozenset({"KOSPI", "KOSDAQ"})


def load_reference_indexes(path: Path | str = DEFAULT_REFERENCE_INDEXES) -> dict[str, Benchmark]:
    """instrument_id → 국장 섹터 지수(``Benchmark`` 와 같은 수집 모양 — KR·KIS 업종 일자별지수·업종 코드).

    id 는 ``KRIDX`` + 네 자리 업종 코드이고, 코드의 첫 자리가 시장을 말한다(0 코스피 · 1 코스닥). 러너는
    ``regime_basis.v1.json`` ``markets.KR.sector_indexes`` 로 읽는다 — 이 목록은 수집만 정한다."""
    try:
        doc = json.loads(Path(path).read_bytes().decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise UniverseError(f"{path}: JSON 이 아니다 ({type(exc).__name__})") from exc
    if not isinstance(doc, dict) or doc.get("schema") != REFERENCE_INDEXES_SCHEMA:
        raise UniverseError(f"{path}: schema 가 {REFERENCE_INDEXES_SCHEMA} 가 아니다")
    if doc.get("market") != "KR" or doc.get("source") != BENCHMARK_SOURCES["KR"]:
        raise UniverseError(f"{path}: market KR · source {BENCHMARK_SOURCES['KR']} 만 받는다")
    items = doc.get("indexes")
    if not isinstance(items, list) or not items:
        raise UniverseError(f"{path}: indexes 가 비어 있다")
    out: dict[str, Benchmark] = {}
    for index, item in enumerate(items):
        where = f"{path} indexes[{index}]"
        if not isinstance(item, dict):
            raise UniverseError(f"{where}: 객체가 아니다")
        instrument = _text(item, "instrument_id", where)
        code = item.get("kis_index_code")
        if not (isinstance(code, str) and len(code) == 4 and code.isdigit()):
            raise UniverseError(f"{where}: kis_index_code 는 네 자리 숫자다({code!r})")
        if instrument != f"{KR_SECTOR_INDEX_PREFIX}{code}":
            raise UniverseError(f"{where}: instrument_id 는 {KR_SECTOR_INDEX_PREFIX}{code} 여야 한다({instrument!r})")
        board = item.get("board")
        if board not in KR_INDEX_BOARDS or (board == "KOSPI") != code.startswith("0"):
            raise UniverseError(f"{where}: board {board!r} 가 코드 {code} 의 시장(0 코스피 · 1 코스닥)과 다르다")
        if instrument in out:
            raise UniverseError(f"{where}: {instrument} 가 둘이다")
        out[instrument] = Benchmark(
            market="KR",
            instrument_id=instrument,
            source=BENCHMARK_SOURCES["KR"],
            kis_index_code=code,
            kis_excd=None,
        )
    return out


# ── US 종목 명부(`us_universe_master.json`) ──────────────────────────────────

US_MASTER_SCHEMA = "us_universe_master.v1"
#: 명부 상장소 → KIS 해외 시세 거래소 코드. 러너 유니버스 파일(`us_legacy_chart_series.v1.json`
#: ``kis_excd_map``)과 같은 표다. 없는 상장소는 추측하지 않는다. TXSE(텍사스 증권거래소, otherlisted 코드 F)
#: = KIS ``AMS`` — 2026-10-09 읽기 전용 탐침(`scripts/ops/probe_kis_txse.py`, 로그
#: `data/state/probe_kis_txse/2026-10-09.log`)에서 ET·SUN·SUNC·USAC·DDS 가 AMS 로 10-05 이후 실체결을 주고
#: NYS 칸은 10-02 가격·거래량 0 으로 멈췄다. 주문 거래소 코드(OVRS_EXCG_CD)는 검증하지 않았다(실거래 전 확인).
KIS_EXCD_BY_LISTING = {"NASDAQ": "NAS", "NYSE": "NYS", "AMEX": "AMS", "TXSE": "AMS"}
#: symbol master 의 listing venue 코드(`stock_symbol::Venue`) → 명부 상장소 표기(`Venue::from_universe_code` 의 역) —
#: 원장이 말하는 상장소도 :data:`KIS_EXCD_BY_LISTING` 한 표로 KIS 코드를 정하려고(T4.6 2026-10-18).
MASTER_VENUE_LISTING = {
    "NAS": "NASDAQ", "NYS": "NYSE", "AMS": "AMEX", "ARCA": "ARCA", "BATS": "BATS", "TXSE": "TXSE",
}  # fmt: skip


def kis_excd_of_listing(listing: str, symbol: str) -> str | None:
    """명부 상장소 표기 → KIS 해외 시세 ``EXCD``. 표 밖의 상장소(BATS·ARCA)는 한 종목씩 실측으로 확인한 것만
    (`kis_symbols.VERIFIED_VENUES`), 나머지는 `None` — 추측하지 않는다."""
    from ..providers.us.kis_symbols import VERIFIED_VENUES

    return KIS_EXCD_BY_LISTING.get(listing.strip().upper()) or VERIFIED_VENUES.get(symbol)


def kis_excd_of_master_venue(venue: str | None, symbol: str) -> str | None:
    """symbol master 의 venue 코드(``NAS``·``TXSE`` …) → KIS ``EXCD`` — :func:`kis_excd_of_listing` 와 같은 규칙
    (TXSE = ``AMS``). 모르는 코드는 `None`."""
    listing = MASTER_VENUE_LISTING.get(str(venue or "").strip().upper())
    return None if listing is None else kis_excd_of_listing(listing, symbol)


@dataclass(frozen=True)
class UsMasterRoster:
    """KIS 거래소가 정해진 종목(순서대로)과 정하지 않은 종목(사유)."""

    members: tuple[tuple[str, str], ...]
    unsupported: tuple[tuple[str, str], ...]
    source_date: str | None


def load_us_master_roster(path: Path | str) -> UsMasterRoster:
    """`us_universe_master.v1` → (심볼, EXCD). 형식이 틀리면 `ValueError`.

    US 일봉을 쓰는 세 실행(07:00 매일 적재 · 07:15 아틀라스 · 20:20 확정)이 모두 이 판정 하나로 종목을 고른다 —
    한 실행만 다른 목록을 들면 그 실행이 쓴 잠정 봉을 확정 실행이 다시 보지 않는다(2026-10-08 BCAT·WBD·ET·SUN)."""
    path = Path(path)
    doc = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(doc, dict) or doc.get("schema_version") != US_MASTER_SCHEMA:
        raise ValueError(f"{path}: schema_version 이 {US_MASTER_SCHEMA} 가 아니다")
    rows = doc.get("symbols")
    if not isinstance(rows, list) or not rows:
        raise ValueError(f"{path}: symbols 가 비어 있다")
    members: dict[str, str] = {}
    unsupported: dict[str, str] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if not symbol or symbol in members or symbol in unsupported:
            continue
        listing = str(row.get("exchange") or "").strip().upper()
        # 상장소 표 밖(BATS 등)은 실측으로 확인한 종목만(`kis_symbols.VERIFIED_VENUES`) — 추측하지 않는다.
        excd = kis_excd_of_listing(listing, symbol)
        if excd is None:
            unsupported[symbol] = (
                f"상장소 {listing or '없음'} 의 KIS 거래소 코드를 정하지 않는다(추측 금지)"
            )
            continue
        members[symbol] = excd
    source_date = doc.get("source_date")
    return UsMasterRoster(
        members=tuple(sorted(members.items())),
        unsupported=tuple(sorted(unsupported.items())),
        source_date=str(source_date) if source_date else None,
    )


def restrict_to_master(
    universe: Universe, roster: UsMasterRoster
) -> tuple[tuple[UniverseMember, ...], dict[str, str]]:
    """유니버스 중 명부가 같은 KIS 거래소로 받는 종목만 남긴다 → (남은 멤버, 뺀 종목 → 사유).

    명부에 없는 종목(상장 폐지·명부 필터 밖)과 명부가 거래소를 정하지 않은 종목은 아틀라스·확정 실행이 부르지 않는다.
    그런 종목을 매일 적재만 쓰면 애프터마켓 도중의 잠정 봉(r0)·KIS 의 체결 없음 칸이 고쳐지지 않고 남는다. 유니버스와
    명부가 거래소를 다르게 말하면(이전 상장) 어느 쪽도 고르지 않고 뺀다."""
    supported = dict(roster.members)
    unsupported = dict(roster.unsupported)
    kept: list[UniverseMember] = []
    excluded: dict[str, str] = {}
    for member in universe.members:
        excd = supported.get(member.symbol)
        if excd is None:
            excluded[member.instrument_id] = (
                f"명부가 거래소를 정하지 않았다 — {unsupported[member.symbol]}"
                if member.symbol in unsupported
                else "명부에 없다(상장 폐지·명부 필터 밖)"
            )
        elif excd != member.kis_excd:
            excluded[member.instrument_id] = (
                f"거래소 불일치 — 유니버스 {member.kis_excd} · 명부 {excd}"
            )
        else:
            kept.append(member)
    return tuple(kept), excluded


__all__ = [
    "BENCHMARKS_SCHEMA",
    "BENCHMARK_SOURCES",
    "DEFAULT_BENCHMARKS",
    "DEFAULT_REFERENCE_ETFS",
    "DEFAULT_REFERENCE_INDEXES",
    "KIS_EXCD_BY_LISTING",
    "KR_INDEX_BOARDS",
    "KR_SECTOR_INDEX_PREFIX",
    "MASTER_VENUE_LISTING",
    "REFERENCE_ETFS_SCHEMA",
    "REFERENCE_ETF_ROLES",
    "REFERENCE_INDEXES_SCHEMA",
    "SCHEMA",
    "US_DEFAULT_UNIVERSE",
    "US_KIS_EXCD",
    "US_MASTER_SCHEMA",
    "Benchmark",
    "Universe",
    "UniverseError",
    "UniverseMember",
    "UsMasterRoster",
    "kis_excd_of_listing",
    "kis_excd_of_master_venue",
    "latest_valid",
    "load_benchmarks",
    "load_reference_etfs",
    "load_reference_indexes",
    "load_universe",
    "load_us_master_roster",
    "resolve_universe_path",
    "restrict_to_master",
    "us_today",
]
