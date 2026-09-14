"""KIS 실시간 순위 TR → **실시간 universe seed** (SH-8.12 그룹 B).

owner 2026-07-22: *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로 파악가능하게"*.
KRX(pykrx/MDC)는 스크래핑·일단위라 장중 갱신이 없다. 이 모듈의 두 KIS 순위 TR 은 **장중 실시간**이다.

⚠️ **대체가 아니라 보완이다 (30행 상한 판정 = (b) · SH-8.12 그룹 B 결론)**

두 TR 모두 1콜 **30행**이고 `trade/shared/kis/client.py::query` 는 continuation 헤더(tr_cont)를
plumb 하지 않는다(``params`` 만 전달) — 즉 현재 클라이언트로는 30행이 상한이다. 그런데 대체 대상의
기대 카디널리티가 30행과 **차원이 다르다**:

- ``krx_universe.fetch_universe`` = 시장 전체 종목(수천). 소비자
  (``scan_orchestrator.run_scan`` → ``filter_universe``)가 시총 1000억·거래대금 50억으로 **걸러 쓰는**
  구조라 입력이 전체여야 한다. 30행으로 갈아끼우면 거래 universe 가 30종목으로 쪼그라든다.
- ``krx_breadth_provider`` = **시장 전체 tape**(모듈 docstring: *"a narrow rally is precisely 'the index
  rises while most of the ~2700 names fall'"*).

**breadth 를 순위 TR 로 대체하면 조용히 거짓값을 만든다** — 등락률 순위(``FHPST01700000``,
``fid_rank_sort_cls_code=0``)는 상승률 상위 30종목이라 **정의상 전부 advance** 다.
``market_breadth.compute_market_breadth`` 에 넣으면 adv=30·dec=0 → ``ad_ratio = float(adv) = 30.0``
→ ``ad_ratio >= ad_strong(2.0)`` → **health="STRONG" 이 영구 고정**된다. 게다가 ``min_members=20``
이라 30행은 "표본 부족" 가드(<20 → None)에 걸리지 않아 **fail-loud 없이 통과**한다. 측정 대상
(등락)으로 정렬된 표본을 그 등락의 모집단 통계로 쓰는 selection bias 이며, 원칙 D(데이터 정직성)
위반이자 "조용한 폴백 = 거짓 정상" 클래스다. → **이 모듈은 breadth 를 만들지 않는다.**

따라서 KRX 는 그대로 두고(전체 스냅샷 담당) 이 모듈은 **장중 실시간 축을 additive 로 얹는다**:
어제 완료봉 기준 universe 가 못 보는 "지금 터지고 있는 종목"의 **티커 목록**을 준다.

**왜 티커만 주는가(설계 의도이자 원칙A 준수)** — 소비 지점인 seed seam
(``scan_orchestrator._prepare_seed_scouts``)은 심볼 집합만 받고 BarData 는 ``raw`` 스냅샷에서
조인한다. 즉 가격·거래량 수치가 필요 없다. 마침 응답 필드 중 **실측 확정된 것이 티커/종목명뿐**이라
(아래 표) 수치 필드를 추측해 파싱하지 않아도 완결된다.

실측 확정 필드(2026-07-22 ``scripts/probe_kis_krx_replacement.py`` 실응답):
    FHPST01710000 volume-rank    output[].mksc_shrn_iscd  -> 티커 (실측: 252670)
    FHPST01700000 fluctuation    output[].stck_shrn_iscd  -> 티커 (실측: 303030)
                                 output[].hts_kor_isnm    -> 종목명 (실측: 지니틱스)

**미확인**: 위 3개 외 나머지 응답 필드(가격·거래량·등락률·순위번호 등)의 이름은 실응답으로 확인하지
않았다. volume-rank 의 종목명 키가 ``hts_kor_isnm`` 인지도 미확인이다 → 종목명은 있으면 읽고 없으면
None(honest, 날조 금지). 수치 필드가 필요해지면 probe 로 먼저 확정한다(추측 파싱 금지).

순위(rank)는 응답 배열 순서로 부여한다 — 순위 TR 이 rank-ordered 로 준다는 것은 TR 의 정의이며
별도 순위 필드에 의존하지 않는다.

## 실제 소비 경로 (2026-07-22 배선 완료 — "호출부 0" 아님)

    trade/infra/scan_orchestration.py::_build_realtime_seed_symbols   (INTRADAY_HOT·KR 전용 2콜)
      → execute_live_scan 이 run_scan_once / run_scan 에 ``realtime_seed_symbols=`` 로 전달
        → trade/observe/orchestration/scan_orchestrator.py::run_scan → _prepare_seed_scouts
          → REALTIME_SEED 태그(``trade.strategy.watchlist.REALTIME_SEED_TAG``) → candidate 파일

클라이언트는 ``_shared_quote_client_or_none`` 공유분을 재사용한다(P2-5 limiter — 앱키 단위
rate-limit 은 프로세스 전역이라 새 클라이언트를 만들면 스로틀이 단편화된다).
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# 실측 확정 TR·path·params (scripts/probe_kis_krx_replacement.py _CASES · 2026-07-22 rt_cd=0).
# params 는 실응답을 받은 조합 그대로다 — 임의 변형 금지(대소문자 포함: KIS 는 TR 별로 다르다).
VOLUME_RANK_TR_ID = "FHPST01710000"
VOLUME_RANK_PATH = "/uapi/domestic-stock/v1/quotations/volume-rank"
_VOLUME_RANK_PARAMS: dict[str, str] = {
    "FID_COND_MRKT_DIV_CODE": "J", "FID_COND_SCR_DIV_CODE": "20171",
    "FID_INPUT_ISCD": "0000", "FID_DIV_CLS_CODE": "0", "FID_BLNG_CLS_CODE": "0",
    "FID_TRGT_CLS_CODE": "111111111", "FID_TRGT_EXLS_CLS_CODE": "000000",
    "FID_INPUT_PRICE_1": "", "FID_INPUT_PRICE_2": "", "FID_VOL_CNT": "",
    "FID_INPUT_DATE_1": "",
}
# 실측 확정 티커 키 — TR 마다 다르다(volume-rank=mksc_, fluctuation=stck_). 공용화 금지.
VOLUME_RANK_TICKER_KEY = "mksc_shrn_iscd"

FLUCTUATION_RANK_TR_ID = "FHPST01700000"
FLUCTUATION_RANK_PATH = "/uapi/domestic-stock/v1/ranking/fluctuation"
_FLUCTUATION_RANK_PARAMS: dict[str, str] = {
    "fid_cond_mrkt_div_code": "J", "fid_cond_scr_div_code": "20170",
    "fid_input_iscd": "0000", "fid_rank_sort_cls_code": "0",
    "fid_input_cnt_1": "0", "fid_prc_cls_code": "0", "fid_input_price_1": "",
    "fid_input_price_2": "", "fid_vol_cnt": "", "fid_trgt_cls_code": "0",
    "fid_trgt_exls_cls_code": "0", "fid_div_cls_code": "0", "fid_rsfl_rate1": "",
    "fid_rsfl_rate2": "",
}
FLUCTUATION_RANK_TICKER_KEY = "stck_shrn_iscd"

# 종목명 키 — fluctuation 실측 확정 · volume-rank 미확인(부재 시 None, 날조 금지).
_NAME_KEY = "hts_kor_isnm"

# 1콜 상한(실측 30행). 대체 불가 판정의 근거 수치이자 상한 초과 시 계약 변화를 감지하는 기준.
KIS_RANK_ROWS_PER_CALL = 30


@dataclass(frozen=True)
class KisRankRow:
    """순위 응답 1행 — 실측 확정 필드만. 수치 필드는 의도적으로 없다(모듈 docstring 참조)."""

    ticker: str          # 6자리 단축코드
    rank: int            # 1-based, 응답 배열 순서
    name: str | None = None   # hts_kor_isnm(있을 때만) — 표시용, 판정에 쓰지 않는다


@dataclass(frozen=True)
class KisRankSnapshot:
    """순위 1콜 결과. 실패는 조용히 빈 값이 아니라 ``blank_reason`` 으로 드러낸다(원칙 D).

    ``rows`` 가 비었는데 ``blank_reason`` 이 None 인 상태는 만들지 않는다 — 소비자가 "데이터 없음"과
    "조회 실패"를 구분할 수 있어야 한다.
    """

    rows: tuple[KisRankRow, ...]
    tr_id: str
    blank_reason: str | None = None

    @property
    def symbols(self) -> frozenset[str]:
        return frozenset(r.ticker for r in self.rows)


def _valid_ticker(value: object) -> str | None:
    """KRX 단축코드(6자리 숫자)만 통과. 그 외 → None(행 skip·honest)."""
    if not isinstance(value, str):
        return None
    t = value.strip()
    return t if len(t) == 6 and t.isdigit() else None


def parse_rank_rows(payload: dict, *, ticker_key: str, tr_id: str) -> KisRankSnapshot:
    """순위 응답 → ``KisRankSnapshot``. 손상 행은 skip(로그), 빈 응답은 ``blank_reason``.

    ``ticker_key`` 는 TR 별 실측 확정 키(모듈 상수)를 넘긴다 — 키를 추측해 여러 후보를 훑지 않는다.
    rank 는 **유효 행의 순번**이 아니라 응답 배열 순번을 유지한다(skip 된 손상 행이 있어도 남은 행의
    상대 순위가 뒤틀리지 않게 — 순위 TR 의 의미는 배열 위치 그 자체다).
    """
    if not isinstance(payload, dict):
        return KisRankSnapshot(rows=(), tr_id=tr_id, blank_reason="payload_not_dict")
    output = payload.get("output")
    if not isinstance(output, list):
        return KisRankSnapshot(rows=(), tr_id=tr_id, blank_reason="output_missing_or_not_list")
    if not output:
        return KisRankSnapshot(rows=(), tr_id=tr_id, blank_reason="output_empty")

    rows: list[KisRankRow] = []
    skipped = 0
    for idx, item in enumerate(output, start=1):
        if not isinstance(item, dict):
            skipped += 1
            continue
        ticker = _valid_ticker(item.get(ticker_key))
        if ticker is None:
            skipped += 1
            continue
        raw_name = item.get(_NAME_KEY)
        name = raw_name.strip() if isinstance(raw_name, str) and raw_name.strip() else None
        rows.append(KisRankRow(ticker=ticker, rank=idx, name=name))

    if skipped:
        log.warning(
            "kis_rank_rows_skipped",
            extra={"tr_id": tr_id, "skipped": skipped, "kept": len(rows), "ticker_key": ticker_key},
        )
    if not rows:
        return KisRankSnapshot(rows=(), tr_id=tr_id, blank_reason="no_valid_rows")
    return KisRankSnapshot(rows=tuple(rows), tr_id=tr_id)


def _fetch(
    client: KisReadOnlyClient, *, tr_id: str, path: str, params: dict[str, str], ticker_key: str
) -> KisRankSnapshot:
    """1콜 조회 → 파싱. 예외는 삼키지 않고 ``blank_reason`` 으로 사유를 남긴다(fail-soft·not silent).

    ⚠️ KIS rate-limit 은 앱키 단위 프로세스 전역이라 호출자가 호출 빈도를 관리한다(여기선 1콜 고정).
    """
    try:
        payload = client.query(tr_id=tr_id, path=path, params=dict(params))
    except Exception as exc:
        log.warning("kis_rank_fetch_failed", extra={"tr_id": tr_id, "error": type(exc).__name__})
        return KisRankSnapshot(rows=(), tr_id=tr_id, blank_reason=f"exception:{type(exc).__name__}")
    return parse_rank_rows(payload, ticker_key=ticker_key, tr_id=tr_id)


def fetch_volume_rank(client: KisReadOnlyClient) -> KisRankSnapshot:
    """장중 실시간 **거래량 순위** 상위 30종목(``FHPST01710000``). 1콜.

    ``client`` = 계좌없는 quote-only(``build_quote_client``·주문능력 구조적 0)로 충분하다.
    """
    return _fetch(
        client, tr_id=VOLUME_RANK_TR_ID, path=VOLUME_RANK_PATH,
        params=_VOLUME_RANK_PARAMS, ticker_key=VOLUME_RANK_TICKER_KEY,
    )


def fetch_fluctuation_rank(client: KisReadOnlyClient) -> KisRankSnapshot:
    """장중 실시간 **등락률 순위** 상위 30종목(``FHPST01700000``). 1콜.

    ⚠️ 이 결과는 상승률 상위 표본이므로 **breadth(시장 폭) 계산에 쓰면 안 된다** — 정의상 전부
    advance 라 ``ad_ratio`` 가 영구 STRONG 으로 고정된다(모듈 docstring 상세). 용도는 실시간
    universe seed 뿐이다.
    """
    return _fetch(
        client, tr_id=FLUCTUATION_RANK_TR_ID, path=FLUCTUATION_RANK_PATH,
        params=_FLUCTUATION_RANK_PARAMS, ticker_key=FLUCTUATION_RANK_TICKER_KEY,
    )


def realtime_seed_symbols(*snapshots: KisRankSnapshot) -> frozenset[str]:
    """여러 순위 스냅샷 → seed 심볼 합집합. 실패 스냅샷은 빈 집합으로 기여(부분 성공 허용).

    소비 지점 = ``scan_orchestrator._prepare_seed_scouts`` 계열의 seed seam — 심볼만 받고 BarData 는
    ``raw`` 스냅샷에서 조인하므로, ``raw`` 에 없는 심볼은 그쪽에서 honest-skip 된다(여기서 거르지
    않는다 — 어느 층이 왜 떨궜는지 로그가 남아야 한다).
    """
    out: set[str] = set()
    for snap in snapshots:
        out |= snap.symbols
    return frozenset(out)


__all__ = [
    "FLUCTUATION_RANK_PATH",
    "FLUCTUATION_RANK_TICKER_KEY",
    "FLUCTUATION_RANK_TR_ID",
    "KIS_RANK_ROWS_PER_CALL",
    "VOLUME_RANK_PATH",
    "VOLUME_RANK_TICKER_KEY",
    "VOLUME_RANK_TR_ID",
    "KisRankRow",
    "KisRankSnapshot",
    "fetch_fluctuation_rank",
    "fetch_volume_rank",
    "parse_rank_rows",
    "realtime_seed_symbols",
]
