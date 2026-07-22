"""KrxBoardContextProvider — KOSPI/KOSDAQ 지수 일봉 + 시장 투자자 순매수 (build_market_context 입력).

Wires real inputs into ``build_market_context``'s board sub-states (trend / volatility / kr_flow) so
the previously dormant builder is driven live. Everything here is a SOFT cohort / provenance axis —
zero ranking weight, no gate (flow/03 §0, trade-inert). Sources (SH-8.16, owner 2026-07-22 *"그것도
kis로 바꿔"* — pykrx/MDC 로그인 스크래핑이 SH-8.5·SH-8.11 에서 코스닥을 통째로 결손시킨 그 시각
KIS 는 정상 반환했다 → **KIS 1차 · KRX 폴백**):

- **index daily bars**: SH-8.11 이 이미 KIS 1차·KRX 폴백으로 백필해 디스크에 유지하는 지수 history
  캐시(``index_history_cache_path(board)``·regime feed 가 warm 유지)를 **그대로 읽는다**(재fetch 0 —
  백필/재시도/폴백은 SH-8.11 소관, 여기서 재구현하지 않는다·이원화 0). ``cache_to_bars`` 로 시간
  오름차순 ``DailyBar`` 를 얻어 완료봉(<= anchor)만 남긴다.
- **market investor flow**: KIS 시장 전체 순매수(``FHPTJ04040000``·``fetch_kis_market_investor_flow``)를
  1차로, 빈 결과/실패면 board 단위로 pykrx ``get_market_trading_value_by_date``(``fetch_investor_flow``)
  로 폴백한다. ⚠️ 단위가 다르다(KIS=순매수 **수량** / pykrx=순매수 **거래대금 원**) — 소비자
  ``compute_kr_flow_state`` 는 20일 z-score(절대임계 없음·시리즈 내 상대크기만)로 state 를 가르므로
  **한 board 시계열을 한 소스에서만** 채우면 state 는 불변이다. 두 소스를 한 시계열에 섞으면 스케일
  점프로 오염되므로 **board 단위로만** 폴백한다(kis_market_investor_flow.py docstring).

Discipline (mirrors KrxMarketBreadthProvider):
- **look-ahead gate**: anchored to ``latest_completed_date``; the index series drops any bar newer than
  it and the flow window ends there (completed sessions only — no forming bar into the regime math).
- **one call per board per kind**: lazy + cached for the scan's lifetime. Index bars are a cache READ
  (no network); flow is ONE KIS call per board (≤300 rows arrive at once) with a KRX fallback call only
  when KIS is empty.
- **fail-soft, NOT silent**: any fetch raising / empty → ``None`` for that input (builder leaves the
  sub-state ``None``, honest). A board-context failure NEVER aborts the scan (원칙 G). But **레짐 사망을
  조용히 통과시키지 않는다**(SH-8.16 req #1): 두 소스가 다 죽어 축을 못 만들면 그 사유를
  ``blank_reasons`` 에 남긴다(빈 껍데기가 아니라 "왜 비었는지"). 관측/테스트가 이를 읽는다.

Pure-ish: no network at import; the index/flow fetch callables are injectable so unit tests run with no
I/O. A shared read-only KIS quote client (계좌 필드 없음·주문 불가) drives the live flow fetcher — 가동
중 러너와 같은 토큰/스로틀을 공유(새 클라이언트 생성 금지). 부재면 KRX 단독으로 강등(fail-soft).
"""
from __future__ import annotations

from collections.abc import Callable, Sequence
from datetime import datetime, timedelta

from trade.observe.providers.kis_market_investor_flow import fetch_kis_market_investor_flow
from trade.observe.providers.krx_investor_flow import fetch_investor_flow
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

log = get_logger(__name__)

# board whitelist (index cache 파일명 = board.lower(), flow TR params 매핑 키).
_BOARDS = frozenset({"KOSPI", "KOSDAQ"})

# Flow lookback = kr_flow_state's 20-day z-score window + margin (~40 trading days).
_FLOW_LOOKBACK_DAYS = 60

# Index bars fetch callable: (board) -> chronological tuple[DailyBar, ...] (from SH-8.11 disk cache).
IndexBarsFetch = Callable[[str], Sequence[DailyBar]]
# Flow fetch callable: (board, start_yyyymmdd, end_yyyymmdd) -> list[InvestorFlowDay] (any order).
FlowFetch = Callable[[str, str, str], list[InvestorFlowDay]]


def _read_index_cache(board: str, state_dir) -> tuple[DailyBar, ...]:
    """SH-8.11 KIS 1차 지수 캐시 → 시간오름차순 ``DailyBar`` (네트워크 0·read-only).

    백필/재시도/KRX 폴백은 SH-8.11 regime feed 소관 — 여기서는 그 결과 캐시만 읽는다(이원화 0).
    """
    from trade.observe.market_context.krx_index_history import cache_to_bars, load_cache
    from trade.shared.paths import index_history_cache_path

    return tuple(cache_to_bars(load_cache(index_history_cache_path(board, state_dir))))


class KrxBoardContextProvider:
    """Per-board index bars + market investor flow for ``build_market_context`` (scan-level, cached).

    Implements ``BoardContextProvider``. Each ``get_*`` resolves ONCE per board (lazy) and caches the
    result (including ``None``) for the scan's lifetime. Failure / empty → ``None`` (honest) + a
    ``blank_reasons`` entry (SH-8.16 — 레짐 사망을 침묵시키지 않는다).
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        market: str = "KR",
        flow_lookback_days: int = _FLOW_LOOKBACK_DAYS,
        kis_client=None,
        state_dir=None,
        index_bars_fetch: IndexBarsFetch | None = None,
        kis_flow_fetch: FlowFetch | None = None,
        krx_flow_fetch: FlowFetch | None = None,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor).

        ``kis_client`` = 공유 read-only quote client(계좌 없음·주문 불가). 부재면 flow 는 KRX 단독.
        ``state_dir`` = 지수 캐시 루트(미지정 = 기본 — regime feed 가 쓰는 경로와 동일).
        ``index_bars_fetch``/``kis_flow_fetch``/``krx_flow_fetch`` 주입 시 네트워크·디스크 없이 테스트.
        """
        if not (isinstance(latest_completed_date, str) and len(latest_completed_date) == 8
                and latest_completed_date.isdigit()):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        if market != "KR":
            raise ValueError(f"KrxBoardContextProvider: unsupported market {market!r} (supported: KR)")
        self._latest = latest_completed_date
        self._flow_lookback = flow_lookback_days
        self._kis_client = kis_client
        self._index_fetch: IndexBarsFetch = (
            index_bars_fetch if index_bars_fetch is not None
            else (lambda board: _read_index_cache(board, state_dir))
        )
        self._kis_flow_fetch: FlowFetch = (
            kis_flow_fetch if kis_flow_fetch is not None else self._default_kis_flow_fetch
        )
        self._krx_flow_fetch: FlowFetch = (
            krx_flow_fetch if krx_flow_fetch is not None else _default_krx_flow_fetch
        )
        self._index_cache: dict[str, Sequence[DailyBar] | None] = {}
        self._flow_cache: dict[str, Sequence[InvestorFlowDay] | None] = {}
        self._provenance: dict[str, str] = {}
        self._blank_reasons: dict[str, str] = {}

    # ── observability (SH-8.16 req #1: 조용한 폴백 금지) ────────────────────────────────
    @property
    def provenance(self) -> dict[str, str]:
        """``{board: "kis"|"krx"}`` — 이 스캔에서 각 board 수급이 실제로 어디서 왔는지."""
        return dict(self._provenance)

    @property
    def blank_reasons(self) -> dict[str, str]:
        """``{"<BOARD>_index"|"<BOARD>_flow": 사유}`` — 축을 못 만든 이유. 껍데기 대신 사유를 남긴다."""
        return dict(self._blank_reasons)

    def _default_kis_flow_fetch(self, board: str, start: str, end: str) -> list[InvestorFlowDay]:
        """KIS 시장 전체 순매수(``FHPTJ04040000``). client 부재 → 빈 결과(=KRX 폴백 신호)."""
        if self._kis_client is None:
            return []
        return fetch_kis_market_investor_flow(self._kis_client, board, start, end)

    def _start(self, lookback_days: int) -> str:
        return (datetime.strptime(self._latest, "%Y%m%d") - timedelta(days=lookback_days)).strftime(
            "%Y%m%d"
        )

    # ── index bars (SH-8.11 KIS 캐시 READ) ─────────────────────────────────────────────
    def get_index_bars(self, board: str) -> Sequence[DailyBar] | None:
        if board in self._index_cache:
            return self._index_cache[board]
        result = self._fetch_index(board)
        self._index_cache[board] = result
        return result

    def _fetch_index(self, board: str) -> Sequence[DailyBar] | None:
        if board not in _BOARDS:
            log.warning("board_context: unknown board %r — index bars omitted", board)
            return None
        try:
            bars = self._index_fetch(board)
        except Exception as exc:
            self._blank_reasons[f"{board}_index"] = (
                f"지수 캐시 읽기 실패({type(exc).__name__}) — trend/vol sub-state omitted"
            )
            log.warning(
                "board_context: index cache read failed for %s@%s: %s — trend/vol sub-state omitted",
                board, self._latest, exc,
            )
            return None
        completed = tuple(b for b in bars if b.date <= self._latest)
        if not completed:
            self._blank_reasons[f"{board}_index"] = (
                "SH-8.11 지수 캐시가 비었음(KIS·KRX 백필 미완/전멸) — trend/vol sub-state omitted"
            )
            log.warning(
                "board_context: index cache empty for %s@%s (SH-8.11 backfill produced no bars) — "
                "trend/vol sub-state omitted", board, self._latest,
            )
            return None
        # anchor 미도달(캐시 최신봉 < anchor)이면 시리즈는 사실상 전일 기준 — soft cohort 축이라
        # 계속 쓰되 stale 을 침묵하지 않는다(가시화). SH-8.11 이 다음 warm 에서 채운다.
        if completed[-1].date != self._latest:
            log.warning(
                "board_context: %s index series is STALE (last bar %s < anchor %s) — "
                "trend/vol reflect the prior session", board, completed[-1].date, self._latest,
            )
        self._blank_reasons.pop(f"{board}_index", None)
        return completed

    # ── investor flow (KIS 1차 · KRX 폴백 · board 단위 전환) ────────────────────────────
    def get_investor_flow(self, board: str) -> Sequence[InvestorFlowDay] | None:
        if board in self._flow_cache:
            return self._flow_cache[board]
        result = self._fetch_flow(board)
        self._flow_cache[board] = result
        return result

    def _fetch_flow(self, board: str) -> Sequence[InvestorFlowDay] | None:
        if board not in _BOARDS:
            log.warning("board_context: unknown board %r — investor flow omitted", board)
            return None
        start, end = self._start(self._flow_lookback), self._latest
        kis_days, kis_err = self._try_flow(self._kis_flow_fetch, board, start, end)
        if kis_days:
            self._provenance[board] = "kis"
            self._blank_reasons.pop(f"{board}_flow", None)
            return kis_days
        # KIS 빈 결과/실패 → board 단위로 KRX 폴백(시리즈 혼합 금지 — 단위가 달라 z-score 오염).
        krx_days, krx_err = self._try_flow(self._krx_flow_fetch, board, start, end)
        if krx_days:
            self._provenance[board] = "krx"
            self._blank_reasons.pop(f"{board}_flow", None)
            log.debug("board_context: %s flow fell back to KRX", board)
            return krx_days
        self._provenance.pop(board, None)
        self._blank_reasons[f"{board}_flow"] = (
            f"KIS 빈 결과({kis_err or 'no rows'}) 이후 KRX 폴백도 빈 결과({krx_err or 'no rows'}) "
            "— kr_flow sub-state omitted"
        )
        log.warning(
            "board_context: %s investor flow empty on BOTH KIS and KRX@%s — kr_flow sub-state omitted",
            board, self._latest,
        )
        return None

    def _try_flow(
        self, fetch: FlowFetch, board: str, start: str, end: str
    ) -> tuple[tuple[InvestorFlowDay, ...] | None, str | None]:
        """한 소스에서 flow 를 가져와 완료일(<= anchor)만 남긴다. 실패=(None, 사유)·빈결과=(None, None)."""
        try:
            days = fetch(board, start, end)
        except Exception as exc:
            return None, type(exc).__name__
        completed = tuple(d for d in days if d.date <= self._latest)
        return (completed if completed else None), None


def _default_krx_flow_fetch(board: str, start: str, end: str) -> list[InvestorFlowDay]:
    """pykrx 시장 전체 순매수(순매수 거래대금·원) — KIS 실패 시 board 단위 폴백. authed KRX 선행."""
    return fetch_investor_flow(board, start, end)


__all__ = ["KrxBoardContextProvider"]
