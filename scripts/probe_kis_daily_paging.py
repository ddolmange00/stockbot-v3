#!/usr/bin/env python3
"""KIS 국내 일봉/분봉 read-only probe — 이력 확장 전 미확인 3건을 실측으로 닫는다.

배경: 당시 분석 경로(구 Python 생산자, 2026-10-18 Rust `stock-analysis company-kr` 로 대체)가 일봉을 1콜(180일)만
받아 실물 ChartSeries 가 정확히 100봉에서 잘려 있다(data/observe/chart_series/*.json).
100 이라는 딱 떨어지는 수는 "요청 기간"이 아니라 "TR 레코드 캡"을 시사하지만, 캡·페이징·정렬은
추정 대상이 아니라 실측 대상이다(원칙 A).

닫는 항목:
  D-1  inquire-daily-itemchartprice(FHKST03010100) 1콜 최대 레코드 수 (캡이 존재하는가·몇 개인가)
  D-2  종료일(FID_INPUT_DATE_2)을 과거로 옮기는 페이징이 되는가 · 경계 포함/제외(중복 행 수)
  D-3  응답 정렬 방향 (newest-first / oldest-first)
  M-1  당일분봉(FHKST03010200)이 전일 이전으로 넘어가는가 (조회 가능 과거 범위)
  M-2  일별분봉(FHKST03010230 후보)로 과거 날짜의 분봉을 받을 수 있는가

주문은 내지 않는다(시세 조회 TR 전용, 계정없는 quote 클라이언트). 키·토큰은 출력하지 않는다.
가격·일자는 공개 시세정보다.

호출 예산: 일봉 3콜 + 분봉 2콜 = 총 5콜(각 probe 는 --skip-* 로 끌 수 있다).
`--minute-depth YYYYMMDD` 는 그 일자 1콜만 쏘는 별도 모드다(과거 소급 경계 관측).
휴장일에도 유효하다(이력 조회 — 세션 무관).

실행: .venv/bin/python -m scripts.probe_kis_daily_paging [SYMBOL]
        [--skip-minute] [--skip-daily] [--minute-depth YYYYMMDD]
기본 종목: 005930(삼성전자 — 결측 없는 최장 이력).
"""
from __future__ import annotations

import os
import sys
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_KST = ZoneInfo("Asia/Seoul")
_DAILY_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"
_MINUTE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-time-itemchartprice"
# M-2 후보 — 저장소 어디에도 배선돼 있지 않은 미검증 TR/경로다. 성공하면 과거 분봉 경로가 열리고,
# 실패하면 "이 TR/경로 조합으로는 불가"까지만 사실로 남긴다(경로 오기와 권한 부재는 구별 불가).
_DAILY_MINUTE_TR = "FHKST03010230"
_DAILY_MINUTE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice"

_calls = 0


def _daily_params(symbol: str, start: str, end: str) -> dict[str, str]:
    return {
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": symbol,
        "FID_INPUT_DATE_1": start,
        "FID_INPUT_DATE_2": end,
        "FID_PERIOD_DIV_CODE": "D",
        "FID_ORG_ADJ_PRC": "0",
    }


def _rows(payload: object) -> list[dict]:
    rows = payload.get("output2") if isinstance(payload, dict) else None
    if not isinstance(rows, list):
        return []
    return [row for row in rows if isinstance(row, dict)]


def _dates(rows: list[dict]) -> list[str]:
    return [str(row.get("stck_bsop_date", "")).strip() for row in rows]


def _query(client, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
    global _calls
    _calls += 1
    return client.query(tr_id=tr_id, path=path, params=params)


def _probe_daily(client, symbol: str) -> None:
    """D-1/D-2/D-3 — 캡·페이징·정렬을 3콜로 관측한다."""
    print(f"\n── D 일봉 페이징 ({symbol}) " + "─" * 46)
    tr_id = client.config.tr_ids.daily_chart
    today = datetime.now(_KST)
    end = today.strftime("%Y%m%d")
    wide_start = (today - timedelta(days=3000)).strftime("%Y%m%d")

    page1 = _query(
        client, tr_id=tr_id, path=_DAILY_PATH,
        params=_daily_params(symbol, wide_start, end),
    )
    rows1 = _rows(page1)
    dates1 = _dates(rows1)
    if not dates1:
        print(f"  [D-1] call#1 tr={tr_id} 요청기간 {wide_start}~{end}: output2 비어 있음 — probe 중단")
        return
    direction = "newest-first" if dates1[0] > dates1[-1] else "oldest-first"
    print(
        f"  [D-1] call#1 요청기간 {wide_start}~{end}(약 3000일) → output2 {len(rows1)}행 "
        f"| 응답[0]={dates1[0]} 응답[-1]={dates1[-1]} | 정렬={direction}"
    )
    print(
        f"        실제 커버 구간 {min(dates1)}~{max(dates1)} "
        f"(요청 시작일 {wide_start} 대비 {'캡으로 잘림' if min(dates1) > wide_start else '전부 반환'})"
    )
    print(f"        output1 keys = {sorted(page1.get('output1', {}).keys()) if isinstance(page1.get('output1'), dict) else 'none'}")

    oldest = min(dates1)
    page2 = _query(
        client, tr_id=tr_id, path=_DAILY_PATH,
        params=_daily_params(symbol, wide_start, oldest),
    )
    rows2 = _rows(page2)
    dates2 = [d for d in _dates(rows2) if d]
    overlap2 = sorted(set(dates1) & set(dates2))
    print(
        f"  [D-2a] call#2 종료일=page1 최고(最古) {oldest}(경계 포함 테스트) → {len(rows2)}행 "
        f"| 구간 {min(dates2) if dates2 else '-'}~{max(dates2) if dates2 else '-'} "
        f"| page1 과 중복 {len(overlap2)}행 {overlap2[:3]}"
    )

    step_end = (datetime.strptime(oldest, "%Y%m%d") - timedelta(days=1)).strftime("%Y%m%d")
    page3 = _query(
        client, tr_id=tr_id, path=_DAILY_PATH,
        params=_daily_params(symbol, wide_start, step_end),
    )
    rows3 = _rows(page3)
    dates3 = [d for d in _dates(rows3) if d]
    overlap3 = sorted(set(dates1) & set(dates3))
    print(
        f"  [D-2b] call#3 종료일={step_end}(최고일-1D · 경계 제외 테스트) → {len(rows3)}행 "
        f"| 구간 {min(dates3) if dates3 else '-'}~{max(dates3) if dates3 else '-'} "
        f"| page1 과 중복 {len(overlap3)}행 {overlap3[:3]}"
    )
    if dates3:
        span = len(set(dates1) | set(dates2) | set(dates3))
        print(f"  [D-3] 3콜 누적 고유 거래일 {span}개 — 커버 {min(dates3)}~{max(dates1)}")


def _probe_minute(client, symbol: str) -> None:
    """M-1/M-2 — 분봉의 조회 가능 과거 범위를 2콜로 관측한다(구현 아님·판단자료)."""
    print(f"\n── M 분봉 과거범위 ({symbol}) " + "─" * 44)
    tr_id = client.config.tr_ids.minute_chart
    anchor = "090500"  # 장 초반 앵커 — 30봉이 전일로 넘어가면 즉시 드러난다
    try:
        payload = _query(
            client, tr_id=tr_id, path=_MINUTE_PATH,
            params={
                "FID_ETC_CLS_CODE": "",
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_HOUR_1": anchor,
                "FID_PW_DATA_INCU_YN": "Y",
            },
        )
    except KisApiError as exc:
        print(f"  [M-1] call#4 tr={tr_id} 실패: {exc}")
    else:
        rows = _rows(payload)
        dates = sorted({d for d in _dates(rows) if d})
        times = sorted({str(row.get("stck_cntg_hour", "")).strip() for row in rows})
        print(
            f"  [M-1] call#4 tr={tr_id} anchor={anchor} 과거포함=Y → {len(rows)}행 "
            f"| 거래일 {dates} | 시각 {times[0] if times else '-'}~{times[-1] if times else '-'}"
        )
        print(
            "        판정: 거래일이 1개면 당일(최근 거래일) 세션 한정 — 앵커를 내려도 전일로 넘어가지 않는다."
        )

    past_day = None
    for back in range(1, 8):
        day = datetime.now(_KST) - timedelta(days=back)
        if day.weekday() < 5:
            past_day = day.strftime("%Y%m%d")
            break
    try:
        payload = _query(
            client, tr_id=_DAILY_MINUTE_TR, path=_DAILY_MINUTE_PATH,
            params={
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_HOUR_1": "153000",
                "FID_INPUT_DATE_1": past_day or "",
                "FID_PW_DATA_INCU_YN": "Y",
                "FID_FAKE_TICK_INCU_YN": "N",
            },
        )
    except KisApiError as exc:
        print(
            f"  [M-2] call#5 tr={_DAILY_MINUTE_TR} path={_DAILY_MINUTE_PATH} "
            f"date={past_day} 실패: {exc}"
        )
        print("        판정 한계: 경로/TR 오기와 권한 부재를 이 결과만으로는 구별할 수 없다.")
    else:
        rows = _rows(payload)
        dates = sorted({d for d in _dates(rows) if d})
        times = sorted({str(row.get("stck_cntg_hour", "")).strip() for row in rows})
        print(
            f"  [M-2] call#5 tr={_DAILY_MINUTE_TR} date={past_day} → {len(rows)}행 "
            f"| 거래일 {dates} | 시각 {times[0] if times else '-'}~{times[-1] if times else '-'}"
        )


def _probe_minute_depth(client, symbol: str, day: str) -> None:
    """M-2b — 일별분봉이 특정 과거 일자까지 닿는지 1콜로 확인한다(과거범위 경계 관측)."""
    print(f"\n── M-2b 일별분봉 소급 범위 ({symbol} · {day}) " + "─" * 24)
    try:
        payload = _query(
            client, tr_id=_DAILY_MINUTE_TR, path=_DAILY_MINUTE_PATH,
            params={
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_HOUR_1": "153000",
                "FID_INPUT_DATE_1": day,
                "FID_PW_DATA_INCU_YN": "Y",
                "FID_FAKE_TICK_INCU_YN": "N",
            },
        )
    except KisApiError as exc:
        print(f"  요청일 {day}: 실패 {exc} → 그 시점은 조회 불가")
        return
    rows = _rows(payload)
    dates = sorted({d for d in _dates(rows) if d})
    times = sorted({str(row.get("stck_cntg_hour", "")).strip() for row in rows})
    if not rows:
        print(f"  요청일 {day}: 0행 — 이 일자는 소급 범위 밖(또는 휴장)")
        return
    print(
        f"  요청일 {day}: {len(rows)}행 | 거래일 {dates} "
        f"| 시각 {times[0] if times else '-'}~{times[-1] if times else '-'} → 소급 가능"
    )


def _resolve_env_file(argv: list[str]) -> tuple[str, list[str]]:
    if "--env-file" in argv:
        i = argv.index("--env-file")
        return argv[i + 1], argv[:i] + argv[i + 2:]
    for candidate in ("env/trade.env", "env/trader.paper.env"):
        if os.path.exists(candidate):
            return candidate, argv
    return "env/trade.env", argv  # 부재 — load_env 가 fail-loud


def main() -> int:
    env_file, argv = _resolve_env_file(sys.argv[1:])
    depth_day: str | None = None
    if "--minute-depth" in argv:
        i = argv.index("--minute-depth")
        depth_day = argv[i + 1]
        argv = argv[:i] + argv[i + 2:]
        if len(depth_day) != 8 or not depth_day.isdigit():
            print(f"--minute-depth must be YYYYMMDD: {depth_day!r}", file=sys.stderr)
            return 2
    args = [a for a in argv if not a.startswith("--")]
    symbol = (args[0] if args else "005930").strip()
    if len(symbol) != 6 or not symbol.isdigit():
        print(f"symbol must be six digits: {symbol!r}", file=sys.stderr)
        return 2

    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings, probe_auth=True)

    print(f"[kis-daily-paging-probe] symbol={symbol} read-only·주문 없음·키 미출력")
    if depth_day is not None:  # 단일 콜 모드 — 과거범위 경계만 관측
        _probe_minute_depth(client, symbol, depth_day)
        print(f"\n[done] KIS 호출 {_calls}건 · 주문 0건")
        return 0
    if "--skip-daily" not in argv:
        _probe_daily(client, symbol)
    if "--skip-minute" not in argv:
        _probe_minute(client, symbol)
    print(f"\n[done] KIS 호출 {_calls}건 · 주문 0건")
    return 0


if __name__ == "__main__":
    sys.exit(main())
