"""금융투자협회 종합통계(금융위원회_금융투자협회종합통계정보, data.go.kr 15094809) → ``MKT:KR`` features
(DAT-24 KR ④, 관측 전용 · 가중 0).

원천: ``https://apis.data.go.kr/1160100/service/GetKofiaStatisticsInfoService/<오퍼레이션>`` (JSON+XML, 이용허락 제한 없음,
활용신청 = 개발·운영 **자동승인**, 개발계정 하루 10,000건 — 포털 swagger, 2026-10-03 실독). 쓰는 오퍼레이션:

| 묶음 | 오퍼레이션 | 칸(swagger 표기 그대로) |
|---|---|---|
| ``credit`` | ``getGrantingOfCreditBalanceInfo`` 신용공여잔고추이 | ``crdTrFingWhl·Scrs·Kosdaq``(신용거래융자) · ``crdTrLndrWhl·Scrs·Kosdaq``(대주) · ``sbscCapLn``(청약자금대출) · ``dpsgScrtMogFing``(예탁증권담보융자) |
| ``funds`` | ``getSecuritiesMarketTotalCapitalInfo`` 증시자금추이 | ``invrDpsgAmt``(투자자예탁금, 장내파생 예수금 제외) · ``onbdDrvPrdTrRcAdvAmt``(장내파생 예수금) · ``toCstRpchCndBndSlgBal``(대고객 RP 매도잔고) · ``brkTrdUcolMny``(위탁매매 미수금) · ``brkTrdUcolMnyVsOppsTrdAmt``(미수금 대비 반대매매금액) · ``ucolMnyVsOppsTrdRlImpt``(반대매매비중 %) |

* feature = ``kofia_<묶음>_<칸 소문자>`` (STAT, **원문 단위** — swagger 가 금액 단위를 밝히지 않아 원·백만원을 추측하지
  않는다), ``ts_ns`` = 기준일(``basDt``) 15:30 KST 라벨(그날 잔고). 가용 시각 = 수신 순간(포털이 게시 시각을 주지 않는다 —
  KOFIA 는 보통 다음 영업일에 싣는다). 빈 칸 = MISSING.
* 기간: 매일은 최근 ``--days``(기본 7) 평일을 하루씩(``basDt`` 일치 검색), ``--backfill`` = ``basDt`` 없이 전 행을 1,000행씩.
* 키가 없으면(환경변수 비었음) 종료코드 2 + 사유 — 신청 방법: data.go.kr 로그인 → 데이터 15094809 "활용신청"(자동승인),
  발급된 일반 인증키(Decoding)를 ``DATA_GO_KR_API_KEY`` 로. 포털 키는 사용자 단위라 관세청(``CUSTOMS_API_KEY``)과 같은 값을 써도
  되지만, **이 데이터셋의 활용신청은 따로** 승인돼야 한다.
"""

from __future__ import annotations

from collections.abc import Callable
from datetime import datetime, timedelta

from ...normalize.features import market_feature_row
from ..base import ProviderError, as_text
from ..open_data import KST, Collected, day_of, decimal_text, kr_close_label_ns, token
from ..public_http import PublicHttp
from . import datagokr

SOURCE_ID = "kofia"
PROVIDER_VERSION = "1.0.0"
BASE = "https://apis.data.go.kr/1160100/service/GetKofiaStatisticsInfoService/"
OPERATIONS = {
    "credit": (
        "getGrantingOfCreditBalanceInfo",
        (
            "crdTrFingWhl",
            "crdTrFingScrs",
            "crdTrFingKosdaq",
            "crdTrLndrWhl",
            "crdTrLndrScrs",
            "crdTrLndrKosdaq",
            "sbscCapLn",
            "dpsgScrtMogFing",
        ),
    ),
    "funds": (
        "getSecuritiesMarketTotalCapitalInfo",
        (
            "invrDpsgAmt",
            "onbdDrvPrdTrRcAdvAmt",
            "toCstRpchCndBndSlgBal",
            "brkTrdUcolMny",
            "brkTrdUcolMnyVsOppsTrdAmt",
            "ucolMnyVsOppsTrdRlImpt",
        ),
    ),
}
DEFAULT_DAYS = 7
PAGE = 1_000
MAX_PAGES = 200


class KofiaStatsSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        service_key: str,
        sets: tuple[str, ...] = tuple(OPERATIONS),
        days: int = DEFAULT_DAYS,
        backfill: bool = False,
        now_ns: Callable[[], int],
    ) -> None:
        if not service_key:
            raise ProviderError(
                "data.go.kr 서비스키 환경변수가 비었다 — 15094809 활용신청(자동승인) 뒤 키를 DATA_GO_KR_API_KEY 로"
            )
        unknown = [s for s in sets if s not in OPERATIONS]
        if unknown:
            raise ProviderError(f"모르는 KOFIA 묶음: {unknown} (가능: {', '.join(OPERATIONS)})")
        self._http = http
        self._key = datagokr.normalize_service_key(service_key)
        self._sets = sets
        self._days = days
        self._backfill = backfill
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "KR")
        today = datetime.fromtimestamp(int(self._now_ns()) / 1e9, KST).date()
        for name in self._sets:
            operation, fields = OPERATIONS[name]
            if self._backfill:
                for page in range(1, MAX_PAGES + 1):
                    fetched, rows, total = datagokr.call(
                        self._http,
                        BASE + operation,
                        self._key,
                        {"numOfRows": str(PAGE), "pageNo": str(page)},
                        f"kofia:{operation}",
                    )
                    self._rows(out, name, fields, rows, fetched)
                    if not rows or (total is not None and page * PAGE >= total):
                        break
                continue
            empty = []
            for offset in range(self._days):
                day = today - timedelta(days=offset)
                if day.weekday() >= 5:
                    continue
                fetched, rows, _total = datagokr.call(
                    self._http,
                    BASE + operation,
                    self._key,
                    {"basDt": day.strftime("%Y%m%d"), "numOfRows": "10", "pageNo": "1"},
                    f"kofia:{operation}",
                )
                if not rows:
                    empty.append(day.isoformat())
                self._rows(out, name, fields, rows, fetched)
            if empty:
                out.note(
                    f"kofia {name}: 행 없는 기준일 {empty} — 휴장·미게시(다음 실행이 다시 본다)"
                )
        out.calls = self._http.calls
        return out

    def _rows(self, out: Collected, name: str, fields, rows, fetched) -> None:
        revision = f"{SOURCE_ID}:{name}:{fetched.sha256[:16]}"
        if rows:
            out.revisions.append(revision)
        built = []
        for row in rows:
            day = day_of(as_text(row.get("basDt")))
            if day is None:
                out.note(f"kofia {name}: basDt 없는 행 — 버림")
                continue
            ts_ns = kr_close_label_ns(day)
            available = max(fetched.received_ns, ts_ns)
            for field in fields:
                number = decimal_text(row.get(field))
                item = market_feature_row(
                    "KR",
                    f"kofia_{name}_{token(field)}",
                    ts_ns,
                    available,
                    kind="STAT",
                    value=float(number) if number is not None else None,
                )
                item["_rev"] = revision
                built.append(item)
        out.add("features", built)


__all__ = ["BASE", "OPERATIONS", "PROVIDER_VERSION", "SOURCE_ID", "KofiaStatsSource"]
