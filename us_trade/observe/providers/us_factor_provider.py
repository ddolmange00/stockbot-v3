"""UsFactorMomentumProvider — 미장 **잔차 모멘텀 + 하락일 파티션(역행 강도)** 어댑터.

"하락장에도 오르는 종목"(owner 의 '꿀종목') 축을 국장에서 미장으로 이식한 자리다. 국장 대응
어댑터는 ``trade.observe.providers.krx_factor_provider.KrxFactorMomentumProvider`` 이며, 이 모듈은
그 **데이터 소싱 결정**(수정주가·유동성 상위 N 횡단면·시장 시계열 회귀·look-ahead 컷·per-symbol
fail-soft·lazy build-once)을 같은 순서로 옮긴 것이다. 계산 자체는 한 줄도 옮기지 않는다 — 잔차
OLS·하락일 파티션·횡단면 percentile 은 국장과 **같은 순수 함수**
(``trade.strategy.signals.factors.factor_momentum.compute_residual_momentum_map``)가 하고, 이
모듈은 그 함수에 US 재료를 먹이는 어댑터일 뿐이다(이원화 0).

## ⚠️ 계층 경계 때문에 그 순수 함수를 **import 하지 못한다** — 그래서 주입받는다

``tests/unit/test_us_layer_boundary.py`` 는 ``us_trade/**`` 가 ``trade.strategy`` /
``trade.observe`` / ``trade.learn`` 을 import 하는 것을 AST 스캔으로 **금지**한다(us_trade 는
``trade.shared`` 커널만 소비하는 격리 실행 계층). 잔차 모멘텀 수학은 순수 stdlib 인데도 커널이
아니라 KR 전략 계층(``trade/strategy/signals/factors/``)에 있으므로, 이 어댑터는:

* 계산 함수 ``compute_residual_map`` 을 **생성자 인자로 필수 주입**받는다(기본값 없음 = 조용한
  빈 맵 금지). 주입되는 것은 언제나 위 KR 순수 함수여야 한다 — 재구현 사본은 만들지 않는다.
* 태그 문자열은 SSOT 가 ``trade.strategy.signals.enrich.momentum`` 인데 같은 이유로 import 가
  불가하므로 **리터럴 + drift-guard 테스트**로 잠근다(``signal_unit_registry`` 의 detector 태그가
  쓰는 그 규약과 동일). ``test_us_factor_provider.py`` 가 KR 상수를 import 해 문자열 동일성을
  단언하므로, KR 이 이름을 바꾸면 그 테스트가 먼저 깨진다(원칙 A 를 import 아닌 가드로 충족).

**영구 해결(이 슬라이스 범위 밖·lead 소유)** = 순수 수학과 태그 어휘를 커널로 승격
(``trade/shared/quant/`` — ``sector_rs`` 가 이미 그 선례다: KR 엔진이지만 커널에 있어 ``us_scan``
이 그대로 재사용한다). 승격 전에는 **조립 경계(us_scan/us_scan_runner)가 그 함수를 import 할 수
없으므로 이 축은 스캔에 배선될 수 없다** — 그 사실을 숨기지 않고 여기 적어 둔다.

## 재료 (신규 네트워크 콜 0)

* **종목 조정 일봉** = 호출자가 이미 들고 있는 패널(``bars_by_symbol``). 라이브 스캔이면
  ``us_scan`` 이 그 패스에서 받은 yfinance 2y 벌크(``auto_adjust=True``)이고, 오프라인이면
  ``UsMarketOhlcvStore.bar_series`` 원장이다. 이 모듈은 스스로 fetch 하지 않는다(생산자 1곳 규율).
* **시장 시계열** = ``trade.application.us_index_history.load_us_benchmark`` 가 읽는 SPY 일봉 캐시
  (``data/state/us_spy_index_history.json``). SPX/DJI 는 라이선스 지수라 무료 티어에 일봉이 없어
  시장 관례대로 ETF 대용을 쓴다 — 라벨을 evidence 에 실어 화면이 "지수"로 위장하지 않는다.

## 정렬 — 위치가 아니라 **날짜**로 맞춘다 (KR 실버그 클래스)

잔차 모멘텀은 종목 수익률을 시장 수익률에 회귀하므로 두 시계열이 **같은 달력**을 공유해야 한다.
KR 어댑터는 과거에 후행 위치 정렬(trailing positional)을 썼다가 결번(거래정지·결측 세션) 하루가
베타를 통째로 오염시키는 조용한 버그를 냈고, 지수 날짜 spine 에 종목을 투영하는 방식으로 고쳤다.
:func:`date_align` 은 그 규약의 US 사본이며(경계 때문에 import 불가), 동치성은
``test_us_factor_provider.py`` 가 KR 구현과 **같은 입력·같은 출력**으로 단언해 잠근다.

## 가중 0 (measure-then-weight)

이 축은 **랭킹·사이징·진입에 닿지 않는다**. 산출물은 ①engine_votes 태그 문자열 ②관측용 provenance
dict 뿐이고, ``us_scout`` 의 ``family_pctiles``/``FAMILY_WEIGHTS`` 는 건드리지 않는다. provenance
dict 의 ``family`` 값(:data:`US_FACTOR_VOTE_FAMILY`)은 ``FAMILY_WEIGHTS`` 에 **없는 키**라, 누가
실수로 그것을 점수 혼합에 접어 넣더라도 ``weights.get(fam, 0.0)`` 이 분자·분모에 0 을 더해 점수가
바뀔 수 없다(구조적 보증). 가중은 아래 forward 계약이 측정된 뒤에만 논의 대상이다.

## 측정 계약 (결과를 보기 **전** 고정)

primary = **+21 거래일 · ``NEXT_OPEN_TO_CLOSE`` · rank-IC(Spearman) · 월 단위 독립 관측 12개 ·
|t| >= 2**. 대조군 = **같은 스캔 파일의 태그 없는 후보**(시장 지수 대비가 아니다). 이 값들은 이
모듈이 새로 정한 것이 아니라 KR 이 이미 데이터와 함께 동결한 계약
(:class:`trade.shared.contracts.candidate_schema.GradeMeasurementContract` ·
``trade.learn.measurement.candidate_grade_forward.CONTROL_SAME_SCAN_PEERS``)을 **그대로** 쓴 것이다
— 두 시장이 다른 지표를 쓰면 "미장이 국장보다 낫다"를 비교할 근거가 사라진다. 판정 전 방향
언급 금지: LEADER/LAGGARD 는 분포상 위치 라벨이지 수익 주장이 아니다.

태그 자체의 측정 등록부는 ``trade.learn.measurement.reject_tracker.signal_unit_registry``
(``MOMENTUM_TAGS``, PER_STOCK)이며 시장 중립이라 US 생산자에도 그대로 적용된다.
"""
from __future__ import annotations

import math
import os
from collections.abc import Callable, Mapping, Sequence
from dataclasses import replace
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any, Protocol

from trade.application.us_index_history import US_BENCHMARK_LABEL, load_us_benchmark
from trade.shared.contracts.candidate_schema import (
    GRADE_BASIS_UNMEASURED_PRIOR,
    GradeMeasurementContract,
)
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from trade.shared.paths import DATA_STATE_DIR
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

# ── 태그 어휘 ────────────────────────────────────────────────────────────────────────────────
# SSOT = ``trade.strategy.signals.enrich.momentum`` 의 동명 상수. 계층 경계(모듈 docstring)로
# import 가 불가해 리터럴로 두고 ``test_us_factor_provider.py`` 가 KR 상수와의 동일성을 단언한다
# (signal_unit_registry 의 detector 태그와 같은 drift-guard 규약). 이름을 여기서 새로 지어서는
# 안 된다 — 태그 어휘가 갈리면 측정 등록부·근거 렌즈·데스크 투영이 시장별로 이원화된다.
TAG_RESIDUAL_MOMENTUM_LEADER = "RESIDUAL_MOMENTUM_LEADER"
TAG_RESIDUAL_MOMENTUM_LAGGARD = "RESIDUAL_MOMENTUM_LAGGARD"
TAG_COUNTER_TREND_LEADER = "COUNTER_TREND_LEADER"
TAG_COUNTER_TREND_LAGGARD = "COUNTER_TREND_LAGGARD"

# 이 생산자가 낼 수 있는 태그 전량(등록부 대조용 — 측정 family 는 momentum).
US_FACTOR_TAGS: tuple[str, ...] = (
    TAG_RESIDUAL_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
    TAG_COUNTER_TREND_LAGGARD,
)

# ── 측정 계약(사전 등록·동결) ────────────────────────────────────────────────────────────────
# KR 이 후보 파일에 동결한 계약을 그대로 쓴다(커널 dataclass 라 import 가능 = 리터럴 0).
US_COUNTER_TREND_MEASUREMENT_CONTRACT = GradeMeasurementContract()
# 대조군 라벨. SSOT = ``candidate_grade_forward.CONTROL_SAME_SCAN_PEERS`` (trade.learn 이라 경계상
# import 불가 → 리터럴 + drift-guard 테스트, 태그와 같은 규약).
US_COUNTER_TREND_CONTROL = "SAME_SCAN_NON_TAGGED_PEERS"
# 임계·prior 의 근거 등급. 아직 forward 표본이 0 이므로 어떤 컷도 "측정된 값"이 아니다.
US_FACTOR_PRIOR_BASIS = GRADE_BASIS_UNMEASURED_PRIOR

# ── 산출 형태 ────────────────────────────────────────────────────────────────────────────────
US_FACTOR_SOURCE = "us_factor_momentum"
US_FACTOR_VOTE_ENGINE = "US_RESIDUAL_MOMENTUM"
# ``us_scout.FAMILY_WEIGHTS`` 에 **없는** 키(가중 0 의 구조적 보증 — 모듈 docstring §가중 0).
US_FACTOR_VOTE_FAMILY = "residual_momentum"

# ── env 노출(둘 다 KR prior 승계·UNMEASURED_PRIOR) ────────────────────────────────────────────
# 미달 시 축이 통째로 죽는 두 하한만 노출한다. 미설정/무효 → **주입된 KR params 의 값 그대로**
# (여기에 숫자를 다시 적지 않는다 = prior 이원화 0).
US_FACTOR_DOWN_DAYS_MIN_ENV = "US_FACTOR_DOWN_DAYS_MIN"
US_FACTOR_MIN_SYMBOLS_ENV = "US_FACTOR_MIN_SYMBOLS"

# 벤치마크 spine 이 anchor 보다 몇 세션까지 뒤처져도 되나(prior 1 = EOD 캐시 갱신 지연 1세션 허용).
# 넘으면 잔차는 그 최근 구간을 못 본 채 계산된 것이라 evidence 를 STALE 로 강등한다(KR S8-e 동형).
_SPINE_MAX_LAG_SESSIONS = 1
# 유동성 상위 N 횡단면 기본 폭(KR ``KrxFactorMomentumProvider(top_n=500)`` 승계).
_DEFAULT_TOP_N = 500
# 잔차 창(252+21+126+2 = 401 거래일)을 덮는 달력일수. US ~252 거래일/년 → 620일 ≈ 428 거래일.
_DEFAULT_HISTORY_CALENDAR_DAYS = 620


class ResidualMomentumLike(Protocol):
    """주입된 순수 함수가 돌려주는 신호의 구조적 계약(KR ``ResidualMomentumSignal``).

    nominal import 를 못 하므로 structural typing 으로 잡는다 — 필드 이름이 갈리면 테스트가
    KR 실객체로 즉시 깨진다.
    """

    symbol: str
    residual_mom: float
    avg_beta: float
    n_days: int
    rating: int
    is_leader: bool
    is_laggard: bool
    down_residual_mom: float | None
    down_days_n: int
    down_rating: int | None
    is_counter_trend_leader: bool
    is_counter_trend_laggard: bool


# (stock_closes_by_symbol, market_closes, params) -> {symbol: signal}
ComputeResidualMap = Callable[
    [Mapping[str, Sequence[float]], Sequence[float], Any],
    Mapping[str, ResidualMomentumLike],
]
# () -> (label, {YYYYMMDD: close}) — 기본 구현은 SPY 디스크 캐시(네트워크 0).
BenchmarkFetch = Callable[[], tuple[str | None, Mapping[str, float] | None]]


def _env_int(name: str, fallback: int) -> int:
    """env 정수 해석(부재/무효/비양수 → fallback). KR ``_env_min_down_days`` 동형 fail-soft."""
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return fallback
    try:
        value = int(str(raw).strip())
    except (TypeError, ValueError):
        return fallback
    return value if value > 0 else fallback


def resolve_us_residual_params(base: Any) -> Any:
    """KR ``ResidualMomentumParams`` → US env 오버라이드가 적용된 사본.

    ``min_down_days``(하락일 파티션 최소 표본)·``min_symbols``(횡단면 최소 표본) **둘만** 노출한다.
    두 값 모두 기본은 **주입된 KR params 의 값 그대로**이며(prior 승계 — 미장 전용 숫자를 새로
    지어내지 않는다) 근거 등급은 :data:`US_FACTOR_PRIOR_BASIS` = ``UNMEASURED_PRIOR`` 다: 미장
    forward 표본이 아직 0 이라 어떤 값도 측정으로 뒷받침되지 않는다(원칙 E). ``dataclasses.replace``
    를 쓰므로 KR dataclass 를 import 하지 않고도 검증(``__post_init__``)이 그대로 걸린다.
    """
    return replace(
        base,
        min_down_days=_env_int(US_FACTOR_DOWN_DAYS_MIN_ENV, base.min_down_days),
        min_symbols=_env_int(US_FACTOR_MIN_SYMBOLS_ENV, base.min_symbols),
    )


def date_align(
    symbol_to_dated: Mapping[str, Mapping[str, float]],
    benchmark_dated: Mapping[str, float],
) -> tuple[dict[str, list[float]], list[float]]:
    """종목들을 벤치마크 **날짜 spine** 에 투영 → (정렬된 종목 종가, 시장 종가), 오래된→최신.

    KR ``KrxFactorMomentumProvider._date_align`` 의 규약 사본이다(계층 경계로 import 불가 —
    모듈 docstring). 동치성은 ``test_us_factor_provider.py`` 가 KR 구현과 같은 입력·같은 출력으로
    단언해 잠근다.

    규약: 수학은 시장 시계열을 **하나만** 받으므로 벤치마크의 거래일이 공통 spine 이다. spine 의
    각 날짜에 대해 그 종목이 거래한 날은 그 종가를, 거래정지·결측인 날은 **직전 종가를 이월**한다
    (그 날 수익률 0 = 시장 수익률과 같은 날짜에 짝지어짐). spine 시작보다 **늦게 상장**해 앞부분
    종가가 아예 없는 종목은 정렬 불가로 **드롭**한다(앞선 가격을 날조하지 않는다). 표본 하한·
    분산 가드는 하류의 순수 함수가 자기 계약으로 건다.
    """
    spine = sorted(benchmark_dated)
    market_closes = [benchmark_dated[d] for d in spine]
    aligned: dict[str, list[float]] = {}
    for symbol, dated in symbol_to_dated.items():
        closes: list[float] = []
        last: float | None = None
        leading_gap = False
        for day in spine:
            if day in dated:
                last = dated[day]
            if last is None:
                leading_gap = True  # spine 날짜가 이 종목의 첫 거래일보다 앞선다
                break
            closes.append(last)
        if not leading_gap and len(closes) == len(spine):
            aligned[symbol] = closes
    return aligned, market_closes


def _default_benchmark_fetch(
    state_dir: str | Path | None,
) -> tuple[str | None, Mapping[str, float] | None]:
    """SPY 일봉 캐시 판독(디스크만·네트워크 0). 부재/전량 손상 → (None, None)."""
    return load_us_benchmark(state_dir if state_dir is not None else DATA_STATE_DIR)


def _anchor_as_of(latest_yyyymmdd: str) -> str:
    """완료 세션 날짜(YYYYMMDD) → ISO 타임스탬프(SourceEvidence 계약 충족용).

    이 축이 아는 사실은 **완료 세션 날짜** 뿐이라 없는 시각을 지어내지 않고 그 날짜의 UTC 자정으로
    정규화한다(정확한 anchor 는 revision 의 ``@YYYYMMDD`` 가 그대로 들고 있다). KR 어댑터가 KST
    자정을 쓰는 것과 같은 규약이며, 미장은 ET 가 DST 로 흔들려 시장 로컬 자정을 쓰지 않는다.
    """
    return (
        f"{latest_yyyymmdd[:4]}-{latest_yyyymmdd[4:6]}-{latest_yyyymmdd[6:8]}T00:00:00+00:00"
    )


def _shifted_date(latest_yyyymmdd: str, calendar_days: int) -> str:
    """anchor 에서 달력일수만큼 뒤로 물린 창 시작(YYYYMMDD)."""
    return (
        datetime.strptime(latest_yyyymmdd, "%Y%m%d") - timedelta(days=calendar_days)
    ).strftime("%Y%m%d")


class UsFactorMomentumProvider:
    """심볼 → 미장 잔차 모멘텀 신호(+하락일 파티션). 첫 조회에서 횡단면을 1회 계산해 캐시한다.

    KR ``KrxFactorMomentumProvider`` 의 미장 자매다. 다른 점은 두 가지뿐이다: ①per-symbol fetch 가
    없다(호출자가 이미 들고 있는 패널을 받는다 = 네트워크 0) ②동적 모멘텀 축은 이식하지 않았다
    (이 슬라이스의 대상은 역행 강도 축 하나 — 안 잰 축을 늘리지 않는다).

    미랭크/이력부족/표본미달 → ``None``·무태그. "측정 불가"와 "열위"는 구분한다(원칙 D):
    하락일 표본이 모자라면 COUNTER_TREND 태그는 **둘 다 미부착**이고 ``down_days_n`` 이 사유로 남는다.
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        compute_residual_map: ComputeResidualMap,
        residual_params: Any,
        bars_by_symbol: Mapping[str, Sequence[DailyBar]] | None = None,
        rank_by: Mapping[str, float] | None = None,
        top_n: int = _DEFAULT_TOP_N,
        history_calendar_days: int = _DEFAULT_HISTORY_CALENDAR_DAYS,
        benchmark_fetch: BenchmarkFetch | None = None,
        benchmark_state_dir: str | Path | None = None,
        benchmark_label: str = US_BENCHMARK_LABEL,
        spine_max_lag_sessions: int = _SPINE_MAX_LAG_SESSIONS,
        apply_env_overrides: bool = True,
    ) -> None:
        """``latest_completed_date`` = 완료 세션 YYYYMMDD (look-ahead anchor · ``us_gates`` 의 컷과 같은 값).

        ``bars_by_symbol`` = 그 패스가 이미 들고 있는 완료 일봉 패널(라이브 = yfinance 벌크,
        오프라인 = ``UsMarketOhlcvStore.bar_series``). ``rank_by`` = 횡단면 상위 N 선별 기준(거래대금
        USD 내림차순 — KR 의 turnover 상위 N 과 같은 의도). 미주입이면 패널 순서를 그대로 쓰되
        ``top_n`` 컷은 유지하고 그 사실을 evidence 에 남긴다.

        ``compute_residual_map`` 은 **필수**다(기본값 없음): 계산 SSOT 를 이 모듈이 소유하지 않으며,
        주입이 없으면 조용한 빈 맵 대신 생성 자체가 실패해야 한다.
        """
        if not (
            isinstance(latest_completed_date, str)
            and len(latest_completed_date) == 8
            and latest_completed_date.isdigit()
        ):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        if compute_residual_map is None:
            raise ValueError("compute_residual_map is required (계산 SSOT 주입 — 조용한 빈 맵 금지)")
        if top_n < 1:
            raise ValueError("top_n must be >= 1")
        if history_calendar_days < 1:
            raise ValueError("history_calendar_days must be >= 1")
        if spine_max_lag_sessions < 0:
            raise ValueError("spine_max_lag_sessions must be >= 0")
        self._latest = latest_completed_date
        self._start = _shifted_date(latest_completed_date, history_calendar_days)
        self._compute = compute_residual_map
        self._params = (
            resolve_us_residual_params(residual_params)
            if apply_env_overrides else residual_params
        )
        self._panel: Mapping[str, Sequence[DailyBar]] = bars_by_symbol or {}
        self._rank_by = rank_by
        self._top_n = top_n
        self._benchmark_fetch: BenchmarkFetch = (
            benchmark_fetch
            if benchmark_fetch is not None
            else (lambda: _default_benchmark_fetch(benchmark_state_dir))
        )
        self._benchmark_label = benchmark_label
        self._spine_max_lag_sessions = spine_max_lag_sessions
        self._residual_map: dict[str, ResidualMomentumLike] | None = None
        self._built = False
        # 결손 사유(조용한 빈 맵 금지 — evidence 로 후보 파일까지 전파).
        self._error: str | None = None
        self._universe_size = 0
        self._spine_end: str | None = None
        self._spine_lag_sessions: int | None = None
        self._down_rated = 0

    # ---- public seams ------------------------------------------------------ #

    def get_residual_momentum(self, symbol: str) -> ResidualMomentumLike | None:
        """KR ``ResidualMomentumProvider`` seam 과 같은 이름·같은 의미(미랭크 → None)."""
        if not self._built:
            self._build()
        assert self._residual_map is not None
        return self._residual_map.get(symbol)

    def tags(self, symbol: str) -> tuple[str, ...]:
        """이 심볼의 engine_votes 태그(전체 창 축 + 하락일 축, 부착 순서 = KR ``residual_momentum_vote``).

        두 축은 **별 축**이라 동시 부착될 수 있다(같은 잔차의 다른 구간 합 = 포함관계 아님).
        하락일 축이 무랭크(표본 미달·부분 모집단 분산 0)면 COUNTER_TREND 는 **둘 다 미부착**이다 —
        "역행 열위"가 아니라 "못 쟀다"(원칙 D).
        """
        signal = self.get_residual_momentum(symbol)
        if signal is None:
            return ()
        out: list[str] = []
        if signal.is_leader:
            out.append(TAG_RESIDUAL_MOMENTUM_LEADER)
        if signal.is_laggard:
            out.append(TAG_RESIDUAL_MOMENTUM_LAGGARD)
        if signal.is_counter_trend_leader:
            out.append(TAG_COUNTER_TREND_LEADER)
        if signal.is_counter_trend_laggard:
            out.append(TAG_COUNTER_TREND_LAGGARD)
        return tuple(out)

    def provenance_vote(self, symbol: str) -> dict[str, Any] | None:
        """관측용 provenance dict(US ``engine_votes`` 의 dict 관례 — ``US_SECTOR_RS`` 와 같은 모양).

        **가중 0**: ``family`` 는 ``us_scout.FAMILY_WEIGHTS`` 에 없는 키라 점수 혼합에 접어 넣어도
        분자·분모에 0 을 더한다. ``down_pctile``/``down_days_n`` 을 같이 실어 "리더가 아님"과
        "표본이 없어 못 쟀음"을 화면에서 구분할 수 있게 한다. 미랭크 → None(omit).
        """
        signal = self.get_residual_momentum(symbol)
        if signal is None:
            return None
        return {
            "engine": US_FACTOR_VOTE_ENGINE,
            "family": US_FACTOR_VOTE_FAMILY,
            "pctile": float(signal.rating),
            "raw": round(float(signal.residual_mom), 6),
            "down_pctile": (
                float(signal.down_rating) if signal.down_rating is not None else None
            ),
            "down_raw": (
                round(float(signal.down_residual_mom), 6)
                if signal.down_residual_mom is not None else None
            ),
            "down_days_n": int(signal.down_days_n),
            "tags": list(self.tags(symbol)),
        }

    def counts(self) -> dict[str, int]:
        """관측 카운트(횡단면 규모·하락일 축 커버리지·태그 건수) — 로그·probe·evidence 공용."""
        if not self._built:
            self._build()
        assert self._residual_map is not None
        signals = list(self._residual_map.values())
        return {
            "universe": self._universe_size,
            "rated": len(signals),
            "down_rated": self._down_rated,
            TAG_RESIDUAL_MOMENTUM_LEADER: sum(1 for s in signals if s.is_leader),
            TAG_RESIDUAL_MOMENTUM_LAGGARD: sum(1 for s in signals if s.is_laggard),
            TAG_COUNTER_TREND_LEADER: sum(1 for s in signals if s.is_counter_trend_leader),
            TAG_COUNTER_TREND_LAGGARD: sum(1 for s in signals if s.is_counter_trend_laggard),
        }

    # ---- health / evidence ------------------------------------------------- #

    def source_evidence(self) -> SourceEvidence:
        """이 패스에서 역행 강도 축이 실제로 살아 있었는지(KR ``KrxFactorMomentumProvider`` 동형).

        건강 판정 순서: ①패널·벤치마크 결손 = 소스 장애(BROKEN — 오늘 신호가 없는 것이 아니라
        **못 잰** 것) ②미빌드/무랭크 = EMPTY ③벤치마크 spine 이 anchor 보다 ``spine_max_lag_sessions``
        넘게 뒤처짐 = STALE(계약에 DEGRADED 등급이 없어 의미가 같은 STALE 을 쓰고 사유는 error_code
        로 구분) ④그 외 LIVE. ``revision`` 에 횡단면 규모·하락일 축 커버리지·spine 끝·벤치마크
        라벨·prior 등급·측정 계약을 **함께 각인**한다(계약이 데이터와 같이 굳어야 사후 지표
        갈아타기가 불가능해진다).
        """
        if not self._built:
            self._build()
        assert self._residual_map is not None
        rated = len(self._residual_map)
        spine_stale = (
            self._spine_lag_sessions is not None
            and self._spine_lag_sessions > self._spine_max_lag_sessions
        )
        error_code = self._error
        reasons: list[str] = []
        if self._error is not None:
            health = EvidenceHealth.BROKEN
            reasons.append(self._error)
        elif rated == 0:
            health = EvidenceHealth.EMPTY
            reasons.append(
                "residual momentum cross-section empty (sample below min_symbols or zero dispersion)"
            )
        elif spine_stale:
            health = EvidenceHealth.STALE
            error_code = "US_FACTOR_BENCHMARK_SPINE_STALE"
        else:
            health = EvidenceHealth.LIVE
        if spine_stale:
            reasons.append(
                f"benchmark spine ends {self._spine_end} — {self._spine_lag_sessions} session(s) "
                f"behind anchor {self._latest} (residual momentum misses that window)"
            )
        elif rated and self._down_rated == 0:
            reasons.append(
                "down-day partition unranked (sub-population below min_symbols) — "
                "COUNTER_TREND tags omitted, not negative"
            )
        contract = US_COUNTER_TREND_MEASUREMENT_CONTRACT
        return SourceEvidence(
            source=US_FACTOR_SOURCE,
            revision=(
                f"universe:{self._universe_size}:top{self._top_n}@{self._latest}"
                f":residual{rated}:down{self._down_rated}"
                f":spine{self._spine_end or 'none'}:bench{self._benchmark_label}"
                f":basis{US_FACTOR_PRIOR_BASIS}"
                f":contract{contract.metric}/{contract.horizon_days}/{contract.basis}"
                f"/{contract.observation_unit}{contract.min_observations}/t{contract.min_abs_t}"
                f":control{US_COUNTER_TREND_CONTROL}"
                f":mindown{self._params.min_down_days}:minsym{self._params.min_symbols}"
            ),
            as_of=_anchor_as_of(self._latest),
            health=health,
            coverage=(rated / self._universe_size) if self._universe_size else 0.0,
            blank_reason="; ".join(reasons) or None,
            error_code=error_code,
        )

    # ---- lazy build -------------------------------------------------------- #

    def _build(self) -> None:
        """패널 + 벤치마크 → 날짜 정렬 → KR 순수 함수 1회 호출 → 횡단면 캐시.

        빌드 밖으로 예외를 내보내지 않는다(실패 = 빈 맵 + 사유 각인). 어떤 실패도 스캔을 막아서는
        안 된다 — 이 축은 가중 0 관측 축이다.
        """
        self._built = True
        self._residual_map = {}

        symbols = self._select_symbols()
        if not symbols:
            return
        benchmark_dated = self._benchmark_closes_by_date()
        if not benchmark_dated:
            return

        symbol_to_dated = {
            symbol: dated
            for symbol in symbols
            if (dated := self._completed_closes_by_date(symbol))
        }
        if not symbol_to_dated:
            self._error = "US_FACTOR_PANEL_EMPTY_IN_WINDOW"
            log.warning(
                "us_factor_momentum: no symbol has completed closes in [%s, %s] — map empty",
                self._start, self._latest,
            )
            return
        self._record_spine_lag(benchmark_dated, symbol_to_dated)
        aligned_stock, market_closes = date_align(symbol_to_dated, benchmark_dated)
        computed = self._compute(aligned_stock, market_closes, self._params)
        self._residual_map = dict(computed)
        self._down_rated = sum(
            1 for s in self._residual_map.values() if s.down_rating is not None
        )
        log.info(
            "us_factor_momentum_map_built",
            extra={
                "latest_completed": self._latest,
                "universe": self._universe_size,
                "with_history": len(symbol_to_dated),
                "aligned": len(aligned_stock),
                "residual_rated": len(self._residual_map),
                "down_rated": self._down_rated,
                "spine_end": self._spine_end,
                "spine_lag_sessions": self._spine_lag_sessions,
            },
        )

    def _select_symbols(self) -> list[str]:
        """횡단면 모집단 = 패널 심볼의 유동성 상위 ``top_n``.

        ``rank_by`` 가 있으면 값 내림차순(동률·비유한은 심볼 오름차순으로 결정적 tie-break),
        없으면 패널 순서 그대로 자른다 — 후자는 "유동성 순서가 아님"이 evidence 에 남아야 하므로
        사유를 각인한다. 패널 자체가 비면 소스 장애로 본다(오늘 후보가 없는 것과 다르다).
        """
        if not self._panel:
            self._error = "US_FACTOR_PANEL_NOT_INJECTED"
            log.warning("us_factor_momentum: no bar panel injected — map empty (honest)")
            return []
        symbols = list(self._panel)
        if self._rank_by is not None:
            def _key(symbol: str) -> tuple[float, str]:
                value = self._rank_by.get(symbol) if self._rank_by else None
                finite = (
                    isinstance(value, (int, float))
                    and not isinstance(value, bool)
                    and math.isfinite(value)
                )
                return (-float(value) if finite else math.inf, symbol)

            symbols.sort(key=_key)
        selected = symbols[: self._top_n]
        self._universe_size = len(selected)
        return selected

    def _completed_closes_by_date(self, symbol: str) -> dict[str, float] | None:
        """``{YYYYMMDD: close}`` — 창 [start, latest] 안의 완료봉만. 없으면 None(그 심볼 스킵).

        ``date <= latest`` 컷은 방어적이다: 호출자가 이미 완료봉만 넘기더라도, 장중 미완료 봉이
        한 번이라도 섞이면 후행 창 전체가 오염된다.
        """
        bars = self._panel.get(symbol) or ()
        dated = {
            bar.date: bar.close
            for bar in bars
            if self._start <= bar.date <= self._latest
        }
        return dated or None

    def _benchmark_closes_by_date(self) -> dict[str, float] | None:
        """벤치마크(SPY) 완료 종가 ``{YYYYMMDD: close}`` — 창 안만. 실패/빈 캐시 → None + 사유."""
        try:
            label, closes = self._benchmark_fetch()
        except Exception as exc:  # 소스 경계: 관측 축 하나가 스캔을 막아서는 안 된다
            self._error = "US_FACTOR_BENCHMARK_UNAVAILABLE"
            log.warning("us_factor_momentum: benchmark fetch failed — map empty: %s", exc)
            return None
        if label:
            self._benchmark_label = label
        windowed = (
            {
                day: value
                for day, value in closes.items()
                if self._start <= day <= self._latest
            }
            if closes else {}
        )
        if not windowed:
            self._error = "US_FACTOR_BENCHMARK_UNAVAILABLE"
            log.warning(
                "us_factor_momentum: benchmark has no completed close in [%s, %s] — map empty",
                self._start, self._latest,
            )
            return None
        return windowed

    def _record_spine_lag(
        self,
        benchmark_dated: Mapping[str, float],
        symbol_to_dated: Mapping[str, Mapping[str, float]],
    ) -> None:
        """벤치마크 spine 끝과 그 뒤로 **패널이 실제로 가진 세션 수**(=지연)를 기록한다.

        캘린더를 새로 부르지 않는다: 패널에 있는 날짜가 곧 그 창의 실거래 세션이므로, spine 끝
        이후·anchor 이하의 패널 날짜 수가 그대로 "잔차가 놓친 세션 수"다(KR ``_record_spine_lag`` 동형).
        """
        self._spine_end = max(benchmark_dated)
        panel_dates = {
            day
            for dated in symbol_to_dated.values()
            for day in dated
            if self._spine_end < day <= self._latest
        }
        self._spine_lag_sessions = len(panel_dates)
        if self._spine_lag_sessions > self._spine_max_lag_sessions:
            log.warning(
                "us_factor_benchmark_spine_stale",
                extra={
                    "spine_end": self._spine_end,
                    "anchor": self._latest,
                    "lag_sessions": self._spine_lag_sessions,
                    "max_lag_sessions": self._spine_max_lag_sessions,
                },
            )


__all__ = [
    "TAG_COUNTER_TREND_LAGGARD",
    "TAG_COUNTER_TREND_LEADER",
    "TAG_RESIDUAL_MOMENTUM_LAGGARD",
    "TAG_RESIDUAL_MOMENTUM_LEADER",
    "US_COUNTER_TREND_CONTROL",
    "US_COUNTER_TREND_MEASUREMENT_CONTRACT",
    "US_FACTOR_DOWN_DAYS_MIN_ENV",
    "US_FACTOR_MIN_SYMBOLS_ENV",
    "US_FACTOR_PRIOR_BASIS",
    "US_FACTOR_SOURCE",
    "US_FACTOR_TAGS",
    "US_FACTOR_VOTE_ENGINE",
    "US_FACTOR_VOTE_FAMILY",
    "UsFactorMomentumProvider",
    "date_align",
    "resolve_us_residual_params",
]
