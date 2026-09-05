"""UsBreadthProvider — 미장 **시장 내부지표**(A/D · 이평 상회 비율 · 52주 신고가/신저가) 어댑터.

**신규 외부 소스 0**(W4 조사 판정, `C:/tmp/w4_free_sources/FINAL_REPORT.md` §1 ⑤행): US breadth 는
살 필요도 긁을 필요도 없다. 재료가 이미 디스크에 있다 —
``data/us/state/us_market_ohlcv_history/US_YYYYMMDD.json``(:class:`us_trade.observe.providers.
us_ohlcv_history_store.UsMarketOhlcvStore`, 2026-09-05 실측 511 파일 · 세션당 5,273~5,681 심볼)이
그것이고, 라이브 스캔은 **같은 벌크를 이미 메모리에 들고 있다**. 그래서 이 provider 의 네트워크
콜은 0 이며 약관 노출도 늘지 않는다(외부 breadth 피드는 FRED·NasdaqTrader·Yahoo ``^ADD``/``^TRIN``
전부 부재/거래량뿐으로 기각됐다 — 같은 조사 §3).

**계산은 이 모듈이 소유하지 않는다**: 산식 SSOT = 커널 ``trade.shared.quant.breadth_internals``
(KR/US 공용·무IO). 이 모듈은 그 커널에 미장 재료를 먹이는 어댑터일 뿐이며, 국장 breadth 어댑터
(``trade.observe.providers.krx_breadth_provider``)와 **같은 자리·같은 규약**이다: 스캔당 1회
lazy build-once · 실패는 사유를 든 None(날조 0) · 출처는 health 라벨에 섞지 않고
:meth:`source_evidence` 로 따로 낸다.

**PIT**: 판정 세션 = ``latest_completed_date``(``us_market_clock.latest_completed_session`` — us_gates
의 look-ahead 컷과 같은 값). 세션 축의 마지막이 그 앵커가 아니면 값을 내되 **STALE 로 정직하게**
표시한다(원장 백필이 하루 늦은 상태를 "오늘 시장 폭"이라 부르지 않는다).

**조정기준(corporate action)**: 원장은 fetch 시점 기준 조정가라 날짜 파일 사이에 봉합면이 생길 수
있다(store docstring ⚠️ 절). 이 어댑터는 US 임계의 SSOT
(:func:`us_trade.strategy.us_core_screen.has_corporate_action_jump`, |log return| ≥ 0.4)를 커널에
**주입**한다 — 임계 사본을 만들지 않고, 점프가 걸린 심볼은 이력 축(이평·52주)에서 빠지며 그 수가
``corporate_action_suspect`` 로 남는다.

**측정 단위 = DAY_LEVEL · 가중 0**: 산출은 그날 시장 전체에 하나다. 후보별 ``engine_votes`` 태그로
만들지 않는다(``signal_unit_registry`` 서두 — 시장 타이밍을 종목 선별 edge 로 둔갑시키는 경로).
소비 경로는 파일 레벨 ``provenance.market_context`` + 일 원장(:class:`UsBreadthDailyLedger`)이고,
랭킹·사이징·진입 게이트에는 들어가지 않는다. 판정 계약은 결과를 보기 전에 고정했다
(:data:`US_BREADTH_MEASUREMENT_CONTRACT`).
"""
from __future__ import annotations

import logging
from collections.abc import Iterable, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, Protocol

from trade.shared.contracts.candidate_schema import GradeMeasurementContract
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from trade.shared.quant.breadth_internals import (
    BreadthInternalsAccumulator,
    BreadthInternalsParams,
    BreadthInternalsSnapshot,
)
from trade.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from trade.shared.utils.time_utils import utc_now_iso

from us_trade.strategy.us_core_screen import has_corporate_action_jump

logger = logging.getLogger(__name__)

US_BREADTH_SOURCE = "us_market_breadth"
# 값의 재료 출처(계보 문자열 — 원장 판독인지 스캔 벌크인지가 사후에 구분돼야 한다).
PANEL_SOURCE_SCAN_BULK = "scan_bulk"
PANEL_SOURCE_LEDGER = "us_market_ohlcv_history"

LEDGER_VERSION = 1
# 일 원장이 보관하는 최대 세션 수. 판정 계약이 요구하는 관측(250 세션)의 2배 이상이면 정산에
# 부족하지 않고, 파일은 세션당 ~1KB 라 1MB 를 넘지 않는다.
LEDGER_MAX_SESSIONS = 1000

# 한 번에 원장에서 판독하는 심볼 수(오프라인 경로). 전 유니버스 × 253 세션을 한 번에 올리면
# DailyBar 백만 개 단위가 뜨므로 청크로 잘라 커널 누산기에 접어 넣는다(날짜 파일은 청크마다
# 다시 열린다). 2026-09-05 실측(511파일 원장·5,547 심볼·253 세션 창, 산출은 청크 크기와
# **무관하게 동일**): 1500 = 28s · 6000(1패스) = 13s 이고 추적 메모리 피크는 186MB 대 348MB 다.
# 이 경로는 하루 1회 오프라인이므로 15초보다 메모리를 산다. 라이브 스캔은 이미 벌크를 들고
# 있어 이 상수를 쓰지 않는다(재판독 0).
_DEFAULT_CHUNK_SYMBOLS = 1500

# 결과를 보기 전에 고정한 DAY_LEVEL 판정 계약(원칙 E). 축이 시장 전체 1행/일이므로 관측 단위는
# ``DAY`` 이고, 지평 1세션이면 관측이 서로 겹치지 않는다(겹치는 창으로 t 를 부풀리지 않는다).
# 250 = 약 1 거래년. 이 계약을 통과하기 전까지 이 축의 가중은 0 이며, 통과 후에도 가중 결정은
# 별 슬라이스다. 시장축 정산기(W6-e)는 **이 객체를 import** 해서 쓴다 — 계약 사본 금지.
US_BREADTH_MEASUREMENT_CONTRACT = GradeMeasurementContract(
    metric="spearman_ic_vs_forward_market_return",
    horizon_days=1,
    basis="NEXT_OPEN_TO_CLOSE",
    observation_unit="DAY",
    min_observations=250,
    min_abs_t=2.0,
)


class _PanelStore(Protocol):
    """원장 판독 seam(:class:`UsMarketOhlcvStore` 의 부분집합만 쓴다)."""

    def load_cached_trading_days(
        self,
        *,
        limit: int | None = ...,
        end_date: str | None = ...,
        since: str | None = ...,
    ) -> list[str]: ...

    def bar_series(
        self,
        symbols: Iterable[str],
        *,
        start: str | None = ...,
        end: str | None = ...,
    ) -> dict[str, tuple[DailyBar, ...]]: ...


def _anchor_as_of(latest_yyyymmdd: str) -> str:
    """완료 세션(YYYYMMDD) → ISO 타임스탬프(SourceEvidence 계약 충족).

    이 축이 아는 사실은 **세션 날짜**뿐이라 없는 시각을 지어내지 않고 UTC 자정으로 정규화한다
    (정확한 앵커는 ``revision`` 의 ``@YYYYMMDD`` 가 들고 있다 — ``us_factor_provider`` 동형 규약).
    """
    return f"{latest_yyyymmdd[:4]}-{latest_yyyymmdd[4:6]}-{latest_yyyymmdd[6:8]}T00:00:00+00:00"


def _iso_session(yyyymmdd: str) -> str:
    return f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:8]}"


class UsBreadthProvider:
    """미장 시장 내부지표 1회 산출(스캔당 1개 값). 첫 조회에서 빌드하고 캐시한다.

    재료는 둘 중 하나이며 **둘 다 신규 네트워크 콜이 0** 이다:

    * ``bars_by_symbol`` = 그 패스가 이미 들고 있는 벌크 일봉(라이브 스캔 경로 — 재판독 0).
    * ``store`` + ``symbols`` = 원장 판독(오프라인/워커/probe 경로). 심볼 축은 호출자가 준다 —
      원장에 "그 날짜의 심볼 목록" 공개 API 가 없어서이며, 추측으로 만들지 않는다.

    실패·표본 미달은 ``None`` + 사유이고, 사유는 :meth:`source_evidence` 로 후보 파일 퍼널
    영수증까지 전파된다(조용한 빈 값 금지).
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        bars_by_symbol: Mapping[str, Sequence[DailyBar]] | None = None,
        store: _PanelStore | None = None,
        symbols: Sequence[str] | None = None,
        session_dates: Sequence[str] | None = None,
        params: BreadthInternalsParams | None = None,
        chunk_symbols: int = _DEFAULT_CHUNK_SYMBOLS,
        computed_at_utc: str | None = None,
    ) -> None:
        if not (
            isinstance(latest_completed_date, str)
            and len(latest_completed_date) == 8
            and latest_completed_date.isdigit()
        ):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        if chunk_symbols < 1:
            raise ValueError("chunk_symbols must be >= 1")
        self._latest = latest_completed_date
        self._panel = bars_by_symbol
        self._store = store
        self._symbols = tuple(dict.fromkeys(symbols)) if symbols is not None else None
        self._session_dates = tuple(session_dates) if session_dates is not None else None
        self._params = params or BreadthInternalsParams()
        self._chunk = chunk_symbols
        self._computed_at = computed_at_utc or utc_now_iso()
        self._built = False
        self._snapshot: BreadthInternalsSnapshot | None = None
        self._error: str | None = None          # 소스 장애(못 잰 것)
        self._blank_reason: str | None = None   # 산출 실패 사유(표본 미달 등)
        self._panel_source: str | None = None
        self._sessions_used = 0
        self._stale_sessions: int | None = None  # 세션 축 끝이 앵커보다 몇 세션 뒤인가

    # ---- public seams ------------------------------------------------------ #

    def get_breadth_internals(self) -> BreadthInternalsSnapshot | None:
        """이 패스의 내부지표 스냅샷(못 만들었으면 None — 사유는 evidence)."""
        if not self._built:
            self._build()
        return self._snapshot

    @property
    def panel_source(self) -> str | None:
        """실제로 쓴 재료 계보. build 전이면 None."""
        return self._panel_source

    def counts(self) -> dict[str, int]:
        """관측 카운트(로그·probe·스캔 요약 공용).

        산출 실패면 세션 축 길이와 ``members: 0`` 만 낸다 — "0 종목이 올랐다"가 아니라 "못 쟀다"
        이며, 그 사유는 :meth:`source_evidence` 가 든다(카운터에 사유를 섞지 않는다).
        """
        snap = self.get_breadth_internals()
        if snap is None:
            return {"sessions": self._sessions_used, "members": 0}
        out = {
            "sessions": self._sessions_used,
            "members": snap.member_count,
            "symbols_seen": snap.symbols_seen,
            "absent_at_session": snap.absent_at_session,
            "ad_missing_prior": snap.ad_missing_prior,
            "ad_corporate_action_suspect": snap.ad_corporate_action_suspect,
            "corporate_action_suspect": snap.corporate_action_suspect,
            "new_high": snap.new_high_low.new_highs,
            "new_low": snap.new_high_low.new_lows,
        }
        for ma in snap.moving_average:
            out[f"above_ma{ma.window}_counted"] = ma.counted
        return out

    def market_context(self) -> dict[str, Any]:
        """후보 파일 ``provenance.market_context`` 로 나가는 미장 시장 환경 dict.

        키 이름은 국장 :class:`trade.shared.contracts.market_context.MarketContext` 의 최상위
        규약(``asof_session``/``computed_at_utc``/``data_sources``/``blank_reason``)을 그대로
        따른다 — 표면이 두 시장을 한 판독기로 읽을 수 있게. board(kospi/kosdaq) 하위 구조는
        미장에 없는 축이라 만들지 않고, 대신 ``breadth`` 하위에 내부지표를 그대로 싣는다.
        **국장 4값 health 라벨(STRONG/…)은 만들지 않는다** — 그 분류의 SSOT 는
        ``market_breadth._classify_health`` 이고 그 함수는 ``trade.observe`` 계층이라 미장 실행
        계층에서 부를 수 없다. 없는 라벨을 여기서 새로 정의하면 같은 이름의 두 번째 분류가
        생긴다(원칙: 이원화 금지).
        """
        snap = self.get_breadth_internals()
        blank = self._error or self._blank_reason
        return {
            "market": "US",
            "asof_session": _iso_session(self._latest),
            "computed_at_utc": self._computed_at,
            "data_sources": (
                {"breadth_internals": self._panel_source} if self._panel_source else {}
            ),
            "breadth": snap.to_dict() if snap is not None else None,
            "measurement_contract": US_BREADTH_MEASUREMENT_CONTRACT.to_dict(),
            "blank_reason": blank,
        }

    def source_evidence(self) -> SourceEvidence:
        """후보 파일 ``scan_run_evidence.providers`` 로 나가는 breadth 계보.

        판정 순서: ①재료 결손·판독 실패 = BROKEN(오늘 폭이 좁은 게 아니라 **못 잰** 것)
        ②표본 미달로 스냅샷 없음 = EMPTY ③세션 축 끝이 앵커보다 뒤 = STALE(계약에 DEGRADED 가
        없어 의미가 같은 STALE 을 쓰고 사유를 error_code 로 구분) ④그 외 LIVE.
        """
        snap = self.get_breadth_internals()
        error_code = self._error
        reasons: list[str] = []
        if self._error is not None:
            health = EvidenceHealth.BROKEN
            reasons.append(self._error)
        elif snap is None:
            health = EvidenceHealth.EMPTY
            reasons.append(self._blank_reason or "breadth internals unavailable")
        elif self._stale_sessions:
            health = EvidenceHealth.STALE
            error_code = "US_BREADTH_LEDGER_BEHIND_ANCHOR"
            reasons.append(
                f"session axis ends {snap.session} — {self._stale_sessions} session(s) behind "
                f"anchor {self._latest}"
            )
        else:
            health = EvidenceHealth.LIVE
        if snap is not None:
            reasons.extend(snap.blank_reasons)
            for ma in snap.moving_average:
                if ma.blank_reason:
                    reasons.append(f"ma{ma.window}:{ma.blank_reason}")
            if snap.new_high_low.blank_reason:
                reasons.append(f"nhnl:{snap.new_high_low.blank_reason}")
            if snap.smoothing_blank_reason:
                reasons.append(f"smoothing:{snap.smoothing_blank_reason}")
        p = self._params
        contract = US_BREADTH_MEASUREMENT_CONTRACT
        return SourceEvidence(
            source=US_BREADTH_SOURCE,
            revision=(
                f"panel:{self._panel_source or 'none'}@{self._latest}"
                f":sessions{self._sessions_used}"
                f":members{snap.member_count if snap else 0}"
                f":ma{'/'.join(str(w) for w in p.ma_windows)}"
                f":hl{p.high_low_window}:smooth{p.ad_smoothing_sessions}"
                f":cov{p.min_window_coverage}:minmem{p.min_members}"
                f":contract{contract.metric}/{contract.horizon_days}/{contract.basis}"
                f"/{contract.observation_unit}{contract.min_observations}/t{contract.min_abs_t}"
            ),
            as_of=_anchor_as_of(self._latest),
            health=health,
            coverage=(
                (snap.member_count / snap.symbols_seen)
                if snap is not None and snap.symbols_seen
                else 0.0
            ),
            blank_reason="; ".join(reasons) or None,
            error_code=error_code,
        )

    # ---- lazy build -------------------------------------------------------- #

    def _build(self) -> None:
        self._built = True
        try:
            sessions = self._resolve_sessions()
        except (OSError, ValueError) as exc:
            self._error = f"SESSION_AXIS_UNAVAILABLE:{type(exc).__name__}"
            logger.warning("us_breadth: session axis unavailable: %s", exc)
            return
        if sessions is None:
            return
        self._sessions_used = len(sessions)
        self._stale_sessions = self._sessions_behind(sessions[-1])

        accumulator = BreadthInternalsAccumulator(
            sessions, params=self._params, ca_jump=has_corporate_action_jump
        )
        try:
            self._feed(accumulator, sessions)
        except (OSError, ValueError) as exc:
            self._error = f"PANEL_READ_FAILED:{type(exc).__name__}"
            logger.warning("us_breadth: panel read failed: %s", exc)
            return
        snapshot = accumulator.snapshot()
        if snapshot is None:
            self._blank_reason = (
                f"SUB_MIN_MEMBERS: {accumulator.symbols_seen} symbol(s) in panel, "
                f"fewer than {self._params.min_members} traded on {sessions[-1]}"
            )
            logger.warning("us_breadth: %s", self._blank_reason)
            return
        self._snapshot = snapshot
        logger.info(
            "us_breadth_built",
            extra={
                "session": snapshot.session,
                "members": snapshot.member_count,
                "advance_decline_ratio": snapshot.advance_decline_ratio,
                "net_advance_pct": snapshot.advance_decline.net_advance_pct,
                "above_ma200_pct": next(
                    (ma.pct for ma in snapshot.moving_average if ma.window == 200), None
                ),
                "new_high": snapshot.new_high_low.new_highs,
                "new_low": snapshot.new_high_low.new_lows,
                "panel_source": self._panel_source,
            },
        )

    def _sessions_behind(self, last_session: str) -> int:
        """세션 축 끝이 앵커보다 몇 세션 뒤인가(같으면 0). 달력을 새로 만들지 않는다 —
        축이 앵커를 포함하면 0, 아니면 '적어도 1'이라는 사실만 센다(정확한 결번 수는
        캘린더 소유자만 말할 수 있다)."""
        return 0 if last_session == self._latest else 1

    def _resolve_sessions(self) -> tuple[str, ...] | None:
        """세션 축(오름차순 YYYYMMDD, 마지막 = 판정 세션)을 정한다.

        우선순위: 주입 축 → 원장 파일명(캘린더 소유자가 만든 사실) → 패널 날짜 합집합.
        어느 경로도 최소 2 세션을 못 주면 사유를 남기고 None.
        """
        needed = self._params.required_sessions
        # 계보는 **실제로 값을 먹인 재료**를 가리킨다(세션 축을 어디서 얻었는지가 아니라).
        if self._panel is not None:
            self._panel_source = PANEL_SOURCE_SCAN_BULK
        elif self._store is not None:
            self._panel_source = PANEL_SOURCE_LEDGER
        axis: list[str] = []
        if self._session_dates is not None:
            axis = [s for s in self._session_dates if s <= self._latest]
        elif self._store is not None:
            axis = list(
                self._store.load_cached_trading_days(limit=needed, end_date=self._latest)
            )
        elif self._panel is not None:
            axis = sorted({
                bar.date
                for bars in self._panel.values()
                for bar in bars
                if bar.date <= self._latest
            })
        axis = axis[-needed:]
        if len(axis) < 2:
            self._error = f"SESSION_AXIS_TOO_SHORT:{len(axis)}"
            logger.warning(
                "us_breadth: session axis has %d session(s) — breadth omitted", len(axis)
            )
            return None
        return tuple(axis)

    def _feed(
        self, accumulator: BreadthInternalsAccumulator, sessions: tuple[str, ...]
    ) -> None:
        """패널을 커널 누산기에 먹인다(메모리 상주 벌크 우선, 없으면 원장 청크 판독)."""
        if self._panel is not None:
            for symbol, bars in self._panel.items():
                accumulator.add(symbol, bars)
            return
        if self._store is None or self._symbols is None:
            self._error = (
                "NO_PANEL_SOURCE: pass bars_by_symbol (scan bulk) or store+symbols (ledger)"
            )
            logger.warning("us_breadth: %s", self._error)
            return
        start, end = sessions[0], sessions[-1]
        for offset in range(0, len(self._symbols), self._chunk):
            chunk = self._symbols[offset : offset + self._chunk]
            series = self._store.bar_series(chunk, start=start, end=end)
            for symbol, bars in series.items():
                accumulator.add(symbol, bars)


class UsBreadthDailyLedger:
    """세션당 1행의 내부지표 일 원장(``data/us/state/us_breadth_daily.json``).

    왜 후보 파일 provenance 만으로 부족한가: 후보 파일은 세션마다 갈리고 만료되며 스캔이 안 돈
    날에는 아예 없다. DAY_LEVEL 판정 계약(:data:`US_BREADTH_MEASUREMENT_CONTRACT`)은 **연속된
    일 시계열**을 요구하므로 그 축을 한 파일에 모은다.

    **불변**: 이미 있는 세션 키는 덮지 않는다(OHLCV 원장과 같은 규율 — 나중 패스가 값을 바꾸면
    "그때 무엇을 봤나"가 사후에 흔들려 측정의 전제가 깨진다). 같은 세션을 여러 패스가 계산해도
    첫 기록만 남고, 나머지는 ``False`` 를 돌려준다.
    """

    def __init__(self, path: str | Path, *, max_sessions: int = LEDGER_MAX_SESSIONS) -> None:
        if max_sessions < 1:
            raise ValueError("max_sessions must be >= 1")
        self._path = Path(path)
        self._max = max_sessions

    @property
    def path(self) -> Path:
        return self._path

    def load(self) -> dict[str, dict[str, Any]]:
        """{세션(YYYYMMDD): 행}. 부재/손상 = 빈 dict(사유 로그) — 날조 없음."""
        try:
            payload = read_json_or_none(self._path)
        except JSON_STATE_READ_ERRORS as exc:
            logger.warning("us_breadth_daily unreadable (%s): %s", self._path, exc)
            return {}
        if not isinstance(payload, dict):
            return {}
        sessions = payload.get("sessions")
        if not isinstance(sessions, dict):
            return {}
        return {
            str(key): value
            for key, value in sessions.items()
            if isinstance(value, dict)
        }

    def record(
        self,
        snapshot: BreadthInternalsSnapshot,
        *,
        panel_source: str,
        computed_at_utc: str | None = None,
    ) -> bool:
        """스냅샷을 그 세션 키로 append(이미 있으면 쓰지 않고 False).

        단일 writer(스캔 러너)를 전제하되, 워커 슬롯이 같은 파일을 만질 수 있으므로 읽기-수정-
        쓰기 사이의 경합은 **자기 치유**로 처리한다: 잃어버린 행은 다음 패스가 다시 append
        한다(키가 없을 때만 쓰므로 값이 뒤바뀌지는 않는다).
        """
        sessions = self.load()
        if snapshot.session in sessions:
            return False
        row = snapshot.to_dict()
        row["panel_source"] = panel_source
        row["computed_at_utc"] = computed_at_utc or utc_now_iso()
        row["measurement_contract"] = US_BREADTH_MEASUREMENT_CONTRACT.to_dict()
        sessions[snapshot.session] = row
        kept = sorted(sessions)[-self._max :]
        payload = {
            "version": LEDGER_VERSION,
            "market": "US",
            "updated_at_utc": datetime.now(UTC).isoformat(),
            "sessions": {key: sessions[key] for key in kept},
        }
        self._path.parent.mkdir(parents=True, exist_ok=True)
        write_json(self._path, payload)
        return True


__all__ = [
    "LEDGER_MAX_SESSIONS",
    "LEDGER_VERSION",
    "PANEL_SOURCE_LEDGER",
    "PANEL_SOURCE_SCAN_BULK",
    "US_BREADTH_MEASUREMENT_CONTRACT",
    "US_BREADTH_SOURCE",
    "UsBreadthDailyLedger",
    "UsBreadthProvider",
]
