"""참조 데이터 작업(reference-data)의 공용 틀 — 경로 · 로그 · 자격 이름 읽기 · 원자 쓰기 · 종료 코드.

이 폴더의 작업들(`symbol_dictionary` · `sector_etf_holdings` · `investor_flow` · `core_screen` · `tag_edge` ·
`open_gap_series`)은 **생산자**다(지평 점수 작업 `analysis_scores` 는 Rust `stock-analysis scores` 로 옮겨
`scripts/ops/bin/analysis-scores.cmd` 가 부른다 — 이 틀을 쓰지 않는다): 매매 권한이 없고(선정·사이징·진입·발주 0),
러너·집행 DB 에 쓰지 않으며, 퇴역 모듈(`legacy_retirement.RETIRED_MODULES`)을 import 하지 않는다.
전환(cutover) 뒤에도 돈다 — 인터프리터는 저장소 venv 밖(`C:\\stock\\venv-desk`, `PYTHONPATH=<repo>\\python;<repo>`).

규칙(한 곳에서):

* 데이터 루트 = ``--data-root``(기본 ``<repo>/data``). 테스트는 임시 폴더를 준다 — 실제 ``data/`` 에 쓰지 않는다.
* 로그 = ``<data-root>/state/logs/<job>/<market>-<그 시장 현지 날짜>.log``(줄마다 UTC 시각, 추가 쓰기).
* 자격 = ``--env-file`` 을 주면 **그 파일에서 필요한 이름만** 읽는다(`KIS_QUOTE_*` 와 계좌 가드가 봐야 하는
  이름). 값은 로그·출력 어디에도 없다. 주문 키(`KIS_APP_KEY` …)는 읽지 않는다.
  같은 규칙의 원본 = `scripts/ops/ingest_daily.py::read_env_file`(그 스크립트는 lake 의존을 끌어와서 여기서
  import 하지 않는다 — 규칙은 같다).
* 쓰기 = `stockbot.shared.utils.atomic_json.write_json`(같은 폴더 임시 파일 → 교체).
* 종료 코드 = 0 성공 · 1 사용법/입력 · 2 원천(provider) 실패 · 3 부분(일부 결손) · 4 쓰기 실패.
"""

from __future__ import annotations

import os
import sys
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

REPO = Path(__file__).resolve().parents[3]
for _path in (REPO / "python", REPO, Path(__file__).resolve().parent):
    if str(_path) not in sys.path:
        sys.path.insert(0, str(_path))

from _logkeep import prune_dated_logs  # noqa: E402

# `scripts/ops` (the Toss store reader) after everything else: its scripts must not shadow ours.
if str(Path(__file__).resolve().parents[1]) not in sys.path:
    sys.path.append(str(Path(__file__).resolve().parents[1]))
from toss_holdings import TossHoldings, read_toss_holdings, store_path  # noqa: E402

EXIT_OK = 0
EXIT_USAGE = 1
EXIT_SOURCE = 2
EXIT_PARTIAL = 3
EXIT_WRITE = 4

MARKET_TZ: dict[str, str] = {"KR": "Asia/Seoul", "US": "America/New_York"}

#: quote-split 이름(`stockbot_io.providers.kis.QuoteCredentials.from_env` 가 읽는 넷).
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)


def timed_out_lines(exc: BaseException) -> list[str]:
    """시간 초과로 끊긴 하위 명령이 그때까지 낸 출력(stdout 다음 stderr)의 줄 — 끊긴 회차도 왜 느렸는지(통신 실패 원문 등)가
    job 로그에 남는다(10-19·10-20 DART 작업은 7,200 s 초과로 출력이 통째로 버려졌다)."""
    lines: list[str] = []
    for part in (getattr(exc, "stdout", None), getattr(exc, "stderr", None)):
        if isinstance(part, bytes):
            part = part.decode("utf-8", errors="replace")
        if part:
            lines.extend(part.splitlines())
    return lines


def default_data_root() -> Path:
    return REPO / "data"


def local_date(market: str, now: datetime) -> str:
    """그 시장 현지 날짜(YYYY-MM-DD)."""
    return now.astimezone(ZoneInfo(MARKET_TZ[market])).date().isoformat()


def utc_iso(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).isoformat().replace("+00:00", "Z")


class JobLog:
    """줄마다 UTC 시각을 붙여 파일에 추가하고 같은 줄을 표준 출력에도 낸다."""

    def __init__(self, data_root: Path, job: str, market: str, now: datetime) -> None:
        self.path = data_root / "state" / "logs" / job / f"{market}-{local_date(market, now) if market in MARKET_TZ else now.astimezone(UTC).date().isoformat()}.log"
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self._job = job
        # 하루 한 파일이 회전이다 — 90일 넘은 날짜 로그만 지운다(`_logkeep.py`).
        prune_dated_logs(self.path.parent, now.astimezone(UTC).date())

    def __call__(self, message: str) -> None:
        stamp = datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
        lines = [f"{stamp} [{self._job}] {part}" for part in message.rstrip("\n").splitlines() or [""]]
        with open(self.path, "a", encoding="utf-8") as handle:
            handle.write("\n".join(lines) + "\n")
        print("\n".join(lines))


def read_env_names(path: Path, names: Sequence[str]) -> dict[str, str]:
    """`KEY=VALUE` 줄에서 `names` 에 있는 이름만. 따옴표 한 겹은 벗긴다. 값은 돌려주기만 한다."""
    wanted = set(names)
    found: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        text = line.strip()
        if not text or text.startswith("#") or "=" not in text:
            continue
        if text.startswith("export "):
            text = text[len("export "):].lstrip()
        key, _, value = text.partition("=")
        key = key.strip()
        if key not in wanted:
            continue
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
            value = value[1:-1]
        found[key] = value
    return found


def quote_environ(env_file: str | None, log: Callable[[str], None]) -> dict[str, str]:
    """프로세스 환경 + (주면) env 파일의 quote 이름. 계좌 가드 이름도 함께 읽어 가드가 보게 한다."""
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS

    env = dict(os.environ)
    if env_file:
        loaded = read_env_names(Path(env_file), [*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS])
        env.update(loaded)
        log(f"env-file 에서 가져온 이름: {sorted(loaded)}")
    return env


def build_quote_client(environ: Mapping[str, str], data_root: Path, *, http: Any = None):
    """계좌 없는 KIS 시세 전용 클라이언트(`stockbot_io.providers.kis.KisQuoteClient`).

    `http` 를 주지 않으면 httpx 클라이언트를 만든다. 토큰 캐시는 레거시와 같은 자리
    (``<data-root>/state``)를 같은 형식으로 쓴다 — 발급 한도를 두 코드가 나눠 쓰기 때문이다.
    """
    import httpx
    from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials

    credentials = QuoteCredentials.from_env(environ)
    return KisQuoteClient(
        credentials,
        http if http is not None else httpx.Client(),
        token_cache_dir=data_root / "state",
    )


class QueryAdapter:
    """`stockbot` 공급자 함수가 부르는 ``client.query(tr_id=, path=, params=)`` 모양을
    `KisQuoteClient.get(path, tr_id, params)` 에 잇는다(시세 TR 만 — 클라이언트가 강제한다)."""

    def __init__(self, client: Any) -> None:
        self._client = client

    def query(self, *, tr_id: str, path: str, params: Mapping[str, str]) -> dict[str, Any]:
        return self._client.get(path, tr_id, params)


def write_json(path: Path, payload: Mapping[str, Any], *, compact: bool = False) -> None:
    """원자 쓰기(같은 폴더 임시 파일 → 교체 · NaN/Inf → null). ``compact`` = 들여쓰기 없음(큰 파일)."""
    from stockbot.shared.utils.atomic_json import write_json as _write

    _write(path, dict(payload), indent=None if compact else 2)


def read_json(path: Path) -> Any | None:
    """없거나 못 읽으면 None(손상은 호출자가 사유로 적는다 — 여기서는 구분하지 않는다)."""
    import json

    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


_CALENDARS = {"KR": "XKRX", "US": "XNYS"}


def completed_sessions(
    market: str, now: datetime, *, settle_minutes: int, lookback_days: int = 20
) -> list[tuple[str, datetime, datetime]]:
    """마감 + ``settle_minutes`` 가 지난 거래일(오름차순) — ``(YYYY-MM-DD, 개장 UTC, 마감 UTC)``.

    달력 = `exchange_calendars`(XKRX · XNYS, 조기폐장 포함). 끝나지 않은 세션·정산 전 세션은 넣지
    않는다 — 그날 값은 아직 확정이 아니다(미확정 봉·미확정 수급을 과거 사실로 쓰지 않는다).
    """
    from datetime import timedelta

    import exchange_calendars as xc

    calendar = xc.get_calendar(_CALENDARS[market])
    end = now.astimezone(ZoneInfo(MARKET_TZ[market])).date()
    start = end - timedelta(days=lookback_days)
    out: list[tuple[str, datetime, datetime]] = []
    for session in calendar.sessions_in_range(start.isoformat(), end.isoformat()):
        open_ = calendar.session_open(session).to_pydatetime()
        close = calendar.session_close(session).to_pydatetime()
        if close + timedelta(minutes=settle_minutes) <= now:
            out.append((session.date().isoformat(), open_, close))
    return out


def session_now(market: str, now: datetime) -> tuple[str, datetime, datetime] | None:
    """지금이 그 시장 정규장 안이면 ``(날짜, 개장, 마감)``, 아니면 None."""
    import exchange_calendars as xc

    calendar = xc.get_calendar(_CALENDARS[market])
    today = now.astimezone(ZoneInfo(MARKET_TZ[market])).date().isoformat()
    if not calendar.is_session(today):
        return None
    open_ = calendar.session_open(today).to_pydatetime()
    close = calendar.session_close(today).to_pydatetime()
    return (today, open_, close) if open_ <= now < close else None


def held_symbols(data_root: Path) -> TossHoldings:
    """Toss 실계좌에서 보이는 종목(보유 + 주문 원장) — 시장별.

    원천 = ``<data-root>/state/toss_account.sqlite``(``stock-broker-view`` 의 정본, 읽기 전용 ``mode=ro``) 의
    최신 스냅샷 ``positions[].{symbol, market}`` 과 ``orders`` 의 ``{symbol, currency}``(KRW → KR · USD → US) —
    ``scripts/ops/toss_holdings.py``. 2026-09-29 에 멈춘 ``external_broker_snapshot.json``·``toss_orders/*.json``
    는 더 읽지 않는다. 못 읽으면 빈 집합이 아니라 ``NOT_READY`` + 사유(호출자가 로그·문서에 남긴다).
    판단이 아니라 "사전·수급이 덮어야 할 종목" 목록이다.
    """
    return read_toss_holdings(store_path(data_root))


def runner_universe_us() -> tuple[str | None, list[str]]:
    """러너 미장 유니버스(`stockbot_io.universe` 기본 파일) — ``(판본, 심볼)``. 못 읽으면 ``(None, [])``."""
    try:
        from stockbot_io.universe import load_universe

        universe = load_universe()
    except Exception:
        return None, []
    return universe.ref, [member.symbol.upper() for member in universe.members]


def analysed_symbols(data_root: Path, market: str) -> set[str]:
    """분석 정본이 있는 종목(분석 lake ``analysis_deep`` — ``CompanyAnalysisStore.index``)."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    return {item["symbol"] for item in CompanyAnalysisStore(data_root / "observe").index(market)}
