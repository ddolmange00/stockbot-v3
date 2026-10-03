"""한국예탁결제원 증권대차(data.go.kr 15157426 ``한국예탁결제원_증권대차서비스_GW``) → 종목 ``features`` (DAT-24 KR ⑤, 관측 전용 ·
가중 0, KIS 대차 교차검증용).

계획에 적힌 15001149 는 포털에서 사라졌다(2026-10-03 ``catalog/15001149`` = "존재하지 않습니다") — 같은 제공기관의 GW 판
15157426 이 후속이다(2026-02-10 등록, XML, **활용신청 자동승인**, 이용허락 = 공공누리 제2유형 출처표시·**상업적 이용금지**
— 개인 데스크 관측은 범위 안, 재배포 금지). 오퍼레이션(포털 swagger 실독):

| 묶음 | 오퍼레이션 | 인자 | 칸 |
|---|---|---|---|
| ``kr_slb_rank`` | ``getSlbStockRank`` 주식대차종목순위 | ``stdDt`` · ``rankTpcd``(1 잔고금액 · 2 체결금액 · 3 상환금액 · 4 일잔고변동율) | ``rnum`` · ``isin`` · ``shotnIsin``(KSD 자체 단축코드) · ``korSecnNm`` · ``slbTrRemQty`` · ``matcQty`` · ``redQty`` · ``recallRedQty`` · ``remAmt``(원) |
| ``kr_slb`` | ``getSlbDealingByIsin`` 종목별대차거래현황 | ``isin`` | ``stdDt`` · ``slbTrRemQty``(잔고 주식수) · ``matcQty``(체결) · ``redQty``(상환) |

* feature = ``kr_slb_rank__{rem_qty,matc_qty,red_qty,recall_red_qty,rem_amt}`` + ``kr_slb_rank__rank_{rem_amt,matc_amt,red_amt,
  rem_chg}``(순위 = ``rnum``) · ``kr_slb__{rem_qty,matc_qty,red_qty}`` (QTY 정수). ``ts_ns`` = 기준일 15:30 KST 라벨, 가용 시각 =
  수신 순간(게시 시각 없음).
* 종목 판정: ISIN → KRX 단축코드 → symbol master. 단축코드 = ``shotnIsin`` 이 6자리(또는 ``A``+6자리)일 때 그것, 아니면 KRX
  종목기본정보의 ISIN↔단축코드 표(``--krx-isin``, ``KRX_OPENAPI_KEY`` 2회 호출)에서. 둘 다 없으면 미판정(ISIN 가운데 6자리로
  추측하지 않는다 — 우선주 ``005935`` 의 ISIN 은 ``KR7005931001`` 이다).
* 종목별 이력 대상 ISIN = ``--isins`` + 이번 실행 순위 응답에 나온 ISIN(순위 상위) + ``--all-isins``(KRX 표 전부, 하루 수천 호출 —
  개발계정 10,000건 안).
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Mapping
from datetime import datetime, timedelta

from ...normalize.features import instrument_feature_row
from ...normalize.relations import exact_decimal
from ..base import ProviderError, as_text
from ..open_data import KST, Collected, Pending, day_of, decimal_text, kr_close_label_ns
from ..public_http import PublicHttp
from . import datagokr

SOURCE_ID = "ksd_slb"
PROVIDER_VERSION = "1.0.0"
BASE = "https://apis.data.go.kr/B552481/SlbSvc/"
RANK_TYPES = {"1": "rem_amt", "2": "matc_amt", "3": "red_amt", "4": "rem_chg"}
RANK_QTY = (
    ("slbTrRemQty", "rem_qty"),
    ("matcQty", "matc_qty"),
    ("redQty", "red_qty"),
    ("recallRedQty", "recall_red_qty"),
    ("remAmt", "rem_amt"),
)
ISIN_QTY = (("slbTrRemQty", "rem_qty"), ("matcQty", "matc_qty"), ("redQty", "red_qty"))
DEFAULT_DAYS = 5
MAX_CONSECUTIVE_FAILURES = 5


def short_code(shotn: str, isin: str, isin_map: Mapping[str, str]) -> str | None:
    text = as_text(shotn).upper()
    if len(text) == 7 and text[0] == "A" and text[1:].isalnum():
        return text[1:]
    if len(text) == 6 and text.isalnum():
        return text
    return isin_map.get(as_text(isin).upper())


def _qty(instrument: str, feature: str, ts_ns: int, available: int, value, revision: str) -> dict:
    number = decimal_text(value)
    exact = (
        exact_decimal(number)
        if number is not None and number == number.to_integral_value()
        else None
    )
    row = instrument_feature_row(
        instrument,
        feature,
        ts_ns,
        available,
        kind="QTY",
        raw=exact[0] if exact else None,
        scale=exact[1] if exact else None,
        quality=None if exact else "MISSING",
    )
    row["_rev"] = revision
    return row


class KsdLendingSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        service_key: str,
        sets: Iterable[str] = ("kr_slb_rank", "kr_slb"),
        days: int = DEFAULT_DAYS,
        isin_map: Mapping[str, str] | None = None,
        isins: Iterable[str] = (),
        all_isins: bool = False,
        max_calls: int = 3_000,
        now_ns: Callable[[], int],
    ) -> None:
        if not service_key:
            raise ProviderError(
                "data.go.kr 서비스키 환경변수가 비었다 — 15157426 활용신청(자동승인) 뒤 키를 DATA_GO_KR_API_KEY 로"
            )
        self._sets = tuple(sets)
        unknown = [s for s in self._sets if s not in ("kr_slb_rank", "kr_slb")]
        if unknown:
            raise ProviderError(f"모르는 KSD 묶음: {unknown}")
        self._http = http
        self._key = datagokr.normalize_service_key(service_key)
        self._days = days
        self._isin_map = {k.upper(): v for k, v in (isin_map or {}).items()}
        self._isins = {i.strip().upper() for i in isins if i.strip()}
        self._all = all_isins
        self._max_calls = max_calls
        self._now_ns = now_ns
        self._quota_hit = False

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "KR")
        today = datetime.fromtimestamp(int(self._now_ns()) / 1e9, KST).date()
        seen_isins: dict[str, str | None] = {}
        if "kr_slb_rank" in self._sets:
            for offset in range(self._days):
                day = today - timedelta(days=offset)
                if day.weekday() >= 5:
                    continue
                self._rank_day(out, day, seen_isins)
                if self._quota_hit:
                    break
        if "kr_slb" in self._sets and not self._quota_hit:
            targets = set(self._isins) | set(seen_isins)
            if self._all:
                targets |= set(self._isin_map)
            self._history(out, sorted(targets), seen_isins)
        out.calls = self._http.calls
        return out

    def _rank_day(self, out: Collected, day, seen_isins: dict[str, str | None]) -> None:
        ts_ns = kr_close_label_ns(day)
        by_isin: dict[str, dict] = {}
        for code, name in RANK_TYPES.items():
            if self._http.calls >= self._max_calls:
                out.note(f"ksd_slb: 호출 상한 {self._max_calls} — {day} 순위 {name} 부터 미수집")
                return
            try:
                fetched, rows, _total = datagokr.call(
                    self._http,
                    BASE + "getSlbStockRank",
                    self._key,
                    {"stdDt": day.strftime("%Y%m%d"), "rankTpcd": code},
                    "ksd:getSlbStockRank",
                )
            except datagokr.QuotaExhausted as exc:
                self._quota_hit = True
                out.note(f"ksd_slb: {exc} — {day} 순위 {name} 부터·종목별 이력 미수집")
                break
            revision = f"{SOURCE_ID}:rank:{day}:{code}:{fetched.sha256[:16]}"
            if not rows:
                out.note(f"ksd_slb {day} 순위 {name}: 행 없음(휴장·미게시)")
                continue
            out.revisions.append(revision)
            for row in rows:
                isin = as_text(row.get("isin")).upper()
                if not isin:
                    continue
                entry = by_isin.setdefault(
                    isin,
                    {
                        "row": row,
                        "ranks": {},
                        "revision": revision,
                        "received": fetched.received_ns,
                    },
                )
                entry["ranks"][name] = row.get("rnum")
        for isin, entry in by_isin.items():
            symbol = short_code(entry["row"].get("shotnIsin", ""), isin, self._isin_map)
            seen_isins.setdefault(isin, symbol)
            if symbol is None:
                out.note(
                    f"ksd_slb: {isin} 단축코드 불명(shotnIsin={as_text(entry['row'].get('shotnIsin'))!r}) — 미판정"
                )
                continue
            available = max(entry["received"], ts_ns)

            def make(ids, entry=entry, available=available):
                rows = [
                    _qty(
                        ids[0],
                        f"kr_slb_rank__{name}",
                        ts_ns,
                        available,
                        entry["row"].get(key),
                        entry["revision"],
                    )
                    for key, name in RANK_QTY
                ]
                for rank_name in RANK_TYPES.values():
                    rows.append(
                        _qty(
                            ids[0],
                            f"kr_slb_rank__rank_{rank_name}",
                            ts_ns,
                            available,
                            entry["ranks"].get(rank_name),
                            entry["revision"],
                        )
                    )
                return rows

            out.pending.append(
                Pending("features", ((symbol, None),), make, (True,), f"slb_rank:{isin}:{day}")
            )

    def _history(self, out: Collected, isins: list[str], seen: Mapping[str, str | None]) -> None:
        failures = 0
        for index, isin in enumerate(isins):
            if self._http.calls >= self._max_calls:
                out.note(
                    f"ksd_slb: 호출 상한 {self._max_calls} — 남은 ISIN {len(isins) - index}개 미수집"
                )
                return
            symbol = seen.get(isin) or self._isin_map.get(isin)
            if symbol is None:
                out.note(f"ksd_slb: {isin} 단축코드 불명 — 이력 미수집")
                continue
            try:
                fetched, rows, _total = datagokr.call(
                    self._http,
                    BASE + "getSlbDealingByIsin",
                    self._key,
                    {"isin": isin},
                    "ksd:getSlbDealingByIsin",
                )
            except datagokr.QuotaExhausted as exc:
                out.note(f"ksd_slb: {exc} — 남은 ISIN {len(isins) - index}개 미수집")
                return
            except ProviderError as exc:
                failures += 1
                out.note(f"ksd_slb: {isin} 실패 — {exc}")
                if failures >= MAX_CONSECUTIVE_FAILURES and index + 1 == failures:
                    out.note("ksd_slb: 처음 5개 연속 실패 — 이력 중단(키·활용신청 확인)")
                    return
                continue
            failures = 0
            revision = f"{SOURCE_ID}:isin:{isin}:{fetched.sha256[:16]}"
            if not rows:
                continue
            out.revisions.append(revision)
            dated = [(day_of(as_text(r.get("stdDt"))), r) for r in rows]
            dated = [(d, r) for d, r in dated if d is not None]

            def make(ids, dated=dated, revision=revision, received=fetched.received_ns):
                built = []
                for day, row in dated:
                    ts_ns = kr_close_label_ns(day)
                    built.extend(
                        _qty(
                            ids[0],
                            f"kr_slb__{name}",
                            ts_ns,
                            max(received, ts_ns),
                            row.get(key),
                            revision,
                        )
                        for key, name in ISIN_QTY
                    )
                return built

            out.pending.append(Pending("features", ((symbol, None),), make, (True,), f"slb:{isin}"))


def isin_map_from_krx(rows_by_endpoint: Mapping[str, list[Mapping[str, object]]]) -> dict[str, str]:
    """KRX 종목기본정보 행(``ISU_CD`` = 표준코드 ISIN · ``ISU_SRT_CD`` = 단축코드) → ISIN → 단축코드."""
    out: dict[str, str] = {}
    for rows in rows_by_endpoint.values():
        for row in rows:
            isin, short = as_text(row.get("ISU_CD")).upper(), as_text(row.get("ISU_SRT_CD")).upper()
            if len(isin) == 12 and len(short) == 6:
                out[isin] = short
    return out


__all__ = [
    "BASE",
    "PROVIDER_VERSION",
    "RANK_TYPES",
    "SOURCE_ID",
    "KsdLendingSource",
    "isin_map_from_krx",
    "short_code",
]
