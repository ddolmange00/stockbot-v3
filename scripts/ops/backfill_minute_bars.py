#!/usr/bin/env python3
"""과거 1분봉 채움 — 고른 종목의 최근 N 거래일 `M1` 을 KIS 분봉 조회로 받아 lake 에 넣는다.

    <python> scripts/ops/backfill_minute_bars.py --market KR|US --lake-root data/lake/canonical \\
        --state-dir data/state --env-file env/trade.env [--sessions 20] [--to YYYY-MM-DD] \\
        [--symbols A,B] [--top-turnover N] [--watchlist FILE] [--holdings FILE] [--hot-demand FILE] \\
        [--roster FILE] [--chunk-symbols 50] [--pause-seconds 0.05] [--revise] [--no-extended] [--dry-run] \
        [gc 인자]

왜: lake 에는 분봉이 없다. 장중 수집기(`stock-stream`)는 HOT 구독 종목(웹소켓 용량 안의 몇 종목)의 **1초봉**
(`bars/market=<M>/tf=S1/date=<D>/bucket=<NN>`)만 쓰고, 러너가 그 1초봉에서 만드는 `M1`·`M5`… 는 메모리 안의
파생 lane 이지 lake 에 쓰이지 않는다. 종목분석 분봉 차트·장중 복기에는 후보·보유·관심·거래대금 상위의 과거
분봉이 필요하다 — 이 작업이 KIS 분봉 조회로 채우고, 작은 `--sessions`(1~2)로 장 마감 뒤 매일 돌리면 이어서
쌓는다(1초봉 테이프를 분봉으로 옮기는 두 번째 원천을 만들지 않는다 — 같은 봉을 두 원천이 쓰면 값이 조금만
달라도 `merge_with_committed` 가 충돌로 거부한다).

lake 자리(`stock_domain::lake::bars_period` — 분 단위 timeframe 은 **날 파티션**):
``<lake-root>/bars/market=<M>/tf=M1/date=<YYYY-MM-DD>/``(버킷 없음, 그 시장 현지 거래일). 행 = `bars.v1` 14 열,
`ts_ns` = 봉 **시작**(KR KST · US ET 벽시계), 가격은 행마다의 `price_scale`(KR 0 · US 대개 4),
`turnover` = 그 분 거래대금(KR = 그날 누적 차분 · US = ``eamt``) — 평균가가 봉의 저가~고가 밖이면 없음 +
`DEGRADED`(US 도 같은 규칙 하나 — 2026-10-05 전에는 US 분봉을 전부 `DEGRADED` 로 썼다). 날마다
``coverage:M1:<날>:<원천>:LISTED:<n>:<sha16>``(그날 끝까지 받은 종목) 표지. 정규장 = 개장~마감 분 **포함**
(KR 15:30 종가 단일가, US 16:00:00 종가 크로스 · 조기 마감 13:00:00 — 마감은 달력이 거래일마다 준다).

장전·장후 분봉(KR KRX 애프터마켓 15:30 뒤~20:00, US 04:00~09:30 · 마감 뒤~20:00 ET)은 **다른 dataset**
``<lake-root>/bars_ext/market=<M>/tf=M1/date=<D>/``(`stock_domain::lake::bars_ext_partition`)에 같은 열·같은
PIT·revision 규칙으로 쓴다 — `bars` 분봉은 모든 reader 가 정규장으로 읽는다. 장전과 장후를 **둘 다** 끝까지
받은 종목·날만 쓰고(장후는 그날 20:00 뒤에 받아야 끝이다), 받았는데 체결이 없던 종목은
``bar-status:M1:<날>:NO_TRADE:<종목>``(알려진 0)이다. 그날 연장 시간 행이 한 종목도 없으면 lake 가 빈 커밋을
받지 않으므로 상태도 남지 않는다(모름). 장 구분 규칙은 `stockcore.minute_session` 하나다. KR 은 J(KRX)만 —
NXT 는 다른 시장이라 받지 않는다. ``--no-extended`` = 정규장만.

종목 고르기(합집합, 순서 = 적힌 순): ``--symbols`` · ``--holdings``(``toss_account.sqlite`` = Toss 계좌 정본의
보유·주문 종목, 읽기 전용, 못 읽으면 NOT_READY 로그 / `manual_positions.json` 의 records / 멈춘
`external_broker_snapshot.json` 의 positions — 그 시장 것만) · ``--watchlist``(`watchlist.json` 의 active 기록) ·
``--hot-demand``(러너의 ``hot_demand.v1.json``, 반복 — 장중에 필요한 집합 = 보유·주문·대기 진입·시나리오 준비
후보, 보유·주문·대기 진입 먼저; 공용 판독 ``stockbot_io.hot_demand``: 낡은 문서도 따르고 그 사실과 문서의
``produced_at``(as-of)을 로그에 남긴다. 멈춘 구 스캔 후보 파일은 읽지 않는다 — 리드 6e 2026-10-14) ·
``--universe-file``(러너가 읽는
`stockbot_universe.v1` 유니버스 파일의 members — 러너의 장중 레인 시드가 이 종목들의 분봉을 읽는다) ·
``--top-turnover N``(lake D1 의 마지막 거래일 거래대금 상위 N, HEALTHY 행). 파일은 읽기만 하고 심볼 칸 말고는 옮기지 않는다.

이어 하기 = lake 자체: 그날 `bars` 파티션에 그 종목 행이 있고 (연장 시간을 쓰면) `bars_ext` 에 행이나
`NO_TRADE` 가 있으면 부르지 않는다. 한쪽만 없으면 그날을 다시 받아 없는 쪽만 쓴다. 받은 날이 끝까지 오지
않았으면(쪽 상한·호출 실패) 그날은 쓰지 않는다 — 반쪽 하루를 온전한 하루처럼 쓰지 않는다.

``--revise`` = 이미 있는 종목·날도 다시 받아 두 dataset 에 다시 낸다. lake 병합 규칙(`merge_with_committed`)대로
같은 값은 그대로(첫 `pit_available_at_ns` 유지), 값이나 품질이 다르면 기존 행은 바이트 그대로 두고
`revision + 1` 행을 덧붙이며, 없던 봉(예: 2026-10-05 전에 버려진 US 16:00 행)은 새 행이다. 2026-10-05 전의
US 분봉은 품질만 다른 정정이 분마다 하나씩 붙는다(파티션이 대략 두 배) — 그것이 lake 의 규칙이다.

호출(2026-09-27 실측): KR = 종목·거래일마다 ≈ 6콜(``FHKST03010230``, 120행/콜, 20:00 앵커부터 — 장후 포함).
US = 종목마다 최신부터 거슬러 연장 시간 포함 하루 ≈ 8쪽(``HHDFS76950200``), 가장 이른 날의 장전까지 받으려고
그 앞 날짜에 닿을 때까지 — 깊이 약 20거래일, 그보다 긴 `--sessions` 는 받을 수 없는 날이 `incomplete` 로
남는다. 한 프로세스의 호출 간격은 `KisQuoteClient`(0.07초)가 지킨다.

**구조적으로 분봉이 없는 날(리드 2026-10-07)** — 그 세션의 일봉 보드가 lake 에 있을 때만(그날 일봉 종목 ≥
:data:`BOARD_MIN_INSTRUMENTS`; 국장 일봉은 다음 날 아침에 들어오므로 저녁 정기 실행의 그날은 판정하지 않고 지금처럼
부른다) 그날 일봉으로 판정해 부르지 않는다: 일봉이 없거나 거래량 0 이면 그 종목의 첫 일봉(창 앞
:data:`LISTING_LOOKBACK_DAYS` 일부터) 전 = ``structural_prelisting``(상장 전), 그 밖에 일봉이 거래량 0 봉이거나
``NO_TRADE`` 를 말하면 = ``structural_no_trade``(거래정지·무거래), 일봉이 봉도 ``NO_TRADE`` 도 말하지 않으면(국장 = KRX 보드
전체가 그 종목을 싣지 않은 날 — 상장폐지·정리매매 끝·상장 정지, `stockcore.bars_day_states` 의 ``missing``) =
``structural_off_board``(T4.6 2026-10-18: 10-07 196490 · 10-12 005030·472230·473050 · 10-13 469900 · 10-15 005110 이
그 꼴 — 그날부터 보드에 없다, 전에는 거래정지와 한 칸이었다).
셋은 요약에 따로 세고 종료코드를 바꾸지 않는다. 일봉 거래량 > 0 인데 분봉을 끝까지 받지 못한 날 =
``incomplete``(진짜 결손) — 종료코드 4 다. 2026-10-07 실측: 1,500종목 × 30세션의 불완전 557 이 모두 상장 전·거래정지·
무거래였다(진짜 결손 0).

**닫힌 종목(T4.6, 2026-10-18)** — 고른 목록(월 판본 유니버스 등)은 그 뒤 닫힌 종목을 담고 있다(@2026-10-06 판본의
QRVO·BLFS·WBD·PSKY·CCO). 그래서 고른 종목 × 창의 세션마다 커밋된 symbol master(``--symbol-master``, 기본 = ``--lake-root``)를
**이 실행 시작 시각에 알려진 대로**(사건의 ``available_at``·``ingested_at`` ≤ 시작, `stockcore.symbol_listing_states`)
그 세션 마감 직전 시각에 묻는다. ``CLOSED``(폐지 사건으로 닫힘 — SEC 8-K·Form 25·명부 이틀 부재·KRX 보드 등장 원장)와
``CONTINUED``(같은 종목이 다른 티커로 이어짐 — PSKY → SKYD)는 부르지 않고 ``closed`` 로 세며 근거(사건 종류·원천·
``available_at``)를 ``closed_evidence`` 에 남긴다 — 종료코드를 바꾸지 않는다. 후속 티커는 부르지 않는다(유니버스가 고른 것은
옛 티커다 — 판본의 몫). 명부(``us_universe_master.json``)에 KIS 거래소가 없는 종목은 창의 모든 세션이 닫혔으면
``closed`` 이고, 닫히지 않은 세션마다 원장이 ``OPEN`` 이며 그 상장소의 KIS 코드가 하나로 정해지면(명부와 같은 표
`stockbot_io.universe.kis_excd_of_master_venue` — TXSE = ``AMS``, BATS·ARCA 는 실측 확인 종목만) **원장의 상장소로
부른다**(``master_venues`` — 명부 필터가 바뀌어 빠졌거나 명부의 상장소 표기가 표 밖인데 원장은 상장소를 아는 종목;
2026-10-08 TCBI NAS→TXSE 이전 날의 ``unsupported`` 가 그 꼴이었다). 그 밖은 지금처럼
``unsupported``(종료코드 4)이고 원장의 말(``ENDED_UNSTATED`` · ``UNKNOWN`` · 코드 없는 상장소 · 창 안에서 코드가 갈림 …)을
``unsupported_states`` 에 남긴다. 원장을 읽지 못하면 아무것도 닫혔다고 하지 않고 원장의 상장소로도 부르지 않는다(로그 +
요약 ``listing_states``) — 모름을 열림이나 닫힘으로 바꾸지 않는다.

**판정 보류(T4.6, 2026-10-18)** — 그날 일봉 보드가 아직 lake 에 없는데(국장 저녁 정기 실행 — 보드는 다음 날 08:15)
원천이 그날 행을 하나도 주지 않은 종목·날(``SOURCE_EMPTY``·``SOURCE_NO_ROWS_FOR_DAY``, 결손 장부의 ``SOURCE_PENDING_RECHECK``)은
거래정지인지 결손인지 아직 판정할 수 없다. 그것은 ``incomplete`` 가 아니라 ``pending_judgement`` 로 세고 종료코드를
바꾸지 않으며, 장부에 ``deferred`` 로 적어 다음 거래일 09:35 재확인(``--recheck-incomplete``, `bin/minute-kr-recheck.cmd`)이
보드로 판정한다: 거래정지·보드 밖·상장 전 = 장부 원인 ``STRUCTURAL_*``(종료코드 0) · 닫힌 종목 = ``LISTING_CLOSED`` ·
끝까지 받음 = ``SOURCE_LATE_FILL`` · 그날 거래했는데 아직 없음 = ``SOURCE_PERMANENT_GAP``(``incomplete``, 종료코드 4).
재확인 시각이 지났는데 어느 실행도 판정하지 않은 보류 항목은 그 뒤 첫 실행이 ``RECHECK_MISSED`` 로 닫고 한 번 종료코드
4 로 드러낸다(``recheck_missed``) — 재확인이 돌지 않아도 결손이 숨지 않는다. ``PAGE_LIMIT`` 처럼 수집 쪽 사유, 보드가 있는
날의 결손은 보류하지 않는다(그날 바로 4). 2026-10-07~16 저녁 실측: 결손 22 종목·날(하루 2~5)이 모두 다음 날 보드에서
``NO_TRADE``(16) 이거나 보드 밖(6)이었다.

**원주가 대조(SB-43, 리드 2026-10-13)** — KIS 분봉 이력(``FHKST03010230``)에는 수정/원주가 선택이 없어서, 나중에
분할·병합이 있었던 종목의 지난 날을 받으면 받는 시점 기준 수정가가 온다(2026-10-05 백필: 004920 08-21 9,240 vs KRX 924).
그래서 KR 은 커밋 전에 종목·날마다 받은 정규장 마지막 봉을 lake `D1` 의 원주가 일봉(:data:`RAW_DAILY_SOURCES`)과
대조한다: 마지막 봉이 마감 봉(종가 단일가)이면 종가가 같아야 하고, 아니면 그날 [저가, 고가] 안이어야 한다. 어긋난
종목·날은 쓰지 않고 ``basis_mismatch`` 로 세며 종료코드는 4 다. 그날 원주가 일봉이 아직 없으면(국장 일봉은 다음 날
아침) 대조하지 않는다 — 그날·다음 날 받은 분봉은 그 사이 기업행위가 없어 기준이 같다. 이미 쓰인 행의 보정은
`scripts/ops/repair_minute_basis.py`.

잠금 = ``<state-dir>/backfill_minute.<M>.lock``. 로그 = ``<state-dir>/logs/backfill_minute/<M>-<실행일>.log``.
종료코드: 0 = 고른 종목·날을 모두 받았거나 이미 있거나 구조적으로 없거나(상장 전·거래정지·보드 밖) 원장이 닫혔다고
말하거나 다음 재확인으로 판정을 미뤘다 · 2 = provider(처음 연속 실패 = 자격·네트워크) · 3 = lake · 4 = 진짜 이상만 —
남은 종목·날(호출 실패·반쪽 하루·거래한 날의 분봉 없음·깊이 밖이라 장전/장후를 끝까지 못 받음 — 그날 장후가 아직
끝나지 않은 것은 남은 것이 아니라 다음 실행의 몫이다)·원주가 대조 실패·명부에도 원장에도 쓸 수 있는 거래소가 없는
종목·판정 시각이 지나도록 판정되지 않은 보류 · 1 = 사용법·달력·잠금·자격 파일.
판단 권한 0. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Mapping, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import backfill_us_daily  # noqa: E402  (같은 폴더 — US 명부의 KIS 거래소 표)
import httpx  # noqa: E402
import ingest_daily  # noqa: E402
import stockcore  # noqa: E402
import toss_holdings  # noqa: E402  (같은 폴더 — Toss 계좌 정본 toss_account.sqlite 읽기 전용)
from stockbot_io.hot_demand import read_hot_demand  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.manifest import (  # noqa: E402
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from stockbot_io.normalize.bars import (  # noqa: E402
    BarConflictError,
    call_kernel,
    coverage_marker,
    listed_scope,
)
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    QuoteCredentials,
)
from stockbot_io.providers.kis_minute import (  # noqa: E402
    KR_SOURCE,
    PROVIDER_VERSION,
    TIMEFRAME,
    US_SOURCE,
    KisMinuteHistory,
    MinuteDay,
)
from stockbot_io.universe import (  # noqa: E402
    UniverseError,
    kis_excd_of_master_venue,
    load_benchmarks,
    load_reference_etfs,
    resolve_universe_path,
)

WRITER_ID = "stockbot_io.minute_backfill"
TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
SOURCE = {"KR": KR_SOURCE, "US": US_SOURCE}
MAX_SESSIONS = 250
EXIT_USAGE = 1
EXIT_OK = ingest_bars.EXIT_OK
EXIT_PROVIDER = ingest_bars.EXIT_PROVIDER
EXIT_LAKE = ingest_bars.EXIT_LAKE
EXIT_PARTIAL = ingest_bars.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}
ABORT_AFTER_FAILURES = 5
#: 원주가 대조의 기준 일봉 원천(SB-43) — 시장별. US 는 원주가 일봉 원천이 정해지지 않아 대조하지 않는다([U]).
RAW_DAILY_SOURCES = {"KR": frozenset({"krx_openapi"})}
#: 원장이 "그 세션에 이 티커는 상장돼 있지 않다"고 말하는 상태(`stock_symbol::state::ListingState::is_closed`).
CLOSED_STATES = frozenset({"CLOSED", "CONTINUED"})
#: symbol master 에 분봉 원천의 티커를 묻는 provider id(KIS 명명 — 원장의 listing 창이 이 provider 다).
SYMBOL_PROVIDER = "kis"


def raw_daily_refs(lake_root: Path, market: str, day: date) -> dict[str, tuple[int, int, int, int]]:
    """그날 원주가 일봉: 종목 → (종가, 고가, 저가, price_scale) — lake `D1` 의 :data:`RAW_DAILY_SOURCES` 행만."""
    sources = RAW_DAILY_SOURCES.get(market)
    if not sources:
        return {}
    # In Rust over the month partition's Arrow columns (`stockcore.bars_day_refs`) — the whole month as
    # Python dicts was ~53k KR rows for one day's references (lead 46 2026-10-13 inventory #2).
    start = datetime(day.year, day.month, day.day, tzinfo=TZ[market])
    end = start + timedelta(days=1)
    return dict(
        stockcore.bars_day_refs(
            str(lake_root), market, "D1", day.isoformat(), sorted(sources),
            int(start.timestamp()) * 1_000_000_000, int(end.timestamp()) * 1_000_000_000,
        )
    )  # fmt: skip


def basis_mismatch(rows: Sequence[Mapping[str, Any]], ref: tuple[int, int, int, int], close_ns: int) -> str | None:
    """받은 정규장 마지막 봉이 원주가 일봉과 어긋나면 사유, 맞으면 None (모듈 문서 "원주가 대조")."""
    if not rows:
        return None
    last = max(rows, key=lambda r: r["ts_ns"])
    close, high, low, scale = ref
    if last["price_scale"] != scale:
        factor = 10 ** (last["price_scale"] - scale) if last["price_scale"] > scale else None
        if factor is None:
            return f"price_scale {last['price_scale']} < D1 {scale}"
        close, high, low = close * factor, high * factor, low * factor
    got = last["close"]
    if last["ts_ns"] == close_ns:
        return None if got == close else f"마감 봉 종가 {got} ≠ 원주가 일봉 {close} (비 {got / close:.4f})"
    return None if low <= got <= high else f"마지막 봉 종가 {got} 이 원주가 일봉 [{low}, {high}] 밖 (비 {got / close:.4f})"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_minute_bars.py",
        description="고른 종목의 최근 N 거래일 1분봉을 lake(tf=M1, 날 파티션)에 채운다(없는 종목·날만)",
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--state-dir", required=True)
    parser.add_argument("--env-file", default=None, help="자격 파일(KIS_QUOTE_* 이름만 읽는다)")
    parser.add_argument("--token-cache-dir", default=None, help="KIS 토큰 캐시(생략 = --state-dir)")
    parser.add_argument("--sessions", type=int, default=20, help=f"최근 거래일 수(기본 20, 1..{MAX_SESSIONS})")
    parser.add_argument("--to", default=None, help="마지막 거래일(그 시장 현지, 생략 = 마감된 최근 거래일)")
    parser.add_argument("--settle-minutes", type=int, default=30)
    parser.add_argument("--symbols", default=None, help="쉼표 구분 종목")
    parser.add_argument("--top-turnover", type=int, default=0, help="lake D1 마지막 거래일 거래대금 상위 N")
    parser.add_argument("--watchlist", default=None, help="watchlist.json(active 기록)")
    parser.add_argument(
        "--holdings",
        action="append",
        default=[],
        help="보유: data/state/toss_account.sqlite(Toss 계좌 정본, 읽기 전용) · manual_positions.json "
        "(external_broker_snapshot.json 은 2026-09-29 에 멈췄다), 반복"
    )
    parser.add_argument(
        "--hot-demand",
        action="append",
        default=[],
        help="러너 hot_demand.v1.json(반복) — 보유·주문·대기 진입·시나리오 준비 후보, 그 시장 것만",
    )
    parser.add_argument(
        "--universe-file",
        action="append",
        default=[],
        help="러너 유니버스 파일(stockbot_universe.v1)의 members, 그 시장 것만 · 반복",
    )
    parser.add_argument("--roster", default=None, help="US: 명부(기본 <state-dir>/us_universe_master.json)")
    parser.add_argument("--max-symbols", type=int, default=0, help="고른 종목 수 상한(0 = 없음)")
    parser.add_argument("--chunk-symbols", type=int, default=50, help="이만큼 받을 때마다 커밋")
    parser.add_argument("--pause-seconds", type=float, default=0.05, help="종목 사이 쉼")
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument(
        "--recheck-incomplete",
        action="store_true",
        help="결손 장부(<state-dir>/backfill_minute/incomplete.<M>.json)의 판정 전 종목·날만 다시 받는다 — 다음 날 09:35"
        " 재실행용(--sessions/--to·종목 출처는 쓰지 않는다)",
    )
    parser.add_argument(
        "--revise",
        action="store_true",
        help="이미 있는 종목·날도 다시 받아 커밋한다(값·품질이 다르면 lake 규칙대로 다음 revision)",
    )
    parser.add_argument(
        "--no-extended",
        action="store_true",
        help="장전·장후 분봉(bars_ext)을 받지도 쓰지도 않는다(정규장만)",
    )
    parser.add_argument(
        "--symbol-master",
        default=None,
        help="닫힌 종목을 묻는 symbol master 의 lake 루트(생략 = --lake-root)",
    )
    parser.add_argument(
        "--symbol-provider",
        default=SYMBOL_PROVIDER,
        help=f"symbol master 의 listing provider id(기본 {SYMBOL_PROVIDER})",
    )
    add_gc_arguments(parser)
    return parser


# ── 종목 고르기 ────────────────────────────────────────────────────────────


def _is_symbol(market: str, text: str) -> bool:
    if market == "KR":
        return len(text) == 6 and text.isalnum()
    return bool(text) and len(text) <= 10 and text.replace(".", "").replace("-", "").isalnum() and not text.isdigit()


def _read(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def watchlist_symbols(path: Path, market: str) -> list[str]:
    doc = _read(path)
    records = doc.get("records") if isinstance(doc, dict) else None
    out: list[str] = []
    for record in (records or {}).values() if isinstance(records, dict) else []:
        if not isinstance(record, dict) or not record.get("active"):
            continue
        symbol = str(record.get("symbol") or "").strip().upper()
        if _is_symbol(market, symbol):
            out.append(symbol)
    return out


def universe_symbols(path: Path, market: str) -> list[str]:
    """`stockbot_universe.v1` members of ``market`` — the runner's own universe file (a shadow_config FILE source),
    or of the version valid today in a versions folder (`data/state/us_universe`, `resolve_universe_path`)."""
    path = resolve_universe_path(path)
    doc = _read(path)
    if not isinstance(doc, dict) or doc.get("schema") != "stockbot_universe.v1":
        raise ValueError(f"{path}: not a stockbot_universe.v1 document")
    if doc.get("market") != market:
        raise ValueError(f"{path}: the universe's market {doc.get('market')!r} is not {market}")
    out: list[str] = []
    for member in doc.get("members") or []:
        symbol = str(member.get("symbol") or "").strip().upper() if isinstance(member, dict) else ""
        if _is_symbol(market, symbol):
            out.append(symbol)
    return out


def holding_symbols(path: Path, market: str) -> list[str]:
    """`external_broker_snapshot.json` positions · `manual_positions.json` records — 심볼·시장 칸만."""
    doc = _read(path)
    rows: list[Any] = []
    if isinstance(doc, dict):
        if isinstance(doc.get("positions"), list):
            rows = doc["positions"]
        elif isinstance(doc.get("records"), dict):
            rows = list(doc["records"].values())
    out: list[str] = []
    for row in rows:
        if not isinstance(row, dict) or str(row.get("market") or "").upper() != market:
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if _is_symbol(market, symbol):
            out.append(symbol)
    return out


def top_turnover(lake_root: Path, market: str, count: int, end: date) -> list[str]:
    """lake D1 에서 `end` 이하 마지막 거래일의 거래대금 상위(HEALTHY). 기준지수 id 는 종목 꼴이 아니라 빠진다.

    파티션 읽기와 순위(그 거래일 종목별 최고 revision 의 거래대금, 큰 순 · 같으면 심볼 순)는 Rust 다
    (`stock_data::bars_ingest::scan::turnover_ranking`) — 한 달 보드를 파이썬 dict 로 읽지 않는다."""
    limit_ns = int(datetime(end.year, end.month, end.day, 23, 59, tzinfo=TZ[market]).timestamp()) * 10**9
    for month_back in range(3):
        anchor = (end.replace(day=1) - timedelta(days=31 * month_back)).replace(day=1)
        ranked = stockcore.bars_turnover_ranking(str(lake_root), market, "D1", anchor.isoformat(), limit_ns)
        if ranked is None:
            continue
        return [symbol for symbol, _value in ranked if _is_symbol(market, symbol)][:count]
    return []


def pick_sessions(now_ns: int, market: str, sessions: int, to: str | None, settle_ns: int, calendar) -> list[date]:
    today = datetime.fromtimestamp(now_ns / 1e9, TZ[market]).date()
    end = date.fromisoformat(to) if to else today
    start = end - timedelta(days=sessions * 2 + 30)
    done = [day for day, close_ns in calendar(market, start, end) if close_ns + settle_ns <= now_ns]
    if not done:
        raise ValueError(f"{start}~{end} 에 마감된 거래일이 없다")
    return done[-sessions:]


def close_labels(market: str, window: list[date], calendar) -> dict[date, str]:
    """거래일 → 그날 정규장 마감의 현지 ``HHMMSS``(달력의 마감 — US 조기 마감 = ``130000``)."""
    closes = {}
    for day, close_ns in calendar(market, window[0], window[-1]):
        if day in window:
            closes[day] = datetime.fromtimestamp(close_ns / 1e9, TZ[market]).strftime("%H%M%S")
    missing = [day for day in window if day not in closes]
    if missing:
        raise ValueError(f"달력이 마감 시각을 주지 않은 거래일: {missing}")
    return closes


def extended_end_ns(market: str, day: date) -> int:
    """그날 연장 시간이 끝나 장후 분봉이 다 나온 시각(20:01 현지)."""
    return int(datetime(day.year, day.month, day.day, 20, 1, tzinfo=TZ[market]).timestamp()) * 1_000_000_000


def held_ext_symbols(lake_root: Path, market: str, day: date) -> set[str]:
    """그날 연장 시간 파티션(`bars_ext`)에 행 또는 `NO_TRADE` 상태가 있는 종목 — 받은 날로 친다."""
    return call_kernel(
        stockcore.bars_instruments, str(lake_root), market, TIMEFRAME, day.isoformat(), extended=True,
        with_no_trade=True,
    )


#: 일봉 종목 수가 이 이상인 날 = 그 세션의 보드가 lake 에 있다(`stock_data::bars_ingest::scan::MIN_RANKED_INSTRUMENTS`).
BOARD_MIN_INSTRUMENTS = 100
#: 상장 전과 거래정지를 가르려고 창 앞에서 더 읽는 일봉 달력 일수.
LISTING_LOOKBACK_DAYS = 120


class DailyPresence:
    """창의 일봉이 분봉에 대해 말하는 것(모듈 문서 "구조적으로 분봉이 없는 날")."""

    def __init__(self, panel: dict[str, Any] | None) -> None:
        #: 보드가 lake 에 있는 세션.
        self.board: set[date] = set()
        #: 종목 → 읽은 범위의 첫 일봉 날.
        self.first: dict[str, date] = {}
        #: (종목, 날) → 일봉 거래량.
        self.volume: dict[tuple[str, date], int] = {}
        #: 보드가 있는 날, 일봉이 봉도 ``NO_TRADE`` 도 말하지 않은 (종목, 날) — `stockcore.bars_day_states` 의 ``missing``.
        self.unstated: set[tuple[str, date]] = set()
        #: 그 진술을 읽지 못한 사유(읽었으면 None) — 못 읽으면 보드 밖을 거래정지와 가르지 않는다.
        self.unstated_error: str | None = None
        if panel is None:
            return
        count: dict[date, int] = {}
        for symbol, bars in panel["bars"].items():
            for key, volume in zip(bars["days"], bars["volume"], strict=True):
                day = date(int(key[:4]), int(key[4:6]), int(key[6:]))
                count[day] = count.get(day, 0) + 1
                self.volume[(str(symbol), day)] = int(volume)
                if str(symbol) not in self.first or day < self.first[str(symbol)]:
                    self.first[str(symbol)] = day
        self.board = {day for day, n in count.items() if n >= BOARD_MIN_INSTRUMENTS}

    def structural(self, symbol: str, day: date) -> str | None:
        """``structural_prelisting`` · ``structural_no_trade`` · ``structural_off_board`` · ``None``(보드가 없어 판정
        못 함, 또는 거래한 날)."""
        if day not in self.board or self.volume.get((symbol, day), 0) > 0:
            return None
        first = self.first.get(symbol)
        if first is not None and day < first:
            return "structural_prelisting"
        if (symbol, day) not in self.volume and (symbol, day) in self.unstated:
            return "structural_off_board"
        return "structural_no_trade"


#: :meth:`DailyPresence.structural` 의 세 갈래 → 결손 장부의 원인 코드(보류한 날을 보드가 판정했을 때).
STRUCTURAL_CAUSES = {
    "structural_prelisting": "STRUCTURAL_PRELISTING",
    "structural_no_trade": "STRUCTURAL_NO_TRADE",
    "structural_off_board": "STRUCTURAL_OFF_BOARD",
}


def daily_presence(
    lake_root: Path,
    market: str,
    window: Sequence[date],
    symbols: Sequence[str] = (),
    labels: Mapping[date, int] | None = None,
) -> DailyPresence:
    """창(과 그 앞 :data:`LISTING_LOOKBACK_DAYS`)의 일봉 — 읽지 못하면 아무것도 판정하지 않는다(지금처럼 부른다).

    보드가 있는 날의 ``symbols`` 중 일봉이 봉도 ``NO_TRADE`` 도 말하지 않은 종목은 `stockcore.bars_day_states`
    (``expected`` = ``symbols``)가 Rust 에서 월 파티션을 한 번씩 읽어 준다. `labels` = 날 → 그날 봉 시각 표지(키가 아니다 —
    ``scan::day_states`` 는 행의 현지 날로 센다)."""
    start = window[0] - timedelta(days=LISTING_LOOKBACK_DAYS)
    panel = call_kernel(
        stockcore.bars_daily_panel, str(lake_root), market, start.isoformat(), window[-1].isoformat()
    )
    presence = DailyPresence(panel)
    days = [day for day in window if day in presence.board]
    if not days or not symbols:
        return presence
    try:
        states = stockcore.bars_day_states(
            str(lake_root), market, [(day.isoformat(), int((labels or {}).get(day, 0))) for day in days],
            expected=sorted(set(symbols)),
        )  # fmt: skip
    except (RuntimeError, ValueError) as exc:
        presence.unstated_error = f"{type(exc).__name__}: {exc}"
        return presence
    for day, (present, missing, _bench) in zip(days, states, strict=True):
        if present:
            presence.unstated.update((str(symbol), day) for symbol in missing)
    return presence


def held_symbols(lake_root: Path, market: str, day: date) -> set[str]:
    """그날 분봉 파티션에 행이 있는 종목(`stock_data::bars_ingest::scan`). 격리된 파일이 있으면 오류."""
    return call_kernel(stockcore.bars_instruments, str(lake_root), market, TIMEFRAME, day.isoformat())


#: 결손(`incomplete`) 원인 코드 — 그날 장 마감 직후 실행과 다음 거래일 :data:`RECHECK_AT` 뒤 재실행을 견준다(리드 46
#: 2026-10-13). 처음 본 결손은 ``SOURCE_PENDING_RECHECK``, 뒤 실행에서 끝까지 받으면 ``SOURCE_LATE_FILL``(원천이 늦게
#: 채웠다), 다음 거래일 09:35 이후에도 못 받으면 ``SOURCE_PERMANENT_GAP``(원천 영구 결손).
CAUSE_PENDING = "SOURCE_PENDING_RECHECK"
CAUSE_LATE_FILL = "SOURCE_LATE_FILL"
CAUSE_PERMANENT = "SOURCE_PERMANENT_GAP"
#: 보류(``deferred``)한 날을 원장이 닫혔다고 말해 판정한 원인(T4.6) — 보드가 판정한 것은 :data:`STRUCTURAL_CAUSES`.
CAUSE_CLOSED = "LISTING_CLOSED"
#: 보류한 날의 재확인 시각이 지났는데 어느 실행도 판정하지 않았다(T4.6) — 그 뒤 첫 실행이 닫고 한 번 4 로 드러낸다.
CAUSE_MISSED = "RECHECK_MISSED"
#: 보드가 오기 전이라 판정을 미룰 수 있는 원천 사유 — 원천이 그날 행을 하나도 주지 않았다(거래정지의 꼴이기도 하다).
#: ``PAGE_LIMIT``(쪽 상한)·``NOT_REACHED_OPEN`` 은 수집 쪽 사유라 미루지 않는다.
DEFERRABLE_REASONS = frozenset({"SOURCE_EMPTY", "SOURCE_NO_ROWS_FOR_DAY"})
#: 다음 거래일의 이 현지 시각 뒤에도 결손이면 영구로 본다.
RECHECK_AT = (9, 35)
#: 판정이 끝난 항목을 장부에 두는 날수.
LEDGER_KEEP_DAYS = 30


class IncompleteLedger:
    """결손 장부 — ``"<종목>:<날>"`` → 처음 본 시각·사유·실행마다의 결과·원인 코드. 원자적으로 쓴다."""

    def __init__(self, path: Path) -> None:
        self.path = path
        self.entries: dict[str, dict[str, Any]] = {}
        if path.exists():
            self.entries = dict(json.loads(path.read_text(encoding="utf-8")).get("entries", {}))

    def pending(self) -> dict[str, set[date]]:
        out: dict[str, set[date]] = {}
        for key, entry in self.entries.items():
            if entry.get("cause") == CAUSE_PENDING:
                symbol, day = key.rsplit(":", 1)
                out.setdefault(symbol, set()).add(date.fromisoformat(day))
        return out

    def observe(self, symbol: str, day: date, complete: bool, reason: str | None, at_ns: int, recheck_ns: int) -> str | None:
        """이번 실행의 결과를 적고 원인 코드를 돌려준다(장부에 없던 완전한 날은 `None`)."""
        key = f"{symbol}:{day.isoformat()}"
        entry = self.entries.get(key)
        if complete:
            if entry is None:
                return None
            entry["runs"].append([at_ns, "COMPLETE"])
            if entry["cause"] == CAUSE_PENDING:
                entry["cause"], entry["resolved_at_ns"] = CAUSE_LATE_FILL, at_ns
            return str(entry["cause"])
        if entry is None:
            entry = self.entries[key] = {"first_seen_ns": at_ns, "reason": reason, "runs": [], "cause": CAUSE_PENDING}
        entry["runs"].append([at_ns, reason or "INCOMPLETE"])
        if entry["cause"] == CAUSE_PENDING and at_ns >= recheck_ns:
            entry["cause"], entry["resolved_at_ns"] = CAUSE_PERMANENT, at_ns
        return str(entry["cause"])

    def defer(self, symbol: str, day: date) -> None:
        """이번 실행이 이 판정 전 항목을 결손으로 세지 않고 재확인에 맡겼다(모듈 문서 "판정 보류")."""
        self.entries[f"{symbol}:{day.isoformat()}"]["deferred"] = True

    def judge(self, symbol: str, day: date, cause: str, at_ns: int, detail: str) -> bool:
        """판정 전 항목을 분봉 호출 없이 판정한다(보드 = :data:`STRUCTURAL_CAUSES` · 원장 = :data:`CAUSE_CLOSED`).
        판정 전 항목이 없으면 아무것도 하지 않고 `False`."""
        entry = self.entries.get(f"{symbol}:{day.isoformat()}")
        if entry is None or entry["cause"] != CAUSE_PENDING:
            return False
        entry["runs"].append([at_ns, cause])
        entry["cause"], entry["resolved_at_ns"], entry["judged_by"] = cause, at_ns, detail
        return True

    def close_missed(self, now_ns: int, due_ns: Callable[[date], int]) -> list[str]:
        """재확인 시각(`due_ns(날)`)이 지났는데 아직 판정 전인 **보류** 항목을 :data:`CAUSE_MISSED` 로 닫고 그 키를 돌려준다.

        보류하지 않은 판정 전 항목(그 실행이 이미 결손으로 세어 4 를 낸 것)은 그대로 둔다 — 다시 세면 같은 결손이 날마다 4 가
        된다."""
        missed: list[str] = []
        for key, entry in sorted(self.entries.items()):
            if entry["cause"] != CAUSE_PENDING or not entry.get("deferred"):
                continue
            if now_ns >= due_ns(date.fromisoformat(key.rsplit(":", 1)[1])):
                entry["runs"].append([now_ns, CAUSE_MISSED])
                entry["cause"], entry["resolved_at_ns"] = CAUSE_MISSED, now_ns
                missed.append(key)
        return missed

    def save(self, now_ns: int) -> None:
        keep_from = now_ns - LEDGER_KEEP_DAYS * 86_400 * 1_000_000_000
        self.entries = {
            k: e for k, e in self.entries.items() if e["cause"] == CAUSE_PENDING or e.get("resolved_at_ns", now_ns) >= keep_from
        }
        self.path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.path.with_suffix(".tmp")
        tmp.write_text(json.dumps({"entries": self.entries}, ensure_ascii=False, indent=1), encoding="utf-8")
        os.replace(tmp, self.path)


def listing_states(
    master_root: Path,
    market: str,
    symbols: Sequence[str],
    window: Sequence[date],
    instants: Mapping[date, int],
    provider: str,
    known_at_ns: int,
) -> dict[tuple[str, date], dict[str, Any]]:
    """`(종목, 날)` → 그 세션 `instants[날]` 의 원장 판정, `known_at_ns` 에 알려진 대로(모듈 문서 "닫힌 종목").

    판정 규칙은 Rust 다(`stock_symbol::state`, `stockcore.symbol_listing_states`) — 여기서는 묻고 짝지을 뿐이다.
    원장을 읽지 못하면 `RuntimeError`/`ValueError` 를 그대로 올린다(호출자는 아무것도 닫혔다고 하지 않는다)."""
    keys = [(symbol, day) for symbol in symbols for day in window]
    if not keys:
        return {}
    verdicts = stockcore.symbol_listing_states(
        str(master_root), market, [(symbol, int(instants[day])) for symbol, day in keys],
        provider=provider, known_at_ns=int(known_at_ns),
    )  # fmt: skip
    return dict(zip(keys, verdicts, strict=True))


def closed_summary(verdict: Mapping[str, Any]) -> dict[str, Any]:
    """요약의 ``closed_evidence`` 한 종목 — 상태·창·닫은 사건의 원천과 `available_at`(PIT)."""
    evidence = verdict.get("evidence") or {}
    return {
        "state": verdict["state"],
        "instrument_id": verdict.get("instrument_id"),
        "venue": verdict.get("venue"),
        "valid_to_ns": verdict.get("valid_to_ns"),
        "kind": evidence.get("kind"),
        "source_id": evidence.get("source_id"),
        "source_revision": evidence.get("source_revision"),
        "available_at_ns": evidence.get("available_at_ns"),
        "successors": [f"{item[0]}@{item[1]}" for item in verdict.get("successors") or []],
    }


def recheck_ns(market: str, day: date, calendar) -> int:
    """`day` 다음 거래일 :data:`RECHECK_AT` 현지 시각(ns)."""
    following = calendar(market, day + timedelta(days=1), day + timedelta(days=14))
    nxt = following[0][0] if following else day + timedelta(days=1)
    return int(datetime(nxt.year, nxt.month, nxt.day, *RECHECK_AT, tzinfo=TZ[market]).timestamp()) * 1_000_000_000


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: ingest_daily.Sessions = ingest_daily.exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    market = args.market
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)
    started = now_ns()
    run_day = datetime.fromtimestamp(started / 1e9, TZ[market]).date()
    log = ingest_daily._Log(state_dir / "logs" / "backfill_minute" / f"{market}-{run_day.isoformat()}.log", now_ns)
    log(f"[backfill_minute] start market={market} lake={lake_root} sessions={args.sessions} dry_run={args.dry_run}")
    if not 1 <= args.sessions <= MAX_SESSIONS:
        log(f"[backfill_minute] --sessions 는 1..{MAX_SESSIONS} 이다")
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        names = ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"]
        try:
            loaded = ingest_daily.read_env_file(Path(args.env_file), [*names, *FORBIDDEN_QUOTE_VARS])
        except OSError as exc:
            log(f"[backfill_minute] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}")
            return EXIT_USAGE
        env.update(loaded)
        log(f"[backfill_minute] env-file 에서 가져온 이름: {sorted(loaded)}")
    ledger = IncompleteLedger(state_dir / "backfill_minute" / f"incomplete.{market}.json")
    recheck = ledger.pending() if args.recheck_incomplete else None
    try:
        if recheck is not None:
            window = sorted({day for days in recheck.values() for day in days})
            if not window:
                log("[backfill_minute] 결손 장부에 판정 전 항목이 없다 — 할 일 없음")
                return EXIT_OK
        else:
            window = pick_sessions(
                started, market, args.sessions, args.to, args.settle_minutes * 60 * 1_000_000_000, sessions
            )
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[backfill_minute] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    try:
        closes = close_labels(market, window, sessions)
    except (ValueError, KeyError) as exc:
        log(f"[backfill_minute] 정규장 마감을 정하지 못했다: {exc}")
        return EXIT_USAGE
    extended_on = not args.no_extended
    log(
        f"[backfill_minute] 창 {window[0]}~{window[-1]} ({len(window)}거래일) revise={args.revise}"
        f" extended={extended_on}"
    )

    # 종목 고르기 — 적힌 순서의 합집합.
    picked: list[str] = []
    sources: dict[str, int | str] = {}
    # 종목 → 그 종목을 고른 출처들 — 부르지 못한 종목을 출처와 함께 남기려고.
    named_by: dict[str, list[str]] = {}

    def add(label: str, symbols: list[str]) -> None:
        for symbol in symbols:
            labels = named_by.setdefault(symbol, [])
            if label not in labels:
                labels.append(label)
        fresh = [s for s in symbols if s not in picked]
        picked.extend(dict.fromkeys(fresh))
        sources[label] = len(fresh)

    try:
        if recheck is not None:
            add("incomplete_ledger", sorted(recheck))
        elif args.symbols:
            add("symbols", [s.strip().upper() for s in args.symbols.split(",") if s.strip()])
        for path in args.holdings if recheck is None else []:
            label = f"holdings:{Path(path).name}"
            if Path(path).suffix == ".sqlite":
                # The broker-view store (toss_account.sqlite): NOT_READY is logged and counted as
                # such, never taken for an account that holds nothing.
                held = toss_holdings.read_toss_holdings(Path(path))
                log(f"[backfill_minute] {held.describe()}")
                if not held.ready:
                    sources[label] = toss_holdings.NOT_READY
                    continue
                # 꼴이 아닌 표기(예: 클래스 주식 `BRK/B`)도 버리지 않는다 — 아래에서 출처와 함께
                # 부르지 못한 종목으로 남는다.
                add(label, sorted(held.symbols[market]))
            else:
                add(label, holding_symbols(Path(path), market))
        if args.watchlist and recheck is None:
            add("watchlist", watchlist_symbols(Path(args.watchlist), market))
        if args.hot_demand and recheck is None:
            demand = read_hot_demand(args.hot_demand, now_ns=started)
            log(f"[backfill_minute] {demand.describe()}")
            for note in demand.notes:
                log(f"[backfill_minute] {note}")
            # Holdings, orders and entries being decided first, then the ready candidates.
            core = demand.core(market)
            add("hot_demand", list(dict.fromkeys([*core, *demand.targets(market)])))
        for path in args.universe_file if recheck is None else []:
            add(f"universe:{Path(path).name}", universe_symbols(Path(path), market))
        if args.top_turnover > 0 and recheck is None:
            add("top_turnover", top_turnover(lake_root, market, args.top_turnover, window[-1]))
    except (OSError, ValueError, RuntimeError) as exc:
        log(f"[backfill_minute] 종목 목록을 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    # 한 종목의 표기가 틀렸다고 나머지 종목의 분봉을 잃지 않는다: 꼴이 아닌 종목은 그 출처와 함께
    # 부르지 못한 종목(`unsupported`)으로 남고 실행은 이어진다(끝의 종료코드가 4 다).
    unsupported: list[str] = []
    bad = [s for s in picked if not _is_symbol(market, s)]
    if bad:
        log(
            f"[backfill_minute] {market} 종목 꼴이 아니다(부르지 않음): "
            + json.dumps({s: named_by.get(s, []) for s in bad}, ensure_ascii=False)
        )
        unsupported.extend(bad)
        picked = [s for s in picked if s not in set(bad)]
    if args.max_symbols > 0:
        picked = picked[: args.max_symbols]
    log(f"[backfill_minute] 종목 {len(picked)} {json.dumps(sources, ensure_ascii=False)}")
    if not picked:
        log("[backfill_minute] 고른 종목이 없다 — 할 일 없음")
        # 고른 것이 모두 꼴이 아니었다면 할 일이 없었던 것이 아니다.
        return EXIT_PARTIAL if unsupported else EXIT_OK

    venues: dict[str, str] = {}
    no_venue: list[str] = []
    if market == "US":
        roster_path = Path(args.roster) if args.roster else state_dir / "us_universe_master.json"
        try:
            roster = backfill_us_daily.load_roster(roster_path)
        except (OSError, ValueError) as exc:
            log(f"[backfill_minute] 명부를 읽지 못했다: {exc}")
            return EXIT_USAGE
        venues = dict(roster.members)
        # 기준지수·관측 ETF(SPY · QQQ · XL*)는 보통주 명부에 없다 — 커밋된 목록이 그 거래소를 말한다
        # (benchmarks.v1 · us_reference_etfs.v1, 추측하지 않는다).
        try:
            listed = [*load_benchmarks().values(), *load_reference_etfs().values()]
        except (OSError, UniverseError) as exc:
            log(f"[backfill_minute] 기준지수·관측 ETF 목록을 읽지 못했다: {exc}")
            return EXIT_USAGE
        for etf in listed:
            if etf.market == "US" and etf.kis_excd:
                venues.setdefault(etf.instrument_id, etf.kis_excd)
        no_venue = [s for s in picked if s not in venues]
        picked = [s for s in picked if s in venues]

    # 닫힌 종목(모듈 문서) — 원장을 이 실행 시작에 알려진 대로, 그 세션 마감 직전 시각에 묻는다.
    window_days = set(window)
    instants = {day: close_ns - 1 for day, close_ns in sessions(market, window[0], window[-1]) if day in window_days}
    master_root = Path(args.symbol_master) if args.symbol_master else lake_root
    listing: dict[tuple[str, date], dict[str, Any]] = {}
    listing_read = "READ"
    try:
        listing = listing_states(
            master_root, market, [*picked, *no_venue], window, instants, args.symbol_provider, started
        )
    except (RuntimeError, ValueError) as exc:
        listing_read = f"UNREAD: {type(exc).__name__}: {exc}"
        log(
            f"[backfill_minute] symbol master 를 읽지 못했다 — 닫힌 종목을 판정하지 않는다"
            f"(거래소 없는 종목은 unsupported): {exc}"
        )
    closed: list[str] = []
    closed_evidence: dict[str, dict[str, Any]] = {}
    unsupported_states: dict[str, str] = {}

    def closed_at(symbol: str, day: date) -> dict[str, Any] | None:
        verdict = listing.get((symbol, day))
        return verdict if verdict is not None and verdict["state"] in CLOSED_STATES else None

    def note_closed(symbol: str, day: date, verdict: Mapping[str, Any]) -> None:
        closed.append(f"{symbol}:{day}")
        closed_evidence[symbol] = closed_summary(verdict)  # 창은 오름차순 — 마지막 세션의 판정이 남는다
        evidence = verdict.get("evidence") or {}
        ledger.judge(
            symbol, day, CAUSE_CLOSED, started, f"{verdict['state']} {evidence.get('kind')} {evidence.get('source_revision')}"
        )  # fmt: skip

    #: 명부에 KIS 거래소가 없어 원장의 상장소로 부르는 종목 → {venue, excd, instrument_id}(모듈 문서 "원장의 상장소").
    master_venues: dict[str, dict[str, Any]] = {}

    def venue_of_master(symbol: str, days: Sequence[date]) -> tuple[dict[str, Any] | None, str]:
        """닫히지 않은 세션마다 원장이 ``OPEN`` 이고 그 상장소의 KIS 코드가 하나로 정해지면 그것, 아니면 사유."""
        placed: set[tuple[str, str]] = set()
        instrument = None
        for day in days:
            verdict = listing.get((symbol, day))
            if verdict is None:
                return None, f"원장 판정 없음({listing_read})"
            if verdict["state"] != "OPEN":
                return None, str(verdict["reason"])
            venue = str(verdict.get("venue") or "")
            excd = kis_excd_of_master_venue(venue, symbol)
            if excd is None:
                return None, (
                    f"원장은 {day} 에 {venue or '상장소 없음'} 상장이라는데 그 상장소의 KIS 거래소 코드를 정하지 않는다"
                    f"(추측 금지) — {verdict['reason']}"
                )
            placed.add((venue, excd))
            instrument = verdict.get("instrument_id")
        codes = sorted({excd for _, excd in placed})
        if len(codes) != 1:
            return None, f"창 안에서 원장의 상장소가 KIS 코드 {codes} 로 갈린다({sorted(placed)}) — 한 거래소로 부르지 않는다"
        return {"venue": "+".join(sorted(v for v, _ in placed)), "excd": codes[0], "instrument_id": instrument}, ""

    if no_venue:
        closed_names: dict[str, str] = {}
        for symbol in no_venue:
            closed_days = [(day, v) for day in window if (v := closed_at(symbol, day)) is not None]
            if len(closed_days) == len(window):
                for day, verdict in closed_days:
                    note_closed(symbol, day, verdict)
                closed_names[symbol] = str(closed_days[-1][1].get("reason"))
                continue
            placed, why = venue_of_master(symbol, [day for day in window if closed_at(symbol, day) is None])
            if placed is not None:
                # 원장이 말하는 상장소로 부른다(닫힌 세션은 아래 고리가 closed 로 센다).
                venues[symbol] = placed["excd"]
                master_venues[symbol] = placed
                picked.append(symbol)
                continue
            unsupported_states[symbol] = why
            unsupported.append(symbol)
        if closed_names:
            log(
                "[backfill_minute] 원장이 닫혔다고 말하는 종목(부르지 않음): "
                + json.dumps(closed_names, ensure_ascii=False)
            )
        if master_venues:
            log(
                "[backfill_minute] 명부에 KIS 거래소가 없어 원장의 상장소로 부른다: "
                + json.dumps({s: f"{v['venue']}→{v['excd']} ({v['instrument_id']})" for s, v in master_venues.items()},
                             ensure_ascii=False)
            )  # fmt: skip
        missing_venue = [s for s in no_venue if s not in closed_names and s not in master_venues]
        if missing_venue:
            log(
                "[backfill_minute] KIS 거래소를 정하지 못한 종목(부르지 않음): "
                + json.dumps({s: named_by.get(s, []) for s in missing_venue}, ensure_ascii=False)
                + " — 원장: "
                + json.dumps({s: unsupported_states[s] for s in missing_venue}, ensure_ascii=False)
            )

    try:
        held = {day: held_symbols(lake_root, market, day) for day in window}
        held_ext = {day: held_ext_symbols(lake_root, market, day) for day in window} if extended_on else {}
    except (RuntimeError, ValueError) as exc:
        log(f"[backfill_minute] lake 를 읽지 못했다: {exc}")
        return EXIT_LAKE
    try:
        presence = daily_presence(lake_root, market, window, picked, instants)
    except (RuntimeError, ValueError) as exc:
        presence = DailyPresence(None)
        log(f"[backfill_minute] 일봉을 읽지 못했다 — 구조적 판정 없이 지금처럼 부른다: {exc}")
    log(
        f"[backfill_minute] 일봉 보드가 있는 세션 {sum(1 for d in window if d in presence.board)}/{len(window)}"
        " (없는 세션은 판정하지 않고 부른다)"
    )
    if presence.unstated_error is not None:
        log(
            "[backfill_minute] 일봉 진술(봉·NO_TRADE)을 읽지 못했다 — 보드 밖을 거래정지와 가르지 않는다"
            f"(둘 다 structural_no_trade): {presence.unstated_error}"
        )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    token_dir = Path(args.token_cache_dir) if args.token_cache_dir else state_dir
    try:
        kis = KisQuoteClient(QuoteCredentials.from_env(env), http_client, token_cache_dir=token_dir, sleep=sleep)
    except ProviderError as exc:
        if owns_client:
            http_client.close()
        log(f"[backfill_minute] 자격: {exc}")
        return EXIT_USAGE
    history = KisMinuteHistory(kis, now_ns=now_ns)

    results: list[int] = []
    left: list[str] = []
    incomplete: list[str] = []
    #: 결손 원인 코드 → "<종목>:<날>:<원천 사유>" (`IncompleteLedger`).
    causes: dict[str, list[str]] = {}
    incomplete_ext: list[str] = []
    basis_mismatches: list[str] = []
    raw_refs: dict[date, dict[str, tuple[int, int, int, int]]] = {}
    structural: dict[str, list[str]] = {kind: [] for kind in STRUCTURAL_CAUSES}
    #: 보드가 오기 전이라 재확인에 맡긴 결손 "<종목>:<날>:<원천 사유>"(모듈 문서 "판정 보류").
    pending_judgement: list[str] = []
    ext_not_over: list[str] = []
    empty: list[str] = []
    failures = 0
    any_success = False
    stop: str | None = None
    #: 날 → (종목 → (결과, 정규장을 쓸까, 연장 시간을 쓸까)) — 청크마다 커밋.
    pending: dict[date, dict[str, tuple[MinuteDay, bool, bool]]] = {}
    pending_symbols = 0
    stats = {"rows": 0, "degraded": 0, "dropped": 0, "extended_rows": 0, "extended_degraded": 0}

    def finish(day: date, extended: bool, **fields: Any) -> int:
        exit_code = int(fields.pop("exit_code"))
        if extended:
            # 연장 시간 파티션은 다른 dataset 이다 — 실행 기록에는 dataset 을 붙여 적는다.
            partition = f"{ingest_bars.EXT_DATASET}/{ingest_bars.bars_ext_partition(market, TIMEFRAME, day.isoformat())}"
        else:
            partition = ingest_bars.bars_partition(market, TIMEFRAME, day.isoformat())
        kind = "minute-backfill-ext" if extended else "minute-backfill"
        manifest = JobManifest(
            job_id=f"{kind}-{market}-{day.isoformat()}-{started}-{uuid.uuid4().hex}",
            provider=SOURCE[market],
            version=PROVIDER_VERSION,
            market=market,
            timeframe=TIMEFRAME,
            date=day.isoformat(),
            lake_root=str(lake_root),
            partition=partition,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            dry_run=bool(args.dry_run),
            id_scheme=ingest_bars.ID_SCHEME_RAW,
            token={"issued": kis.issued_token, "cache_error": kis.cache_error},
            **{"rows": 0, "generation": None, "committed": False, **fields},
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[backfill_minute] {partition} rows={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path.name}"
            + (f" — {manifest.error}" if manifest.error else "")
        )
        return exit_code

    def commit_day(day: date, got: dict[str, MinuteDay], extended: bool) -> bool:
        """한 날의 정규장(`bars`) 또는 연장 시간(`bars_ext`) 커밋. 실패면 `False`."""
        rows = [row for result in got.values() for row in (result.extended_rows if extended else result.rows)]
        lineage = sorted({line for result in got.values() for line in result.lineage})
        marker = coverage_marker(TIMEFRAME, day.isoformat(), SOURCE[market], listed_scope(sorted(got)))
        # 연장 시간을 끝까지 받았는데 체결이 없던 종목 = 알려진 0(NO_TRADE), 모름이 아니다.
        statuses = (
            {symbol: "NO_TRADE" for symbol, result in got.items() if not result.extended_rows} if extended else {}
        )
        dropped = [f"{s}: {reason}" for s, r in sorted(got.items()) for reason in r.dropped]
        common = {
            "rows": len(rows),
            "source_revisions": lineage,
            "degraded_rows": sum((r.extended_degraded if extended else r.degraded) for r in got.values()),
            "no_trade_symbols": sorted(statuses),
            "skipped": dropped[:200],
        }
        if not rows:
            # 행 없는 커밋은 lake 가 받지 않는다 — NO_TRADE 상태만으로는 세대를 만들 수 없다(모름으로 남는다).
            results.append(finish(day, extended, exit_code=EXIT_OK, error="행 없음 — 상태만은 커밋하지 않는다", **common))
            return True
        if args.dry_run:
            results.append(finish(day, extended, exit_code=EXIT_OK, **common))
            return True
        if extended:
            dataset = ingest_bars.EXT_DATASET
            partition = ingest_bars.bars_ext_partition(market, TIMEFRAME, day.isoformat())
        else:
            dataset = ingest_bars.DATASET
            partition = ingest_bars.bars_partition(market, TIMEFRAME, day.isoformat())
        try:
            current = stockcore.lake_current_generation(str(lake_root), dataset, partition)
            # One Rust call: the merged day partition (~600k KR rows) never becomes Python dicts
            # (`ingest_bars.commit_snapshot`, lead 46 2026-10-13).
            snapshot = ingest_bars.commit_snapshot(
                lake_root,
                market,
                TIMEFRAME,
                day.isoformat(),
                rows,
                [f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}", *lineage],
                current,
                id_scheme=ingest_bars.ID_SCHEME_RAW,
                writer_id=WRITER_ID,
                statuses=statuses,
                extra_markers=[marker],
                extended=extended,
            )
            if snapshot.commit is None:
                results.append(finish(day, extended, exit_code=EXIT_OK, generation=current, **common))
                return True
            summary = snapshot.commit
        except (BarConflictError, ValueError, RuntimeError) as exc:
            results.append(finish(day, extended, exit_code=EXIT_LAKE, error=f"커밋 거부: {exc}", **common))
            return False
        gc_report = (
            None
            if args.no_gc
            else run_partition_gc(
                lake_root,
                dataset,
                partition,
                label="backfill_minute",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
            )
        )
        results.append(
            finish(
                day,
                extended,
                exit_code=EXIT_OK,
                generation=int(summary["generation"]),
                committed=True,
                carried_pit_rows=snapshot.carried_pit_rows,
                revised_bars=snapshot.revised,
                gc=gc_report,
                **common,
            )
        )
        return True

    def flush() -> bool:
        nonlocal pending, pending_symbols
        ok = True
        try:
            with ingest_daily._run_lock(state_dir / f"backfill_minute.{market}.lock", lambda: now_ns() / 1e9):
                for day in sorted(pending):
                    if market in RAW_DAILY_SOURCES:
                        if day not in raw_refs:
                            raw_refs[day] = raw_daily_refs(lake_root, market, day)
                        close_ns = int(datetime.combine(day, datetime.strptime(closes[day], "%H%M%S").time(), TZ[market]).timestamp() * 1e9)
                        for symbol in sorted(pending[day]):
                            ref = raw_refs[day].get(symbol)
                            why = basis_mismatch(pending[day][symbol][0].rows, ref, close_ns) if ref else None
                            if why is not None:
                                del pending[day][symbol]
                                basis_mismatches.append(f"{symbol}:{day}: {why}")
                                log(f"[backfill_minute] {symbol} {day} 원주가 대조 실패 — 쓰지 않는다: {why}")
                    regular = {s: r for s, (r, write, _) in pending[day].items() if write and r.rows}
                    if regular and not commit_day(day, regular, extended=False):
                        ok = False
                        break
                    extended = {s: r for s, (r, _, write) in pending[day].items() if write}
                    if extended and not commit_day(day, extended, extended=True):
                        ok = False
                        break
        except RuntimeError as exc:  # 잠금
            log(f"[backfill_minute] {exc}")
            results.append(EXIT_USAGE)
            ok = False
        pending = {}
        pending_symbols = 0
        return ok

    try:
        for index, symbol in enumerate(picked):
            # 정규장이 없는 날, 또는 (연장 시간을 쓰면) 장전·장후가 없는 날 — `--revise` 면 창 전체.
            want_regular = {day for day in window if args.revise or symbol not in held[day]}
            want_ext = {day for day in window if args.revise or symbol not in held_ext[day]} if extended_on else set()
            if recheck is not None:
                want_regular &= recheck.get(symbol, set())
                want_ext &= recheck.get(symbol, set())
            for day in sorted(want_regular | want_ext):
                # 원장이 닫혔다고 말하는 세션이 먼저다(그 사건이 근거), 그 다음이 보드의 진술.
                verdict = closed_at(symbol, day)
                if verdict is not None:
                    note_closed(symbol, day, verdict)
                    want_regular.discard(day)
                    want_ext.discard(day)
                    continue
                kind = presence.structural(symbol, day)
                if kind is not None:
                    structural[kind].append(f"{symbol}:{day}")
                    ledger.judge(symbol, day, STRUCTURAL_CAUSES[kind], started, "D1 board")
                    want_regular.discard(day)
                    want_ext.discard(day)
            todo = sorted(want_regular | want_ext)
            if not todo:
                continue
            if stop is not None:
                left.append(symbol)
                continue
            if index:
                sleep(args.pause_seconds)
            try:
                if market == "KR":
                    got = {}
                    for day in sorted(todo, reverse=True):
                        got[day] = history.kr_day(symbol, day, closes[day])
                else:
                    got = history.us_days(symbol, venues[symbol], {day: closes[day] for day in todo})
            except ProviderError as exc:
                failures += 1
                left.append(symbol)
                log(f"[backfill_minute] {symbol} 호출 실패: {exc}")
                if not any_success and failures >= ABORT_AFTER_FAILURES:
                    stop = f"처음 {failures}종목이 모두 호출 실패 — 자격·네트워크"
                continue
            any_success = True
            for day, result in got.items():
                cause = None
                if day in want_regular:
                    cause = ledger.observe(
                        symbol, day, result.complete, result.incomplete_reason, now_ns(), recheck_ns(market, day, sessions)
                    )
                    if cause is not None:
                        causes.setdefault(cause, []).append(f"{symbol}:{day}:{result.incomplete_reason or 'COMPLETE'}")
                if not result.complete:
                    # 보드가 오기 전, 원천이 그날 행을 하나도 주지 않은 판정 전 결손 = 판정 보류(모듈 문서).
                    if (
                        cause == CAUSE_PENDING
                        and day not in presence.board
                        and result.incomplete_reason in DEFERRABLE_REASONS
                    ):
                        ledger.defer(symbol, day)
                        pending_judgement.append(f"{symbol}:{day}:{result.incomplete_reason}")
                    else:
                        incomplete.append(f"{symbol}:{day}")
                    continue
                write_regular = day in want_regular and bool(result.rows)
                write_ext = day in want_ext and result.extended_complete
                if day in want_regular and not result.rows:
                    empty.append(f"{symbol}:{day}")
                if day in want_ext and not result.extended_complete:
                    # 그날 장후가 아직 끝나지 않았다(20:00 전) = 다음 실행의 몫이지 실패가 아니다.
                    if now_ns() < extended_end_ns(market, day):
                        ext_not_over.append(f"{symbol}:{day}")
                    else:
                        incomplete_ext.append(f"{symbol}:{day}")
                if not (write_regular or write_ext):
                    continue
                pending.setdefault(day, {})[symbol] = (result, write_regular, write_ext)
                if write_regular:
                    stats["rows"] += len(result.rows)
                    stats["degraded"] += result.degraded
                if write_ext:
                    stats["extended_rows"] += len(result.extended_rows)
                    stats["extended_degraded"] += result.extended_degraded
                stats["dropped"] += len(result.dropped)
            pending_symbols += 1
            if pending_symbols >= args.chunk_symbols and not flush():
                stop = stop or "lake"
        if stop != "lake" and pending and not flush():
            stop = stop or "lake"
    finally:
        if owns_client:
            http_client.close()

    if stop is not None and stop != "lake":
        results.append(EXIT_PROVIDER)
        log(f"[backfill_minute] 멈춤 — {stop}")
    # 재확인 시각이 지나도록 아무도 판정하지 않은 보류 — 한 번 드러내고 닫는다(모듈 문서 "판정 보류").
    missed = ledger.close_missed(now_ns(), lambda day: recheck_ns(market, day, sessions))
    if missed:
        log(f"[backfill_minute] 재확인 시각이 지났는데 판정되지 않은 보류 {len(missed)}: {missed[:10]}")
    if pending_judgement:
        log(
            f"[backfill_minute] 판정 보류 {len(pending_judgement)}(그날 일봉 보드 전 — 다음 거래일 09:35 재확인): "
            f"{pending_judgement[:10]}"
        )
    if left or incomplete or incomplete_ext or empty or unsupported or basis_mismatches or missed:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    summary = {
        "calls": history.calls,
        **stats,
        "left": left[:10],
        "incomplete": len(incomplete),
        "incomplete_first": incomplete[:5],
        "pending_judgement": len(pending_judgement),
        "pending_judgement_first": pending_judgement[:5],
        "recheck_missed": len(missed),
        "recheck_missed_first": missed[:5],
        "structural_prelisting": len(structural["structural_prelisting"]),
        "structural_prelisting_first": structural["structural_prelisting"][:5],
        "structural_no_trade": len(structural["structural_no_trade"]),
        "structural_no_trade_first": structural["structural_no_trade"][:5],
        "structural_off_board": len(structural["structural_off_board"]),
        "structural_off_board_first": structural["structural_off_board"][:5],
        "closed": len(closed),
        "closed_first": closed[:5],
        "closed_evidence": dict(sorted(closed_evidence.items())[:50]),
        "listing_states": listing_read,
        "incomplete_extended": len(incomplete_ext),
        "incomplete_extended_first": incomplete_ext[:5],
        "extended_not_over": len(ext_not_over),
        "empty": len(empty),
        "empty_first": empty[:5],
        "basis_mismatch": len(basis_mismatches),
        "basis_mismatch_first": basis_mismatches[:5],
        "unsupported": unsupported,
        "unsupported_sources": {s: named_by.get(s, []) for s in unsupported},
        "unsupported_states": unsupported_states,
        "master_venues": master_venues,
        "token_issued": kis.issued_token,
        "incomplete_causes": {cause: len(items) for cause, items in sorted(causes.items())},
        "incomplete_causes_first": {cause: items[:5] for cause, items in sorted(causes.items())},
        "rate_limit_retries": kis.rate_limit_retries,
    }
    if not args.dry_run:
        try:
            ledger.save(now_ns())
        except OSError as exc:
            log(f"[backfill_minute] 결손 장부를 쓰지 못했다: {type(exc).__name__}: {exc}")
            worst = max([worst, EXIT_PARTIAL], key=lambda code: _SEVERITY.get(code, 3))
    log(f"[backfill_minute] done exit={worst} {json.dumps(summary, ensure_ascii=False)}")
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
