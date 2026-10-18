#!/usr/bin/env python3
"""KIS 국내 지수선물(코스피200·코스닥150) 시세 가용성 probe (read-only).
⚠️ 역사 probe — 2026-08-02 확정: 아래 `101W09` 계열 후보는 전부 오염(포털 예시 문자열)이었고
권위 코드 = 마스터 6자리 `A01`+연도끝자리+결제월(예 A01609, 야간은 FID_COND_MRKT_DIV_CODE=CM).
현행 probe = scripts/probe_kis_night_futures.py · 배선 = stockbot/markets/kr/sources/kr_night_futures.py(근월물 · 파서).


**목적**(owner 2026-07-22): *"장마감해도 코스피 선물이나 코스닥 선물로 실시간 확인할 수 있잖아"*.
Yahoo 는 이 소스가 되지 못한다(실측 2026-07-22: FUTURE 타입에 KR 물 부재 · 지수 ^KS200/^KS11/^KQ11
는 야간 미갱신·18:05 고정). KIS 는 owner 가 *"다 신청 되어있다"* 고 확인했고, 해외선물 probe
(`probe_kis_futures.py`)에서 `CNHU24 rt_cd=0` 으로 권한이 실증됐다. 남은 것은 **국내 선물** TR·
종목코드 계약 확정이다 — 이 스크립트가 응답으로 확정한다.

**판정 기준** — 응답으로만 판단하고 추측하지 않는다:
  · rt_cd=0 + 가격 필드 유효   → 사용 **가능**(그 TR·코드를 surface_export 에 등재)
  · 권한/미신청 계열 오류      → 사용 불가(owner 가 KIS 에서 해당 시세 신청 필요)
  · TR/파라미터/코드 오류      → 계약 미확정(후보를 더 시도)

TR·path·종목코드는 **미검증 후보**다. 확정 결과는 코드 주석과 `scripts/README.md` 에 남긴다.

read-only 시세 조회만 한다 — 주문 능력 없음(build_quote_client = 계좌 필드 없는 quote-only config).
⚠️ 가동 중 러너와 **앱키 rate-limit 을 공유**한다(프로세스 전역·EGW00201). 호출을 최소로 유지한다.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

# 국내 선물옵션 시세 후보(미검증) — (라벨, TR, path, 시장구분코드)
_ENDPOINTS: tuple[tuple[str, str, str, str], ...] = (
    ("선물옵션 현재가", "FHMIF10000000",
     "/uapi/domestic-futureoption/v1/quotations/inquire-price", "F"),
    ("선물옵션 호가", "FHMIF10010000",
     "/uapi/domestic-futureoption/v1/quotations/inquire-asking-price", "F"),
)

# 코스피200 선물 종목코드 후보(미검증). KRX 선물 코드 = 상품(101) + 월물문자 + 연.
# 코스닥150 선물 = 106 계열. 실코드는 응답으로 확정한다.
_CODE_CANDIDATES: tuple[str, ...] = (
    "101W09", "101W12", "101S09", "101V09", "105W09", "106W09",
)

_PRICE_KEYS = ("futs_prpr", "stck_prpr", "prpr", "last_price", "bstp_nmix_prpr")


def _price_of(out: dict) -> str | None:
    for k in _PRICE_KEYS:
        v = out.get(k)
        if v not in (None, ""):
            return f"{k}={v}"
    return None


def probe(env_file: str, codes: tuple[str, ...]) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    ok = False
    for label, tr, path, mrkt in _ENDPOINTS:
        print(f"\n=== {label} (TR={tr}) ===")
        for code in codes:
            try:
                r = client.query(
                    tr_id=tr, path=path,
                    params={"FID_COND_MRKT_DIV_CODE": mrkt, "FID_INPUT_ISCD": code},
                )
            except KisApiError as exc:
                print(f"  {code:8} KisApiError: {str(exc)[:110]}")
                continue
            except Exception as exc:
                print(f"  {code:8} {type(exc).__name__}: {str(exc)[:110]}")
                continue
            rt = r.get("rt_cd")
            # KIS 국내선물은 output1/2/3 로 나뉘어 온다(실측 2026-07-22) — 전부 훑는다.
            out: dict = {}
            for key in ("output", "output1", "output2", "output3"):
                v = r.get(key)
                if isinstance(v, dict):
                    out.update({f"{key}.{k}": vv for k, vv in v.items()})
                elif isinstance(v, list) and v and isinstance(v[0], dict):
                    out.update({f"{key}[0].{k}": vv for k, vv in v[0].items()})
            px = _price_of({k.split(".", 1)[-1]: v for k, v in out.items()}) if out else None
            print(f"  {code:8} rt_cd={rt} msg={str(r.get('msg1'))[:44]} {px or ''}")
            if rt == "0" and isinstance(out, dict) and out:
                nz = {k: v for k, v in out.items() if v not in (None, "")}
                print(f"           필드 {len(out)}개 · 값있음 {len(nz)}개")
                if nz:
                    print(f"           값: "
                          f"{json.dumps(dict(list(nz.items())[:10]), ensure_ascii=False)}")
                    if px:
                        ok = True
                else:
                    # 전 필드가 빈 문자열 = TR 은 맞고 종목코드가 없는 것(응답 자체는 정상처리).
                    print(f"           전 필드 공백 → 코드 불일치. 필드명: {list(out)[:14]}")
            elif rt == "0":
                print(f"           output 없음 · 응답 키: {list(r)[:10]}")

    print("\n=== 판정 ===")
    print("사용 가능 — 위 TR·코드로 국내 지수선물 시세 조회됨" if ok else
          "미확정 — 유효 가격을 낸 조합 없음(TR·코드 후보 재조사 필요)")
    return 0 if ok else 1


def probe_index_realtime(env_file: str) -> None:
    """실시간 지수(FHMIF10000000 output2/3) + 지수 일봉(FHKUP03500100) 코스피/코스닥 확인.

    owner 2026-07-22: *"장마감 이후면 그냥 마지막 포착된 지수값 보여주고 그걸 기록하면 되는 거지"*.
    선물 코드 확정을 기다릴 필요 없이 **지금 KIS 로 얻어지는 지수값**이 그 요구를 충족한다.
    일봉 TR 은 메모리에 이미 확정돼 있었다(2026-06-03 probe: FHKUP03500100 · U · 0001 · NEWEST-FIRST ·
    ``bstp_nmix_prpr``=종가) — KRX 스크래핑 대신 이 경로를 쓰면 코스닥 결손도 KIS 로 채울 수 있다.
    """
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    print("\n=== 실시간 지수 (FHMIF10000000) ===")
    try:
        r = client.query(tr_id="FHMIF10000000",
                         path="/uapi/domestic-futureoption/v1/quotations/inquire-price",
                         params={"FID_COND_MRKT_DIV_CODE": "F", "FID_INPUT_ISCD": "101W09"})
        for k in ("output2", "output3"):
            v = r.get(k) or {}
            if v:
                print(f"  {k}: {v.get('hts_kor_isnm')} = {v.get('bstp_nmix_prpr')} "
                      f"({v.get('bstp_nmix_prdy_ctrt')}%)")
    except Exception as exc:
        print(f"  오류 {type(exc).__name__}: {str(exc)[:90]}")

    print("\n=== 지수 일봉 (FHKUP03500100 · 메모리 확정 TR) ===")
    for iscd, label in (("0001", "코스피"), ("1001", "코스닥"), ("2001", "KOSPI200")):
        try:
            d = client.query(
                tr_id="FHKUP03500100",
                path="/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice",
                params={"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": iscd,
                        "FID_INPUT_DATE_1": "20260714", "FID_INPUT_DATE_2": "20260721",
                        "FID_PERIOD_DIV_CODE": "D"},
            )
        except Exception as exc:
            print(f"  {iscd} {label:9} 오류 {type(exc).__name__}: {str(exc)[:70]}")
            continue
        rows = d.get("output2") or []
        n = len(rows) if isinstance(rows, list) else 0
        head = rows[0] if n else {}
        print(f"  {iscd} {label:9} rt_cd={d.get('rt_cd')} 행={n} "
              f"최신={head.get('stck_bsop_date')} 종가={head.get('bstp_nmix_prpr')}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--env-file", default="env/trade.env")
    ap.add_argument("--codes", nargs="*", default=list(_CODE_CANDIDATES))
    ap.add_argument("--index", action="store_true",
                    help="선물 대신 실시간 지수 + 지수 일봉(코스피/코스닥) 확인")
    a = ap.parse_args()
    if a.index:
        probe_index_realtime(a.env_file)
        return 0
    return probe(a.env_file, tuple(a.codes))


if __name__ == "__main__":
    raise SystemExit(main())
