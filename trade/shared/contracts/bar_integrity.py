"""봉 무결성(TF 정합) 값객체 — KR/US 공용 관측 축(W3-T2/T3/T6).

한 시계열(일봉·분봉)이 "그 기간에 있어야 할 봉을 실제로 다 가졌는가"를 **판정이 아니라 사실로**
싣는 계약이다. 판정 로직은 순수 커널 :mod:`trade.shared.quant.bar_integrity` 가 소유하고 이 모듈은
값과 어휘(verdict·code·price_basis)만 소유한다(``instrument_evidence`` 와 같은 분업).

**왜 필요했나**(2026-09-05 read-only 실측): ``ChartSeries.gap_count`` 슬롯은 계약에 있는데 5개 생산
지점이 전부 ``None`` 하드코딩이라 영속된 1,036 파일이 100% null 이었고, 데스크는 늘 "결번 미상"을
띄웠다. 일봉 결번은 ``krx_bar_provider._aligned_series`` 가 **압축**해 ATR14/RVOL20 이 비연속 창을
쓰면서도 플래그가 0 이었다(KR 2.72%·US 24.94% 심볼). 같은 심볼의 1m(``adjusted=false``)과
1d(``adjusted=true``)가 상수배로 공존해도(052710 ×1.0998, 5일 전건) 기존 CA 가드 2종은 **한 시계열
내부**만 보므로 못 봤다.

**경계(진입 차단 아님)**: 이 축은 관측 전용이다. verdict 는 원장·표면·측정에만 흐르고 진입 게이트로
쓰지 않는다(그 승격은 후속 T4 소관). ``UNKNOWN`` 은 절대 ``COMPLETE`` 로 강등하지 않는다 — "판정할
근거가 없었다"와 "온전하다"는 다른 사실이다(원칙 D).
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

BAR_INTEGRITY_SCHEMA_VERSION = "bar_integrity.v1"

# 결번 라벨을 원장에 몇 개까지 실을지. 전량이면 한 행이 수백 라벨로 부풀고, 0 이면 "왜 결번인가"를
# 사후에 못 짚는다(2026-09-05 실측이 그 필요를 확정 — 아래 ``missing_sample`` 주석).
MISSING_SAMPLE_CAP = 10


class BarIntegrityError(ValueError):
    """봉 무결성 값이 모순되거나 안전하게 읽히지 않는다."""


class BarIntegrityVerdict(StrEnum):
    """한 시계열의 무결성 판정.

    * ``COMPLETE``   — 기대 봉을 전부 가졌고 다른 결함 코드도 없다(코드 0개일 때만 허용).
    * ``GAPPED``     — 관측 구간 **내부**에 결번이 있다(상장 이전/이후 미보유는 결번이 아니다).
    * ``STALE``      — 마지막 봉이 최신 완료 세션보다 뒤처져 있다.
    * ``MISALIGNED`` — 라벨이 기대 격자에 없거나 조정기준 경계를 넘어 이어붙었다(값 축이 어긋남).
    * ``SUSPECT_CA`` — 하위/상위 TF 종가비가 전 겹침일 상수 = 미수정↔수정 혼재 의심.
    * ``LOOKAHEAD``  — PIT 컷오프 이후 봉이 섞였다(가장 심각 — 측정·판단을 즉시 오염시킨다).
    * ``UNKNOWN``    — 판정 근거(캘린더·겹침일·조정기준)가 없어 판정하지 못했다.
    """

    COMPLETE = "COMPLETE"
    GAPPED = "GAPPED"
    STALE = "STALE"
    MISALIGNED = "MISALIGNED"
    SUSPECT_CA = "SUSPECT_CA"
    LOOKAHEAD = "LOOKAHEAD"
    UNKNOWN = "UNKNOWN"


# 병합 순서(여러 축의 판정을 한 verdict 로 접을 때 **더 심각한 쪽이 이긴다**). UNKNOWN 이 COMPLETE
# 보다 위에 있는 것이 이 표의 핵심이다 — 모르는 것을 온전한 것으로 접으면 그 자리에서 거짓이 된다.
_VERDICT_SEVERITY: dict[BarIntegrityVerdict, int] = {
    BarIntegrityVerdict.COMPLETE: 0,
    BarIntegrityVerdict.UNKNOWN: 1,
    BarIntegrityVerdict.GAPPED: 2,
    BarIntegrityVerdict.STALE: 3,
    BarIntegrityVerdict.MISALIGNED: 4,
    BarIntegrityVerdict.SUSPECT_CA: 5,
    BarIntegrityVerdict.LOOKAHEAD: 6,
}


def verdict_severity(verdict: BarIntegrityVerdict) -> int:
    """병합용 심각도(높을수록 심각). 알 수 없는 값은 계약 위반이라 예외."""
    try:
        return _VERDICT_SEVERITY[BarIntegrityVerdict(verdict)]
    except (KeyError, ValueError) as exc:
        raise BarIntegrityError(f"unknown bar integrity verdict: {verdict!r}") from exc


def worst_verdict(*verdicts: BarIntegrityVerdict) -> BarIntegrityVerdict:
    """여러 판정을 하나로 — 가장 심각한 것. 인자가 없으면 ``UNKNOWN``(날조 금지)."""
    if not verdicts:
        return BarIntegrityVerdict.UNKNOWN
    return max(verdicts, key=verdict_severity)


# ── 사유 코드 SSOT ────────────────────────────────────────────────────────────────────────────
# 코드 문자열은 원장(bar_integrity_verdicts-<date>.jsonl)에 그대로 적재되므로 값을 바꾸면 과거
# 원장과의 대조가 끊긴다. 새 사유는 추가만 한다(리네임 금지).
CODE_SESSION_BARS_MISSING = "SESSION_BARS_MISSING"          # 관측 구간 내부 결번(일봉·세션 축)
CODE_INTERIOR_BAR_MISSING = "INTERIOR_BAR_MISSING"          # 관측 구간 내부 결번(분봉·격자 축)
CODE_SERIES_BEHIND_LATEST_SESSION = "SERIES_BEHIND_LATEST_SESSION"
CODE_AS_OF_AGE_EXCEEDED = "AS_OF_AGE_EXCEEDED"
CODE_BAR_LABEL_OFF_GRID = "BAR_LABEL_OFF_GRID"
CODE_SESSION_MIX_UNTAGGED = "SESSION_MIX_UNTAGGED"          # REGULAR 전용 소비자에 확장장 혼입
CODE_PRICE_BASIS_BOUNDARY_CROSSED = "PRICE_BASIS_BOUNDARY_CROSSED"
CODE_CROSS_TF_CONSTANT_BASIS_DEVIATION = "CROSS_TF_CONSTANT_BASIS_DEVIATION"
CODE_CROSS_TF_VARYING_DEVIATION = "CROSS_TF_VARYING_DEVIATION"
CODE_BAR_AFTER_PIT_CUTOFF = "BAR_AFTER_PIT_CUTOFF"
CODE_EXPECTED_BARS_UNKNOWN = "EXPECTED_BARS_UNKNOWN"        # 캘린더 없음 → 기대 봉 수 미상
CODE_CROSS_TF_INSUFFICIENT_OVERLAP = "CROSS_TF_INSUFFICIENT_OVERLAP"
CODE_PRICE_BASIS_UNKNOWN = "PRICE_BASIS_UNKNOWN"            # envelope v1(price_basis 필드 부재)

# ``us_trade.observe.us_intraday`` 의 봉-무결성 거절 사유 3종. 값은 U-D 이후 관측 원장
# (us_intraday_evidence.jsonl)에 이미 적재된 문자열이라 **그대로** 유지하고, 선언 자리만 여기로
# 옮긴다(리터럴 사본 잔존 금지 — us_intraday 는 이 상수를 import 해 쓴다).
CODE_INSUFFICIENT_COMPLETED_BARS = "INSUFFICIENT_COMPLETED_BARS"
CODE_MISSING_OPENING_BAR = "MISSING_OPENING_BAR"
CODE_INCOMPLETE_OPENING_RANGE = "INCOMPLETE_OPENING_RANGE"

# ── 조정기준(price basis) 어휘 ────────────────────────────────────────────────────────────────
# 값 자체가 아니라 **어느 기준으로 찍힌 값인가**를 각인한다. US 원장 envelope v2 와 ChartSeries
# ``adjusted`` 를 같은 어휘로 읽기 위한 SSOT.
PRICE_BASIS_ADJUSTED = "adjusted"   # 분할·배당 조정가(yfinance auto_adjust=True · KIS 수정주가)
PRICE_BASIS_RAW = "raw"             # 원주가(무수정)
PRICE_BASIS_UNKNOWN = "unknown"     # 각인 없음(v1 envelope·미상) — adjusted 로 가정하지 않는다
PRICE_BASES = frozenset({PRICE_BASIS_ADJUSTED, PRICE_BASIS_RAW, PRICE_BASIS_UNKNOWN})


def price_basis_of(adjusted: object) -> str:
    """``ChartSeries.adjusted``/envelope 불리언 → 조정기준 어휘. None/비불리언 = ``unknown``."""
    if adjusted is True:
        return PRICE_BASIS_ADJUSTED
    if adjusted is False:
        return PRICE_BASIS_RAW
    return PRICE_BASIS_UNKNOWN


# ── SUSPECT_CA 사후 대조(정산) 계약 ───────────────────────────────────────────────────────────
# 대조 상대 = **공시 표제축**(``trade.strategy.signals.fundamentals.dart_disclosure`` 의 분류
# category). ⚠️ 구조화 endpoint 모듈(``dart_governance_events``)에는 무상증자·주식분할 endpoint 가
# **존재하지 않는다**(실측 7종 = elestock·majorstock·tsstkAqDecsn·tsstkDpDecsn·cvbdIsDecsn·
# bdwtIsDecsn·piicDecsn) — 그래서 대조는 표제축을 쓴다.
#
# 가격 기준선을 실제로 옮기는 사건만 담는다: 무상증자(권리락)·유상증자(권리락)·감자/주식병합.
CA_DISCLOSURE_CATEGORIES = frozenset({"free_share", "rights_issue", "capital_reduction"})
# 액면분할("주식분할결정")은 severity 표에 **의도적으로 없다**(호·악재가 아니라 중립이라 점수축에
# 넣을 이유가 없었다). 그러나 조정기준은 확실히 옮기므로 이 대조축에서만 표제로 잡는다.
CA_TITLE_TERMS_OUTSIDE_SEVERITY_TABLE = ("주식분할", "액면분할")
# 사전 고정 판정 기준(결과를 보기 전에 고정 — 원칙 E). SUSPECT_CA 플래그의 precision 이 이 값
# 미만이면 탐지기를 **관측축으로 강등**하고 소비자 승격(T4 진입 게이트)을 하지 않는다.
SUSPECT_CA_PRECISION_FLOOR = 0.80
# 플래그 관측일 ± 이 세션 수 안의 공시를 같은 사건으로 본다(권리락은 공시 후 수 영업일 뒤).
SUSPECT_CA_RECONCILE_HORIZON_SESSIONS = 5


def _codes(value: object) -> tuple[str, ...]:
    if isinstance(value, str) or not isinstance(value, (tuple, list)):
        raise BarIntegrityError("codes must be a tuple of strings")
    out = tuple(str(item) for item in value)
    if any(not item.strip() for item in out):
        raise BarIntegrityError("codes must not contain blanks")
    if len(set(out)) != len(out):
        raise BarIntegrityError("codes must be unique")
    return out


def _non_negative_int(value: object, name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise BarIntegrityError(f"{name} must be a non-negative integer")
    return value


def _optional_non_negative_int(value: object, name: str) -> int | None:
    return None if value is None else _non_negative_int(value, name)


def _optional_finite(value: object, name: str, *, low: float | None = None,
                     high: float | None = None) -> float | None:
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise BarIntegrityError(f"{name} must be finite")
    number = float(value)
    if low is not None and number < low:
        raise BarIntegrityError(f"{name} must be >= {low}")
    if high is not None and number > high:
        raise BarIntegrityError(f"{name} must be <= {high}")
    return number


def _session_mix(value: object) -> tuple[tuple[str, int], ...]:
    if value is None:
        return ()
    if isinstance(value, Mapping):
        items = list(value.items())
    elif isinstance(value, (tuple, list)):
        items = [tuple(item) for item in value]  # type: ignore[misc]
    else:
        raise BarIntegrityError("session_mix must be a mapping or pair sequence")
    out: list[tuple[str, int]] = []
    for item in items:
        if not isinstance(item, tuple) or len(item) != 2:
            raise BarIntegrityError("session_mix entries must be (tag, count) pairs")
        tag, count = item
        if not isinstance(tag, str) or not tag.strip():
            raise BarIntegrityError("session_mix tag must be a non-empty string")
        out.append((tag, _non_negative_int(count, f"session_mix[{tag}]")))
    if len({tag for tag, _ in out}) != len(out):
        raise BarIntegrityError("session_mix tags must be unique")
    return tuple(sorted(out))


@dataclass(frozen=True)
class BarIntegrity:
    """한 시계열의 무결성 사실. **불변·직렬화 가능**(원장 1행 = 이 dict + 식별자).

    ``expected_bars`` 는 관측 구간 **내부**의 기대 봉 수다(상장 전·미상장 구간은 기대에 넣지
    않는다 — 없어야 할 봉을 결번으로 세면 전 종목이 GAPPED 가 된다). 캘린더가 없어 기대 봉 수를
    모르면 ``None`` 이고 그때 verdict 는 ``UNKNOWN`` 이다(0 으로 채우지 않는다).
    """

    verdict: BarIntegrityVerdict
    codes: tuple[str, ...] = ()
    expected_bars: int | None = None
    observed_bars: int = 0
    gap_count: int | None = None
    coverage: float | None = None
    max_gap_bars: int | None = None
    age_seconds: float | None = None
    session_mix: tuple[tuple[str, int], ...] = ()
    # 결번 라벨 표본(최대 :data:`MISSING_SAMPLE_CAP` 개). **진단 가능성의 핵심**이다 — 2026-09-05
    # dry-run 에서 9/4 후보 193 종목 중 191 이 GAPPED 였는데, 표본을 보니 전부 같은 두 날짜
    # (20260603·20260717)였다. 표본이 없으면 그 사실이 "191개의 개별 결함"으로 읽혀 원인(캘린더
    # 오탐)을 못 찾는다. 전량이 아니라 표본인 이유는 원장 1행이 무한정 커지지 않게 하기 위함이다.
    missing_sample: tuple[str, ...] = ()
    price_basis: str | None = None
    cross_tf_dev_pct: float | None = None
    schema_version: str = BAR_INTEGRITY_SCHEMA_VERSION

    def __post_init__(self) -> None:
        object.__setattr__(self, "verdict", BarIntegrityVerdict(self.verdict))
        object.__setattr__(self, "codes", _codes(self.codes))
        object.__setattr__(self, "session_mix", _session_mix(self.session_mix))
        object.__setattr__(self, "missing_sample", _codes(self.missing_sample))
        object.__setattr__(
            self, "expected_bars", _optional_non_negative_int(self.expected_bars, "expected_bars")
        )
        object.__setattr__(
            self, "observed_bars", _non_negative_int(self.observed_bars, "observed_bars")
        )
        object.__setattr__(
            self, "gap_count", _optional_non_negative_int(self.gap_count, "gap_count")
        )
        object.__setattr__(
            self, "max_gap_bars", _optional_non_negative_int(self.max_gap_bars, "max_gap_bars")
        )
        object.__setattr__(
            self, "coverage", _optional_finite(self.coverage, "coverage", low=0.0, high=1.0)
        )
        object.__setattr__(
            self, "age_seconds", _optional_finite(self.age_seconds, "age_seconds")
        )
        object.__setattr__(
            self, "cross_tf_dev_pct", _optional_finite(self.cross_tf_dev_pct, "cross_tf_dev_pct")
        )
        if self.price_basis is not None and self.price_basis not in PRICE_BASES:
            raise BarIntegrityError(f"unsupported price_basis: {self.price_basis!r}")
        if self.schema_version != BAR_INTEGRITY_SCHEMA_VERSION:
            raise BarIntegrityError("unsupported bar integrity schema")
        # 정직성 불변식: COMPLETE 는 사유가 없어야 하고, COMPLETE 가 아니면 **왜**가 반드시 있다.
        # (사유 없는 GAPPED/UNKNOWN 은 소비자가 원인을 되짚을 수 없어 관측축의 목적을 잃는다.)
        if self.verdict is BarIntegrityVerdict.COMPLETE and self.codes:
            raise BarIntegrityError("COMPLETE integrity must carry no codes")
        if self.verdict is not BarIntegrityVerdict.COMPLETE and not self.codes:
            raise BarIntegrityError(f"{self.verdict.value} integrity requires at least one code")

    @property
    def is_complete(self) -> bool:
        return self.verdict is BarIntegrityVerdict.COMPLETE

    @property
    def session_mix_map(self) -> dict[str, int]:
        return dict(self.session_mix)

    def merged_with(self, other: BarIntegrity) -> BarIntegrity:
        """두 축(예: 결번 + 교차 TF)의 판정을 접는다 — verdict 는 더 심각한 쪽, 코드는 합집합.

        수치 필드는 **자기 값이 있으면 유지하고 없을 때만** 상대에서 가져온다(축마다 채우는
        필드가 다르므로 덮어쓰기는 사실을 지운다).
        """
        codes = tuple(dict.fromkeys((*self.codes, *other.codes)))
        return BarIntegrity(
            verdict=worst_verdict(self.verdict, other.verdict),
            codes=codes,
            expected_bars=(
                self.expected_bars if self.expected_bars is not None else other.expected_bars
            ),
            observed_bars=max(self.observed_bars, other.observed_bars),
            gap_count=self.gap_count if self.gap_count is not None else other.gap_count,
            coverage=self.coverage if self.coverage is not None else other.coverage,
            max_gap_bars=(
                self.max_gap_bars if self.max_gap_bars is not None else other.max_gap_bars
            ),
            age_seconds=self.age_seconds if self.age_seconds is not None else other.age_seconds,
            session_mix=self.session_mix or other.session_mix,
            missing_sample=self.missing_sample or other.missing_sample,
            price_basis=self.price_basis if self.price_basis is not None else other.price_basis,
            cross_tf_dev_pct=(
                self.cross_tf_dev_pct if self.cross_tf_dev_pct is not None
                else other.cross_tf_dev_pct
            ),
        )

    def to_dict(self) -> dict[str, Any]:
        """원장·표면 투영용 평면 dict. None 필드는 **남긴다**(결손을 0 으로 오독시키지 않는다)."""
        return {
            "schema_version": self.schema_version,
            "verdict": self.verdict.value,
            "codes": list(self.codes),
            "expected_bars": self.expected_bars,
            "observed_bars": self.observed_bars,
            "gap_count": self.gap_count,
            "coverage": self.coverage,
            "max_gap_bars": self.max_gap_bars,
            "age_seconds": self.age_seconds,
            "session_mix": dict(self.session_mix) or None,
            "missing_sample": list(self.missing_sample) or None,
            "price_basis": self.price_basis,
            "cross_tf_dev_pct": self.cross_tf_dev_pct,
        }

    @classmethod
    def from_dict(cls, raw: object) -> BarIntegrity:
        if not isinstance(raw, Mapping):
            raise BarIntegrityError("bar integrity must be an object")
        try:
            verdict = BarIntegrityVerdict(raw.get("verdict"))
        except ValueError as exc:
            raise BarIntegrityError(f"unknown verdict: {raw.get('verdict')!r}") from exc
        return cls(
            verdict=verdict,
            codes=tuple(raw.get("codes") or ()),
            expected_bars=raw.get("expected_bars"),
            observed_bars=raw.get("observed_bars") or 0,
            gap_count=raw.get("gap_count"),
            coverage=raw.get("coverage"),
            max_gap_bars=raw.get("max_gap_bars"),
            age_seconds=raw.get("age_seconds"),
            session_mix=raw.get("session_mix") or (),
            missing_sample=tuple(raw.get("missing_sample") or ()),
            price_basis=raw.get("price_basis"),
            cross_tf_dev_pct=raw.get("cross_tf_dev_pct"),
            schema_version=raw.get("schema_version") or BAR_INTEGRITY_SCHEMA_VERSION,
        )


UNKNOWN_INTEGRITY = BarIntegrity(
    verdict=BarIntegrityVerdict.UNKNOWN, codes=(CODE_EXPECTED_BARS_UNKNOWN,)
)


__all__ = [
    "BAR_INTEGRITY_SCHEMA_VERSION",
    "CA_DISCLOSURE_CATEGORIES",
    "CA_TITLE_TERMS_OUTSIDE_SEVERITY_TABLE",
    "CODE_AS_OF_AGE_EXCEEDED",
    "CODE_BAR_AFTER_PIT_CUTOFF",
    "CODE_BAR_LABEL_OFF_GRID",
    "CODE_CROSS_TF_CONSTANT_BASIS_DEVIATION",
    "CODE_CROSS_TF_INSUFFICIENT_OVERLAP",
    "CODE_CROSS_TF_VARYING_DEVIATION",
    "CODE_EXPECTED_BARS_UNKNOWN",
    "CODE_INCOMPLETE_OPENING_RANGE",
    "CODE_INSUFFICIENT_COMPLETED_BARS",
    "CODE_INTERIOR_BAR_MISSING",
    "CODE_MISSING_OPENING_BAR",
    "CODE_PRICE_BASIS_BOUNDARY_CROSSED",
    "CODE_PRICE_BASIS_UNKNOWN",
    "CODE_SERIES_BEHIND_LATEST_SESSION",
    "CODE_SESSION_BARS_MISSING",
    "CODE_SESSION_MIX_UNTAGGED",
    "MISSING_SAMPLE_CAP",
    "PRICE_BASES",
    "PRICE_BASIS_ADJUSTED",
    "PRICE_BASIS_RAW",
    "PRICE_BASIS_UNKNOWN",
    "SUSPECT_CA_PRECISION_FLOOR",
    "SUSPECT_CA_RECONCILE_HORIZON_SESSIONS",
    "UNKNOWN_INTEGRITY",
    "BarIntegrity",
    "BarIntegrityError",
    "BarIntegrityVerdict",
    "price_basis_of",
    "verdict_severity",
    "worst_verdict",
]
