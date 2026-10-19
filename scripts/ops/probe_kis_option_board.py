#!/usr/bin/env python3
"""KIS 국내옵션전광판 콜풋(``FHPIF05030100``)이 등가격 구간을 주는지 한 번 묻는 읽기 전용 확인(DESK-1018 §5.6 장중 스냅샷의 선결 조건).

    <python> scripts/ops/probe_kis_option_board.py --env-file env/trade.env --token-cache-dir data/state \\
        --month 202611 [--month 202612] [--out FILE]

왜: 장중 K200 체인 스냅샷(``options_chain.v1`` ``source_id = kis_option_board``)은 이 전광판을 [U] 10분마다 근월·차월로 묻는
설계다. 그런데 2026-09-24 실호출(추석 휴장일, `plan/DAT.md:135`, 커밋 3d9eeb4e3)에서 이 TR 은 콜·풋 각 100행 한도 안에서
행사가 1,347.5~1,595 만 주었고 등가격 구간(그때 KOSPI200 ≈ 745)이 없었다. 그 뒤 다시 잰 적이 없다 — 장중에도 같으면 이 원천으로는
등가격 IV·풋/콜을 낼 수 없으므로 수집기를 짓기 전에 사실을 남긴다.

하는 일(월물마다 한 번, 그 밖의 호출 없음): ``/uapi/domestic-futureoption/v1/quotations/display-board-callput``
(``FID_COND_MRKT_DIV_CODE=O`` · ``FID_COND_SCR_DIV_CODE=20503`` · ``FID_MRKT_CLS_CODE=CO`` · ``FID_MRKT_CLS_CODE1=PO`` ·
``FID_MTRT_CNT=<YYYYMM>`` — 인자와 칸 이름 = `docs/research/2026-10-18-data-sources.md` §6-1, KIS 공식 예제에서 읽은 것). 월물 목록
TR ``FHPIO056104C0`` 은 부르지 않는다(경로·칸이 저장소 문서에 없음 — 월물은 사람이 ``--month`` 로 준다).

출력 = 월물·옆(output1 콜 · output2 풋)마다: 행 수 · 행사가(``acpr``) 최소·최대 · ``atm_cls_name`` 값별 행 수 · 첫 행의 칸 이름 전부 ·
HTTP·``rt_cd``·``msg_cd``. 시세 값(가격·IV·그릭스)은 찍지 않는다. 키·토큰·env 내용은 어디에도 없다. ``--out`` 이 있으면 같은
내용을 JSON 으로도 쓴다 — 어떤 끝에서든(사용법 · 자격 거부 · 전송 실패 포함) ``{"at", "exit", "error", "months"}`` 한 파일이 남아,
1회성 예약 작업(콘솔을 보는 사람이 없음)의 결과를 그 파일로 읽는다.

자격 = ``--env-file`` 에서 ``KIS_QUOTE_*`` 네 이름(+ 계좌 가드가 봐야 하는 이름)만(자동 탐색 없음). 시세 전용 클라이언트
(`KisQuoteClient` — GET · ``/quotations/`` · FH TR 만). 장중에 물어야 뜻이 있으므로 러너 창 안에서도 부른다 — 월물 둘이면 호출 둘,
초당 1건 권장(카탈로그) 안. 판단 권한 0, 예약 작업을 등록하지 않는다(1회성 실행은 리드·정민님 몫).

종료코드: 0 = 모든 월물을 물었다(답이 거절이어도 사실이다) · 1 = 사용법·자격 파일 · 2 = 자격 거부·전송 실패.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from decimal import Decimal, InvalidOperation
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import httpx  # noqa: E402
from stockbot_io.jobs._state_job import read_env_file  # noqa: E402
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    KisRejected,
    QuoteCredentials,
)

EXIT_OK, EXIT_USAGE, EXIT_PROVIDER = 0, 1, 2
PATH = "/uapi/domestic-futureoption/v1/quotations/display-board-callput"
TR_ID = "FHPIF05030100"
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
#: 카탈로그의 "1초당 1건 권장".
MIN_INTERVAL_S = 1.0
MONTH = re.compile(r"^\d{4}(0[1-9]|1[0-2])$")
MAX_MONTHS = 4


def summarize_side(rows: Any) -> dict[str, Any]:
    """한 옆(output1 · output2)의 모양 — 값 없이 행 수 · 행사가 범위 · ``atm_cls_name`` 집계 · 첫 행 칸 이름."""
    if not isinstance(rows, list):
        return {"rows": None, "note": f"행 목록이 아님({type(rows).__name__})"}
    strikes: list[Decimal] = []
    unparsed = 0
    atm: Counter = Counter()
    for row in rows:
        if not isinstance(row, Mapping):
            unparsed += 1
            continue
        text = str(row.get("acpr", "")).replace(",", "").strip()
        try:
            strikes.append(Decimal(text))
        except InvalidOperation:
            unparsed += 1
        atm[str(row.get("atm_cls_name", "칸 없음")).strip() or "빈 칸"] += 1
    first = rows[0] if rows and isinstance(rows[0], Mapping) else {}
    return {
        "rows": len(rows),
        "strike_min": str(min(strikes)) if strikes else None,
        "strike_max": str(max(strikes)) if strikes else None,
        "strike_unparsed": unparsed,
        "atm_cls_name": dict(sorted(atm.items())),
        "fields": sorted(str(k) for k in first),
    }


def probe_month(kis: KisQuoteClient, month: str) -> dict[str, Any]:
    params = {
        "FID_COND_MRKT_DIV_CODE": "O",
        "FID_COND_SCR_DIV_CODE": "20503",
        "FID_MRKT_CLS_CODE": "CO",
        "FID_MTRT_CNT": month,
        "FID_MRKT_CLS_CODE1": "PO",
        # Sent empty as KIS's own example does (open-trading-api display_board_callput.py) - left out, the 10-19 probe got OPSQ2001.
        "FID_COND_MRKT_CLS_CODE": "",
    }
    result: dict[str, Any] = {"month": month, "tr": TR_ID}
    try:
        body = kis.get(PATH, TR_ID, params)
    except KisRejected as exc:
        return {**result, "error": str(exc), "msg_cd": exc.msg_cd or None}
    except ProviderError as exc:
        return {**result, "error": str(exc)}
    result.update(
        {
            "rt_cd": str(body.get("rt_cd")),
            "msg_cd": str(body.get("msg_cd") or "") or None,
            "call": summarize_side(body.get("output1")),
            "put": summarize_side(body.get("output2")),
            "top_level_keys": sorted(str(k) for k in body),
        }
    )
    return result


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: Mapping[str, str] | None = None,
    sleep: Callable[[float], None] = time.sleep,
    out: Callable[[str], None] = print,
) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--env-file", default=None, help="KIS_QUOTE_* 이름만 읽는 자격 파일")
    parser.add_argument(
        "--token-cache-dir", default=None, help="KIS 토큰 캐시 폴더(다른 작업과 공유)"
    )
    parser.add_argument(
        "--month", action="append", default=[], help="월물 YYYYMM(되풀이 가능, 최대 4)"
    )
    parser.add_argument(
        "--out", default=None, help="결과 JSON 파일(어떤 끝에서든 쓴다 — 예약 작업은 이 파일로 읽음)"
    )
    args = parser.parse_args(argv)
    results: list[dict[str, Any]] = []

    def finish(code: int, error: str | None = None) -> int:
        if args.out:
            Path(args.out).write_text(
                json.dumps(
                    {
                        "at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
                        "exit": code,
                        "error": error,
                        "months": results,
                    },
                    ensure_ascii=False,
                    indent=1,
                )
                + "\n",
                encoding="utf-8",
            )
        return code

    months = list(dict.fromkeys(args.month))
    if not months or len(months) > MAX_MONTHS or not all(MONTH.match(m) for m in months):
        message = f"--month YYYYMM 1~{MAX_MONTHS}개가 필요하다"
        out(f"[probe_kis_option_board] {message}")
        return finish(EXIT_USAGE, message)
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            env.update(
                read_env_file(Path(args.env_file), [*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS])
            )
        except OSError as exc:
            message = f"자격 파일을 읽지 못했다({type(exc).__name__})"
            out(f"[probe_kis_option_board] {message}")
            return finish(EXIT_USAGE, message)
    try:
        credentials = QuoteCredentials.from_env(env)
    except ProviderError as exc:
        out(f"[probe_kis_option_board] 자격 거부: {exc}")
        return finish(EXIT_PROVIDER, f"자격 거부: {exc}")
    owned = client is None
    http = client if client is not None else httpx.Client()
    try:
        kis = KisQuoteClient(
            credentials,
            http,
            token_cache_dir=Path(args.token_cache_dir) if args.token_cache_dir else None,
            sleep=sleep,
            min_interval_s=MIN_INTERVAL_S,
        )
        for month in months:
            result = probe_month(kis, month)
            results.append(result)
            out(
                f"[probe_kis_option_board] {json.dumps(result, ensure_ascii=False, sort_keys=True)}"
            )
    except Exception as exc:  # noqa: BLE001 — the scheduled run must leave its file
        message = f"묻는 중 실패: {type(exc).__name__}"
        out(f"[probe_kis_option_board] {message}")
        return finish(EXIT_PROVIDER, message)
    finally:
        if owned:
            http.close()
    if all("error" in r for r in results):
        return finish(EXIT_PROVIDER, "모든 월물이 오류")
    return finish(EXIT_OK)


if __name__ == "__main__":
    raise SystemExit(main())
