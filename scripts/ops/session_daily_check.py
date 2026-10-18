"""세션 파생 행(`volume_profiles` · `session_deltas`)의 분봉 합 ↔ 일봉 대조 — 분이 빠진 세션이 HEALTHY 로 서지 않게
(G2-T4 3, 리드 결정 2026-10-19 ①).

분봉 작성기는 체결 없는 분에 봉을 쓰지 않으므로 분 수로는 빠진 분을 셀 수 없다. 그래서 그 세션 정규장 분봉 거래량 합을 같은
세션의 일봉과 견준다. 판정은 행마다 하나(:class:`Verdict`), 행의 품질은 ``healthy`` 가 아니면 DEGRADED.

비교 기준(분모) = 일봉의 **정규장 몫**:

* KR — `stockcore.kr_kernel_day` (= `stock_data::volume_basis::kr_kernel_day`, 정규장 분봉 없이 부름): 2026-09-14 전 = 일봉
  그대로, 그날부터 = 일봉 - 장후 분봉(``bars_ext``; KRX 일봉이 애프터마켓을 센다). 장후 분봉을 모르면 몫도 모른다.
* US — 일봉 그대로(통합 테이프; 분봉과 기준이 달라 아래 상대 규칙만 쓰므로, 날마다 비슷한 장외 몫은 종목 자기 비율에서 지워진다).

기준(`stockcore.volume_basis` — 분봉 = ``bars_minute_volume`` 의 ``basis``, 일봉 = 그 봉 ``source_id`` 의 기준):

* 같음 → **절대 규칙**: 분봉 합 ≥ 몫의 :data:`DAILY_FLOOR_PPM` (98 %) = ``COVERED``, 미만 = ``SHORT_OF_DAILY``.
* 다름(둘 다 진술됨, 예: US 거래소 체결 ↔ 통합 테이프 ≈ 0.49) → **상대 규칙**: 비율 = 분봉 합 / 몫, 같은 종목 직전
  :data:`OWN_RATIO_SESSIONS` 세션(같은 기준 조합, lake 분봉 세션 :data:`OWN_RATIO_LOOKBACK` 개 안)의 비율 중앙값 대비
  :data:`OWN_RATIO_FLOOR_PPM` (50 %) 이상 = ``WITHIN_OWN_RATIO``, 미만 = ``MINUTES_SHORT_VS_OWN_RATIO``. 기준이 다르다는
  사실은 감점하지 않는다(보고에만).
* 어느 쪽이든 진술 없음(또는 그날 분봉 원천이 섞임) → ``BASIS_UNSTATED``.

판정 불가(HEALTHY 아님): ``DAILY_ABSENT`` (그 종목 일봉이 아직 없음 — 저녁 실행은 다음 날 아침 일봉 전이라, 다음 저녁의
최근 3 세션 재빌드가 판정한다; 품질이 바뀌면 다음 revision) · ``AFTER_MINUTES_UNKNOWN`` (KR 09-14 부터, 장후 분봉 모름) ·
``DAILY_SHARE_NOT_POSITIVE`` (몫이 0 이하 — 일봉이 0, 또는 장후 분봉이 일봉보다 큼) · ``OWN_RATIO_HISTORY_SHORT`` (상대 규칙의
이력이 :data:`OWN_RATIO_SESSIONS` 세션 미만) · ``BASIS_UNSTATED``.

비율 · 원인은 행에 칸을 두지 않는다(리드 ① — 칸 추가 없음): 행은 품질만, 일봉 읽기(파티션 @ 세대)는 행의 ``source_revision``
에 입력으로 붙고, 실행 보고(:meth:`DailyCheck.report`)가 원인별 건수 · 102 % 초과 건수 · 짧은 행 전부(날 · 종목 · ppm)를 남긴다.
문턱 98 % · 50 % 는 리드 결정(2026-10-19), 20 세션 · 30 세션 창은 [U].
"""

from __future__ import annotations

from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from statistics import median_low
from typing import Any

import stockcore

#: 규칙 판(바꾸면 올린다) — 실행 보고의 ``daily_check.rule``.
DAILY_CHECK_RULE = "session-daily-check.2026-10-19.2"
#: 같은 기준: 분봉 합이 일봉 정규장 몫의 이 비율(ppm) 이상이어야 HEALTHY (리드 결정 2026-10-19).
DAILY_FLOOR_PPM = 980_000
#: 같은 기준: 이 비율(ppm)을 넘으면 보고에만 센다(합이 일봉보다 큼 — 정정 이중 계산 의심, 감점 없음).
OVER_DAILY_PPM = 1_020_000
#: 다른 기준: 그날 비율이 자기 중앙값의 이 비율(ppm) 이상이어야 HEALTHY (리드 결정 2026-10-19, 실측 근거). US 거래소 체결
#: ÷ 통합 테이프는 날마다 장외 몫만큼 흔들려 작은 공백을 가르지 못한다 — lake 2026-10-16(읽기 전용, 이력 20 세션 있는 종목):
#: 분이 다 있는 세션(≥ 389 분) 2,085 개 중 자기 중앙값의 90 % 미만 12.6 % · 75 % 미만 2.8 % · 60 % 미만 1.1 % · 50 % 미만
#: 0.4 %, 3 분 넘게 빠진 세션 445 개는 90 % 미만 19.1 % · 50 % 미만 0 %. 그래서 바닥은 큰 공백(반나절 수집 공백 ≈ 0.5)만
#: 잡는 50 % — 완전 세션 오탐 0.4 %. 몇 분짜리 공백은 이 규칙으로는 보이지 않는다.
OWN_RATIO_FLOOR_PPM = 500_000
#: 다른 기준: 중앙값을 내는 직전 세션 수 [U] — 이보다 적으면 판정 불가.
OWN_RATIO_SESSIONS = 20
#: 다른 기준: 직전 세션을 찾는 lake 분봉 세션 창 [U].
OWN_RATIO_LOOKBACK = 30

HEALTHY_CODES = frozenset({"COVERED", "WITHIN_OWN_RATIO"})


@dataclass(frozen=True)
class Verdict:
    """한 종목 · 세션의 판정."""

    code: str
    #: 분봉 합 / 일봉 정규장 몫(ppm); 몫이 없으면 ``None``.
    ppm: int | None = None
    #: 일봉 정규장 몫(주).
    share: int | None = None
    #: 상대 규칙의 자기 중앙값(ppm).
    own_median_ppm: int | None = None

    @property
    def healthy(self) -> bool:
        return self.code in HEALTHY_CODES


def _kr_regular_share(day: str, daily: int, after: int | None) -> int | None:
    """KR 일봉의 정규장 몫(`stockcore.kr_kernel_day`, 정규장 분봉 없이) — 모르면 ``None``."""
    got = stockcore.kr_kernel_day(day, daily, None, after)
    return None if got is None else int(got["volume"])


@dataclass
class DailyCheck:
    """한 실행의 대조기 — 일봉 패널은 한 번, 분봉 거래량은 날마다 한 번 읽는다.

    ``targets`` = 판정할 세션들, ``history_days`` = lake 분봉 세션(판정할 날들과 그 앞 날들 — 상대 규칙의 이력). 일봉은 첫
    판정 때 한 번, 가장 이른 판정일의 직전 :data:`OWN_RATIO_LOOKBACK` 세션부터 가장 늦은 판정일까지 읽는다(지금까지 알려진
    것, 봉마다 가장 높은 revision). 읽는 함수들은 시험이 주입한다."""

    lake_root: Path
    market: str
    targets: Sequence[str]
    history_days: Sequence[str]
    known_at_ns: int
    panel: Callable[..., dict[str, Any]] = stockcore.bars_daily_panel
    minute_volume: Callable[[str, str, str], dict[str, dict[str, Any]]] = (
        stockcore.bars_minute_volume
    )
    basis_of: Callable[[str, str], str | None] = stockcore.volume_basis
    kr_share: Callable[[str, int, int | None], int | None] = _kr_regular_share
    counts: Counter = field(default_factory=Counter)
    over_daily: int = 0
    short: list[dict[str, Any]] = field(default_factory=list)
    _daily: dict[tuple[str, str], tuple[int, str]] | None = None
    _generations: list[tuple[str, int]] = field(default_factory=list)
    _minutes: dict[str, dict[str, tuple[int | None, int | None, str | None]]] = field(
        default_factory=dict
    )
    _days: list[str] = field(default_factory=list)

    def __post_init__(self) -> None:
        self._days = sorted(self.history_days)

    # ── reads ────────────────────────────────────────────────────────────────

    def _load_daily(self) -> None:
        """판정할 날들과 그 직전 :data:`OWN_RATIO_LOOKBACK` 세션의 일봉 — 한 번."""
        if self._daily is not None:
            return
        first, end = min(self.targets), max(self.targets)
        before = [d for d in self._days if d < first][-OWN_RATIO_LOOKBACK:]
        start = min([first, *before])
        got = self.panel(str(self.lake_root), self.market, start, end, known_at_ns=self.known_at_ns)
        daily: dict[tuple[str, str], tuple[int, str]] = {}
        for ticker, bars in got["bars"].items():
            for key, volume, source in zip(
                bars["days"], bars["volume"], bars["source"], strict=True
            ):
                if volume is None:
                    continue
                iso = f"{key[:4]}-{key[4:6]}-{key[6:]}"
                daily[(iso, str(ticker))] = (int(volume), str(source))
        self._daily = daily
        self._generations = [(str(p), int(g)) for p, g in got.get("generations", [])]

    def _minutes_of(self, day: str) -> dict[str, tuple[int | None, int | None, str | None]]:
        """그날 종목 → (정규장 분봉 합, 장후 분봉 합, 분봉 기준) — `stockcore.bars_minute_volume`."""
        if day not in self._minutes:
            got = self.minute_volume(str(self.lake_root), self.market, day)
            self._minutes[day] = {
                str(t): (v.get("regular"), v.get("after"), v.get("basis")) for t, v in got.items()
            }
        return self._minutes[day]

    def lineage(self, day: str) -> str:
        """행의 ``source_revision`` 에 붙일 일봉 읽기 — 그날이 든 파티션 @ 세대(읽은 게 없으면 ``none``)."""
        self._load_daily()
        period = f"period={day[:7]}"
        parts = [f"bars/{p}@gen-{g}" for p, g in self._generations if p.endswith(period)]
        return "D1 " + (" + ".join(parts) or f"bars/market={self.market}/tf=D1/{period}@none")

    # ── the rule ─────────────────────────────────────────────────────────────

    def _share(
        self, day: str, ticker: str, minutes_after: int | None
    ) -> tuple[str | None, int | None, str | None]:
        """(원인 | None, 일봉 정규장 몫, 일봉 원천) — 원인이 있으면 판정 불가."""
        assert self._daily is not None
        got = self._daily.get((day, ticker))
        if got is None:
            return "DAILY_ABSENT", None, None
        daily, source = got
        if self.market == "KR":
            share = self.kr_share(day, daily, minutes_after)
            if share is None:
                return (
                    (
                        "AFTER_MINUTES_UNKNOWN"
                        if minutes_after is None
                        else "DAILY_SHARE_NOT_POSITIVE"
                    ),
                    None,
                    source,
                )
        else:
            share = daily
        if share <= 0:
            return "DAILY_SHARE_NOT_POSITIVE", None, source
        return None, share, source

    def verdict(self, day: str, ticker: str, m1_sum: int) -> Verdict:
        """``m1_sum`` = 행 자신의 정규장 분봉 합(매물대 ``total_volume`` · 거래량 차 ``bars_volume``)."""
        self._load_daily()
        _regular, after, minute_basis = self._minutes_of(day).get(ticker, (None, None, None))
        cause, share, source = self._share(day, ticker, after)
        if cause is not None:
            return self._count(Verdict(cause))
        assert share is not None and source is not None
        daily_basis = self.basis_of(self.market, source)
        ppm = m1_sum * 1_000_000 // share
        if minute_basis is None or daily_basis is None:
            return self._count(Verdict("BASIS_UNSTATED", ppm, share))
        if minute_basis == daily_basis:
            if ppm > OVER_DAILY_PPM:
                self.over_daily += 1
            code = "COVERED" if ppm >= DAILY_FLOOR_PPM else "SHORT_OF_DAILY"
            return self._count(Verdict(code, ppm, share), day, ticker)
        history = self._own_ratios(day, ticker, (minute_basis, daily_basis))
        if len(history) < OWN_RATIO_SESSIONS:
            return self._count(Verdict("OWN_RATIO_HISTORY_SHORT", ppm, share))
        own = median_low(history)
        ok = own > 0 and ppm * 1_000_000 >= OWN_RATIO_FLOOR_PPM * own
        code = "WITHIN_OWN_RATIO" if ok else "MINUTES_SHORT_VS_OWN_RATIO"
        return self._count(Verdict(code, ppm, share, own), day, ticker)

    def _own_ratios(self, day: str, ticker: str, bases: tuple[str, str]) -> list[int]:
        """같은 종목 직전 세션들의 비율(ppm, 최근 것부터 :data:`OWN_RATIO_SESSIONS` 개까지) — 같은 기준 조합만."""
        out: list[int] = []
        for past in reversed([d for d in self._days if d < day][-OWN_RATIO_LOOKBACK:]):
            regular, after, minute_basis = self._minutes_of(past).get(ticker, (None, None, None))
            if regular is None or minute_basis != bases[0]:
                continue
            cause, share, source = self._share(past, ticker, after)
            if cause is not None or share is None or source is None:
                continue
            if self.basis_of(self.market, source) != bases[1]:
                continue
            out.append(int(regular) * 1_000_000 // share)
            if len(out) == OWN_RATIO_SESSIONS:
                break
        return out

    def _count(
        self, verdict: Verdict, day: str | None = None, ticker: str | None = None
    ) -> Verdict:
        self.counts[verdict.code] += 1
        if day is not None and not verdict.healthy:
            self.short.append({"day": day, "ticker": ticker, "code": verdict.code, "ppm": verdict.ppm,
                               "share": verdict.share, "own_median_ppm": verdict.own_median_ppm})  # fmt: skip
        return verdict

    def count_unstated(self, n: int) -> None:
        """대조하지 않은 행(크레온 5분봉 — 원천 기준이 `volume_basis` 표에 없다) ``n`` 건을 ``BASIS_UNSTATED`` 로 센다."""
        self.counts["BASIS_UNSTATED"] += n

    def report(self) -> dict[str, Any]:
        """실행 보고의 ``daily_check`` 칸."""
        return {
            "rule": DAILY_CHECK_RULE,
            "floor_ppm": DAILY_FLOOR_PPM,
            "own_ratio": {
                "floor_ppm": OWN_RATIO_FLOOR_PPM,
                "sessions": OWN_RATIO_SESSIONS,
                "lookback": OWN_RATIO_LOOKBACK,
                "status": "[U]",
            },
            "counts": dict(sorted(self.counts.items())),
            "over_daily": self.over_daily,
            "short": self.short,
        }


def daily_check_of(lake_root: Path, market: str, targets: Sequence[str], history_days: Sequence[str],
                   known_at_ns: int) -> DailyCheck:  # fmt: skip
    """한 실행의 대조기(빌더가 부르는 하나의 입구 — 시험은 이것을 바꿔 끼운다)."""
    return DailyCheck(lake_root, market, targets, history_days, known_at_ns)


def unchecked_report(rows: int) -> dict[str, Any]:
    """대조하지 않은 실행(크레온 5분봉 — 원천 `creon_kr_5m` 의 기준이 `volume_basis` 표에 없어 판정 불가, 행은 이미
    접힌 봉으로 DEGRADED)의 ``daily_check`` 칸."""
    check = DailyCheck(Path("."), "KR", (), (), 0)
    check.count_unstated(rows)
    return check.report()
