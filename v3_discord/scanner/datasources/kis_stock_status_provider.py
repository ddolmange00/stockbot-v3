"""Live KIS 종목상태(거래정지/관리/정리매매) HARD-FILTER provider — inquire-price (FHKST01010100).

Wires the pure ``stock_status.parse_kis_status`` classifier to the discord read-only KIS quote
stack (kis_quote_feed.build_quote_client). Per scout-passing symbol it fetches the inquire-price
snapshot (the SAME TR as a quote) and yields a ``StockStatus`` so the funnel can HARD-FILTER
거래불가 종목(거래정지/관리종목/투자위험·경고/정리매매) BEFORE ranking.

이건 soft enrichment 가 아니라 HARD 필터(원칙 D '쓰레기 거르기', 측정불요): 거래정지·관리지정은
매력도(soft)가 아니라 **객관적 거래불가 사실**이라 0/1 차단이 정당하다(설계서 §2 L1 / §6.5).
laggard/약펀더 같은 soft 음성신호와 달리 measure-then-weight 대상이 아님(Codex 독립검증 일치).

probe-verified(2026-06-01 paper read-only) — TR ``FHKST01010100``,
``/uapi/domestic-stock/v1/quotations/inquire-price``: output(단일 dict)에 상태 필드 포함 —
iscd_stat_cls_code / mrkt_warn_cls_code / sltr_yn / temp_stop_yn / mang_issu_cls_code (present),
trht_yn(부재 가능). parse_kis_status 가 이 키들을 분류 → StockStatus.tradeable.

Design (kis_credit_provider 동형):
  - market_div='J' (KRX). One ``query`` per symbol (단일 스냅샷, no pagination). 스캔 1회 캐시.
  - **fail-soft = tradeable**: KisApiError/KisAuthError 또는 envelope 부재 → None. 호출자(orchestrator)
    는 None 을 "상태 불명 → 통과"로 처리한다(고recall, 책임경계 A) — KIS 일시 장애로 정상 종목을
    막지 않는다. block 은 명시적 tradeable=False(객관 거래불가)일 때만. systemic-failure 백스톱이
    전수 실패(스키마 드리프트·전면 장애)를 표면화해 "조용히 필터 무력화"를 막는다(Codex MAJOR 동형).

Credentials = discord.env (KIS_APP_KEY/SECRET, account-less — DiscordEnvGuard blocks KIS_ACCOUNT_NO,
주문/잔고 구조적 불가). v3_discord MUST NOT import v3_trader — read-only client은 engine/shared/kis 경유.
"""
from __future__ import annotations

from engine.shared.kis.auth import KisAuthError
from engine.shared.kis.client import KisApiError, KisReadOnlyClient
from engine.shared.utils.logging import get_logger
from v3_discord.scanner.gates.stock_status import StockStatus, parse_kis_status

log = get_logger(__name__)

# probe-verified path/TR (FHKST01010100, KRX 'J').
_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_MARKET_DIV = "J"
_TR_PRICE = "FHKST01010100"
# 정상 inquire-price 응답에 반드시 있는 상태 키(2026-06-01 probe). output이 dict이어도 이 키가
# 하나도 없으면 = 필드 rename/엔드포인트 오류(스키마 드리프트) → classify_status가 전부 '정상'으로
# fail-open 하므로(거래정지를 못 막음), 이를 unusable로 처리해 systemic-failure 백스톱이 트립되게 한다.
_STATUS_KEYS = (
    "iscd_stat_cls_code", "mrkt_warn_cls_code", "sltr_yn", "temp_stop_yn", "mang_issu_cls_code",
)


class KisStockStatusProvider:
    """StockStatusProvider over the live KIS quote feed (per-symbol inquire-price status snapshot)."""

    name = "kis_stock_status"
    capabilities = frozenset({"stock_status"})

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        market_div: str = _MARKET_DIV,
    ) -> None:
        self._client = client
        self._market_div = market_div
        self._cache: dict[str, StockStatus | None] = {}
        # Systemic-failure detector (honesty back-stop, kis_credit_provider 동형). A hard FILTER
        # that silently fails open (every status fetch errors / unparseable → all "tradeable") would
        # quietly stop blocking 거래정지 종목. Count BOTH error and unparseable attempts; trip when
        # EVERY attempt failed (none yielded a usable StockStatus) so the operator sees the filter died.
        self._attempts = 0
        self._error_count = 0
        self._unusable_count = 0

    @property
    def had_systemic_failure(self) -> bool:
        """True iff ≥1 symbol was attempted AND NONE yielded a usable status (filter effectively dead)."""
        return self._attempts > 0 and (self._error_count + self._unusable_count) == self._attempts

    @property
    def failure_summary(self) -> str:
        """Concise '<errors+unusable>/<attempts>' for a loud operator alert (no secrets)."""
        return f"{self._error_count + self._unusable_count}/{self._attempts}"

    def get_status(self, symbol: str) -> StockStatus | None:
        """거래상태 snapshot for ``symbol``, or None on a soft failure (→ 호출자가 통과 처리).

        None 은 "상태 불명"(KIS 실패/envelope 부재)이며, 호출자는 이를 차단하지 않는다(고recall).
        차단은 반환된 StockStatus.tradeable=False(객관 거래불가)일 때만. Non-KIS 예외는 전파(배선 버그 표면화).
        """
        if symbol in self._cache:
            return self._cache[symbol]
        self._attempts += 1
        try:
            payload = self._client.query(
                tr_id=_TR_PRICE,
                path=_PRICE_PATH,
                params={"FID_COND_MRKT_DIV_CODE": self._market_div, "FID_INPUT_ISCD": symbol},
            )
        except (KisApiError, KisAuthError) as exc:
            self._error_count += 1
            log.warning("stock-status fetch failed for %s: %s", symbol, exc)
            self._cache[symbol] = None
            return None
        output = payload.get("output")
        book = output[0] if isinstance(output, list) and output else output
        if not isinstance(book, dict) or not any(k in book for k in _STATUS_KEYS):
            # rt_cd=0 but unusable envelope (non-dict OR a dict missing EVERY status key = schema
            # drift / 필드 rename / 엔드포인트 오류): count it so all-unparseable trips the
            # systemic-failure back-stop. ⚠️ 상태 키가 전부 없는데 parse_kis_status로 넘기면
            # classify_status가 '00'/'N' 기본값으로 거래정지를 정상 통과시킨다(Codex 안전감사 UNSAFE).
            self._unusable_count += 1
            log.debug("no usable status envelope for %s (missing status keys?)", symbol)
            self._cache[symbol] = None
            return None
        status = parse_kis_status(book)
        self._cache[symbol] = status
        return status


__all__ = ["KisStockStatusProvider"]
