"""W4-P1-3 — AAII 개인투자자 심리 설문(주간) 관측.  DAY_LEVEL · 가중 0 · **기본 OFF**.

## 무엇을 채우는가

시장 심리 축에서 이 저장소가 가진 것은 **변동성 가격**뿐이다 — VIX 수준(``night_market``)과
기간구조(``vix_term_structure``).  둘 다 옵션 시장이 매긴 값이라 "실제 사람들이 어디에 서 있나"는
묻지 않는다.  AAII 설문은 1987년부터 주간으로 개인투자자의 강세/중립/약세 비중을 직접 묻는
자기보고 시계열이고, ``bull - bear`` 스프레드는 역발상 지표 문헌에서 가장 오래 쓰인 축이다.

이 모듈은 그 값을 **관측만** 한다.  임계·역발상 판정을 코드에 박지 않는다 — 이 저장소에서 한 번도
측정된 적이 없는 축이고(``UNMEASURED_PRIOR``), z-score 도 아래 창 제약 때문에 표본이 얕다.
그래서 산출은 값·스프레드·창 길이·표본 수뿐이며 ``decision_weight = 0.0`` 이다.

## 소스·약관 (2026-09-05 실호출 — 두 번 다르게 나왔다.  둘 다 적는다)

  * 조사 회차(13:27 KST): ``GET https://www.aaii.com/robots.txt`` **200 · 2,760 B**.  원문에
    ``Disallow: /sentimentsurvey/articlethankyouhubspot`` 는 있으나 ``/sentimentsurvey/
    sent_results`` 는 **금지 목록 밖**이고, 전체 이력 파일 ``/files/surveys/sentiment.xls`` 는
    ``Disallow: /files/*`` 로 **차단**이다.  기본 UA 절에 ``Crawl-delay: 10`` 이 붙어 있다.
    같은 회차에 결과 페이지 본문 46,413 B 를 받았다(fixture
    ``tests/fixtures/aaii_sentiment_past_results_2026_09_05.html`` · 22주 · 최신 Sep 2).
  * 배선 회차(21:40 KST · 본 모듈 작성 시): 같은 ``robots.txt`` 가 **HTTP 403**(Imperva/Incapsula
    봇 차단 인터스티셜 · ``Request unsuccessful. Incapsula incident ID: ...``).  이용약관 페이지도
    같은 인터스티셜이라 **약관 원문을 한 번도 읽지 못했다**.
  * 판정: robots 를 읽을 수 없는 순간이 있고 약관을 확인하지 못했으므로 **회색지대 →
    기본 OFF(fail-closed)** 다(:data:`LICENSE_STATUS`).  브라우저 UA 위장·인터스티셜 우회는 하지
    않는다(그건 허락이 아니라 회피다).  owner 가 약관을 확인하면 켠다.

## 창 제약(계약에 명시)

전체 이력 ``.xls`` 는 robots 차단이라 쓰지 않는다.  결과 페이지가 주는 것은 **최근 22~23주**뿐이며
(fixture 실측 22행), z-score 는 그 창 안에서만 계산된다.  따라서 값에는 항상 ``window_weeks`` 와
``sample_size`` 가 붙고, 표본이 :data:`MIN_ZSCORE_WEEKS` 미만이면 z 는 ``None`` + 사유다.
"장기 평균 대비"라는 흔한 해석은 이 데이터로 **할 수 없다** — 그 사실을 값과 함께 낸다.

## 형식 계약 (fixture 실측)

한 표에 ``Reported Date / Bullish / Neutral / Bearish`` 4열.  날짜 칸은 ``"Sep 2"`` 처럼 **연도가
없다**.  그래서 파서는 ``reference_date``(호출자가 넘기는 관측 시점)를 받아 최신행부터 내려가며
월이 되감기면 연도를 1 줄인다.  ``today()`` 를 파서 안에서 부르지 않는다(재현 가능한 순수 함수).

세 비중의 합은 100 이어야 한다.  :data:`SUM_TOLERANCE_PCT` 를 넘게 어긋난 행은 값이 아니라
드리프트 신호이므로 버리고 사유를 센다(반올림 오차 흡수는 허용).

## PIT

``reported_date`` = 발행처가 밝힌 설문 보고일.  우리 조회 시각은 ``fetched_at_utc`` 로 따로 남고
둘을 섞지 않는다.  수집 실패 회차에 as-of 를 현재로 갱신하지 않는다.
"""
from __future__ import annotations

import hashlib
import logging
import re
import statistics
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime
from html.parser import HTMLParser
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import httpx

from stockbot.shared.paths import aaii_sentiment_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

log = logging.getLogger(__name__)

AAII_SENTIMENT_SCHEMA = "aaii_sentiment.v1"

PAST_RESULTS_URL = "https://www.aaii.com/sentimentsurvey/sent_results"
_HOST_ALLOWLIST = frozenset({"www.aaii.com"})
MAX_RESPONSE_BYTES = 2_000_000
#: robots 기본 UA 절의 ``Crawl-delay: 10`` 보다 훨씬 보수적인 재조회 간격.  주간 시계열이라
#: 하루 1회도 과하다 — 6시간을 하한으로 둔다.
MIN_REFETCH_INTERVAL_SEC = 21_600.0
#: z-score 최소 표본(주).  창 자체가 22~23주라 이보다 얕으면 분산 추정이 무의미하다.
MIN_ZSCORE_WEEKS = 12
#: 세 비중 합의 허용 오차(반올림 흡수).  넘으면 그 행은 버린다.
SUM_TOLERANCE_PCT = 1.5

SOURCE_NAME = "AAII Investor Sentiment Survey (weekly past results)"
SOURCE_ATTRIBUTION = "American Association of Individual Investors — Investor Sentiment Survey"
LICENSE_STATUS = "TOS_UNVERIFIED_BOT_WALL"
LICENSE_NOTE = (
    "AAII 이용약관 원문을 확인하지 못했다(약관·robots 페이지가 Imperva 봇 인터스티셜로 403 을 "
    "반환한 회차가 있다). 전체 이력 파일 /files/surveys/sentiment.xls 는 robots Disallow: "
    "/files/* 로 차단이라 쓰지 않는다. UA 위장·인터스티셜 우회는 하지 않으므로 수집은 owner 가 "
    "약관을 확인하기 전까지 기본 OFF 다."
)
#: 소비자가 참조하는 env 키 이름(이 모듈은 env 를 직접 읽지 않는다).
AAII_SENTIMENT_ENABLED_ENV = "AAII_SENTIMENT_ENABLED"

WINDOW_NOTE = (
    "결과 페이지가 주는 최근 창(약 22~23주)만 관측한다. 전체 이력 파일은 robots 차단이라 "
    "'장기 평균 대비' 해석은 이 데이터로 할 수 없다."
)

_MONTHS = {
    "jan": 1, "feb": 2, "mar": 3, "apr": 4, "may": 5, "jun": 6,
    "jul": 7, "aug": 8, "sep": 9, "oct": 10, "nov": 11, "dec": 12,
}
_DATE_RE = re.compile(r"^([A-Za-z]{3})[a-z]*\.?\s+(\d{1,2})$")
_PCT_RE = re.compile(r"^(-?\d+(?:\.\d+)?)\s*%?$")


@dataclass(frozen=True)
class AaiiWeek:
    """설문 1주.  비중은 퍼센트 값 그대로(39.7 = 39.7%)."""

    reported_date: str
    bullish_pct: float
    neutral_pct: float
    bearish_pct: float

    @property
    def bull_bear_spread(self) -> float:
        return round(self.bullish_pct - self.bearish_pct, 4)


@dataclass(frozen=True)
class AaiiSentimentConfig:
    """수집 파라미터.  ``fetch_text`` 미주입 시 기본 HTTPS GET."""

    fetch_text: Callable[[str], str] | None = None
    timeout_sec: float = 30.0
    max_response_bytes: int = MAX_RESPONSE_BYTES


# ── HTML 표 판독(순수) ────────────────────────────────────────────────────────────


class _TableParser(HTMLParser):
    """표 셀 텍스트만 행 단위로 모은다(속성·스타일 무시 — 발행처가 인라인 스타일을 자주 바꾼다)."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.rows: list[list[str]] = []
        self._row: list[str] | None = None
        self._cell: list[str] | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "tr":
            self._row = []
        elif tag in ("td", "th") and self._row is not None:
            self._cell = []

    def handle_endtag(self, tag: str) -> None:
        if tag in ("td", "th") and self._cell is not None and self._row is not None:
            self._row.append(" ".join("".join(self._cell).split()))
            self._cell = None
        elif tag == "tr" and self._row is not None:
            if any(cell for cell in self._row):
                self.rows.append(self._row)
            self._row = None

    def handle_data(self, data: str) -> None:
        if self._cell is not None:
            self._cell.append(data)


def _pct(value: str) -> float | None:
    match = _PCT_RE.match((value or "").strip())
    if match is None:
        return None
    try:
        return float(match.group(1))
    except ValueError:
        return None


def _month_day(value: str) -> tuple[int, int] | None:
    match = _DATE_RE.match((value or "").strip())
    if match is None:
        return None
    month = _MONTHS.get(match.group(1).lower())
    if month is None:
        return None
    return month, int(match.group(2))


def parse_aaii_past_results(
    html: str, *, reference_date: date
) -> tuple[list[AaiiWeek], dict[str, Any]]:
    """결과 페이지 → ``(주간 행[최신 우선], 통계)``.

    표의 날짜에 연도가 없으므로 ``reference_date`` 에서 시작해 **내려가며** 연도를 되감는다
    (월이 이전 행보다 커지면 한 해 전이다).  최신행이 참조일보다 미래면(연말 경계) 그 행부터
    한 해 전으로 본다 — 미래 날짜를 만들지 않는다.
    """
    parser = _TableParser()
    parser.feed(html or "")
    stats: dict[str, Any] = {"table_rows": len(parser.rows), "dropped_counts": {}}

    def drop(reason: str) -> None:
        counts = stats["dropped_counts"]
        counts[reason] = int(counts.get(reason, 0)) + 1

    weeks: list[AaiiWeek] = []
    year = reference_date.year
    previous: date | None = None
    for cells in parser.rows:
        if len(cells) < 4:
            drop("SHORT_ROW")
            continue
        md = _month_day(cells[0])
        if md is None:
            drop("NO_DATE")  # 머리글 행 포함 — 표 구조 변화가 이 카운트로 드러난다
            continue
        bull, neutral, bear = (_pct(cells[1]), _pct(cells[2]), _pct(cells[3]))
        if bull is None or neutral is None or bear is None:
            drop("NON_NUMERIC_PCT")
            continue
        if abs(bull + neutral + bear - 100.0) > SUM_TOLERANCE_PCT:
            drop("SUM_NOT_100")
            continue
        month, day = md
        while True:
            try:
                reported = date(year, month, day)
            except ValueError:
                drop("INVALID_DATE")
                reported = None
                break
            if previous is None and reported > reference_date:
                year -= 1
                continue
            if previous is not None and reported > previous:
                year -= 1
                continue
            break
        if reported is None:
            continue
        previous = reported
        weeks.append(AaiiWeek(
            reported_date=reported.isoformat(),
            bullish_pct=bull,
            neutral_pct=neutral,
            bearish_pct=bear,
        ))
    stats["week_count"] = len(weeks)
    return weeks, stats


def derive_sentiment(
    weeks: Sequence[AaiiWeek], *, fetched_at_utc: str
) -> dict[str, Any]:
    """주간 행 → 관측 payload.  임계·판정 없음 — 값·창 길이·표본 수만 낸다."""
    if not weeks:
        return {
            "schema": AAII_SENTIMENT_SCHEMA,
            "status": "UNAVAILABLE",
            "source": SOURCE_NAME,
            "attribution": SOURCE_ATTRIBUTION,
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
            "as_of": None,
            "fetched_at_utc": fetched_at_utc,
            "latest": None,
            "window_weeks": 0,
            "sample_size": 0,
            "spread_zscore": None,
            "window_note": WINDOW_NOTE,
            "blank_reason": "결과 표에서 유효한 주간 행을 얻지 못했다.",
            "weeks": [],
        }
    ordered = sorted(weeks, key=lambda w: w.reported_date, reverse=True)
    latest = ordered[0]
    spreads = [w.bull_bear_spread for w in ordered]
    zscore: float | None = None
    z_reason: str | None = None
    if len(spreads) < MIN_ZSCORE_WEEKS:
        z_reason = (
            f"표본 {len(spreads)}주 < 최소 {MIN_ZSCORE_WEEKS}주 — z-score 를 내지 않는다."
        )
    else:
        stdev = statistics.pstdev(spreads)
        if stdev <= 0:
            z_reason = "창 안 스프레드 분산이 0 이다 — z-score 를 정의할 수 없다."
        else:
            zscore = round((latest.bull_bear_spread - statistics.fmean(spreads)) / stdev, 4)
    return {
        "schema": AAII_SENTIMENT_SCHEMA,
        "status": "OK",
        "source": SOURCE_NAME,
        "attribution": SOURCE_ATTRIBUTION,
        "analysis_unit": "DAY_LEVEL",
        "decision_weight": 0.0,
        "as_of": latest.reported_date,
        "fetched_at_utc": fetched_at_utc,
        "latest": {
            "reported_date": latest.reported_date,
            "bullish_pct": latest.bullish_pct,
            "neutral_pct": latest.neutral_pct,
            "bearish_pct": latest.bearish_pct,
            "bull_bear_spread": latest.bull_bear_spread,
        },
        "window_weeks": len(ordered),
        "sample_size": len(spreads),
        "spread_mean": round(statistics.fmean(spreads), 4),
        "spread_zscore": zscore,
        "zscore_blank_reason": z_reason,
        "window_note": WINDOW_NOTE,
        "blank_reason": None,
        "weeks": [
            {
                "reported_date": w.reported_date,
                "bullish_pct": w.bullish_pct,
                "neutral_pct": w.neutral_pct,
                "bearish_pct": w.bearish_pct,
                "bull_bear_spread": w.bull_bear_spread,
            }
            for w in ordered
        ],
    }


# ── 수집(네트워크 경계) ──────────────────────────────────────────────────────────


def _check_url(url: str) -> None:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("aaii sentiment URL is not allowlisted")


def _default_fetch_text(config: AaiiSentimentConfig, url: str) -> str:
    _check_url(url)
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        response.raise_for_status()
        body = response.content
    if len(body) > config.max_response_bytes:
        raise ValueError("aaii sentiment response exceeds size cap")
    return body.decode("utf-8", errors="replace")


def collect_aaii_sentiment(
    now: datetime, config: AaiiSentimentConfig | None = None,
) -> tuple[list[AaiiWeek], dict[str, Any]]:
    """결과 페이지 1콜 → ``(주간 행, receipt)``.  실패는 receipt 사유로 남고 예외로 새지 않는다."""
    cfg = config or AaiiSentimentConfig()
    fetch = cfg.fetch_text or (lambda url: _default_fetch_text(cfg, url))
    captured_at = _zulu(now)
    try:
        html = fetch(PAST_RESULTS_URL)
        if not isinstance(html, str):
            raise TypeError("aaii response must be text")
        if len(html.encode()) > cfg.max_response_bytes:
            raise ValueError("aaii sentiment response exceeds size cap")
        weeks, stats = parse_aaii_past_results(
            html, reference_date=now.astimezone(UTC).date()
        )
        receipt: dict[str, Any] = {
            "source": SOURCE_NAME,
            "captured_at_utc": captured_at,
            "status": "OK" if weeks else "PARSED_NONE",
            "week_count": len(weeks),
            "raw_sha256": hashlib.sha256(html.encode()).hexdigest(),
            "parse_stats": stats,
            "source_url": PAST_RESULTS_URL,
        }
        if not weeks:
            receipt["reason"] = "NO_PARSABLE_SURVEY_ROW"
        return weeks, receipt
    except Exception as exc:
        return [], {
            "source": SOURCE_NAME,
            "captured_at_utc": captured_at,
            "status": "ERROR",
            "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
            "error_type": type(exc).__name__,
            "week_count": 0,
            "source_url": PAST_RESULTS_URL,
        }


# ── 캐시 갱신(워커 슬롯 진입점) ────────────────────────────────────────────────────


def _zulu(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _parse_iso(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        moment = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    return moment if moment.tzinfo else moment.replace(tzinfo=UTC)


def _read_state(path: Path) -> dict[str, Any] | None:
    """``None`` = 부재 또는 판독 실패.  손상은 조용히 빈 관측으로 강등하지 않고 경고를 남긴다."""
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return None
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        log.warning("aaii_sentiment: 관측 판독 실패 — 부재로 취급한다")
        return None
    return raw


def refresh_aaii_sentiment(
    observe_dir: str | Path | None = None,
    *,
    now: datetime | None = None,
    enabled: bool = False,
    config: AaiiSentimentConfig | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """주간 심리 관측 갱신.  **기본 OFF**(약관 미확인 fail-closed) · **절대 raise 하지 않는다**.

    콜 예산 = :data:`MIN_REFETCH_INTERVAL_SEC` 간격 안에서는 0 콜(``force`` 제외).  실패 회차는
    직전 관측을 사유와 함께 그대로 두고 as-of 를 현재로 갱신하지 않는다.
    """
    moment = now or datetime.now(UTC)
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    path = aaii_sentiment_path(observe_dir)
    try:
        if not enabled:
            return {
                "status": "DISABLED_BY_LICENSE",
                "week_count": 0,
                "reason": LICENSE_STATUS,
                "blank_reason": LICENSE_NOTE,
            }
        cached = _read_state(path)
        last_attempt = _parse_iso((cached or {}).get("last_attempt_at_utc"))
        if (
            not force
            and cached is not None
            and last_attempt is not None
            and (moment - last_attempt).total_seconds() < MIN_REFETCH_INTERVAL_SEC
        ):
            return {
                "status": str(cached.get("status") or "OK"),
                "week_count": len(cached.get("weeks") or []),
                "cached": True,
                "reason": (
                    f"최소 재조회 간격 {int(MIN_REFETCH_INTERVAL_SEC)}s 미경과 — 마지막 관측 유지."
                ),
                "last_success_at": str(cached.get("fetched_at_utc") or ""),
            }

        weeks, receipt = collect_aaii_sentiment(moment, config)
        if not weeks:
            if cached is not None and cached.get("weeks"):
                payload = {
                    **cached,
                    "last_attempt_at_utc": _zulu(moment),
                    "error": (
                        f"수집 실패({receipt.get('error_type') or receipt.get('reason')}) — "
                        "마지막 관측을 유지한다."
                    ),
                    "receipts": [receipt],
                }
                write_json(path, payload)
                return {
                    "status": "PARTIAL",
                    "week_count": len(cached.get("weeks") or []),
                    "kept_cache": True,
                    "blank_reason": str(payload["error"]),
                }
            payload = derive_sentiment([], fetched_at_utc=_zulu(moment))
            payload.update({
                "license": {"status": LICENSE_STATUS, "note": LICENSE_NOTE},
                "last_attempt_at_utc": _zulu(moment),
                "receipts": [receipt],
                "error": f"첫 수집 실패({receipt.get('error_type') or receipt.get('reason')}).",
            })
            write_json(path, payload)
            return {
                "status": "UNAVAILABLE_NO_SURVEY_ROW",
                "week_count": 0,
                "blank_reason": str(payload["error"]),
            }

        payload = derive_sentiment(weeks, fetched_at_utc=_zulu(moment))
        payload.update({
            "license": {"status": LICENSE_STATUS, "note": LICENSE_NOTE},
            "last_attempt_at_utc": _zulu(moment),
            "receipts": [receipt],
            "error": None,
        })
        write_json(path, payload)
        return {
            "status": "OK",
            "week_count": len(weeks),
            "as_of": payload["as_of"],
            "spread_zscore": payload["spread_zscore"],
            "last_success_at": payload["fetched_at_utc"],
        }
    except Exception as exc:  # 워커 무중단 계약 — 전파 금지
        log.warning("aaii_sentiment refresh 실패(fail-soft): %r", exc)
        return {
            "status": "ERROR",
            "week_count": 0,
            "error_type": type(exc).__name__,
            "blank_reason": "AAII 심리 설문 갱신 실패",
        }


# ── 판독기(소비자) ──────────────────────────────────────────────────────────────


def load_aaii_sentiment(observe_dir: str | Path | None = None) -> dict[str, Any] | None:
    """durable 관측 판독(부재·손상 = None — 호출자가 사유를 붙인다)."""
    return _read_state(aaii_sentiment_path(observe_dir))


#: 주간 시계열이라 8일이면 최소 한 회차를 놓친 것이다.
FACTS_STALE_AFTER_DAYS = 8.0


def project_for_facts(
    payload: Mapping[str, Any] | None, *, now: datetime | None = None,
) -> dict[str, Any]:
    """관측 → 사실 시트 소축.  부재·결손·낡음을 **사유 문자열**로 낸다(조용한 0 금지).

    키 순서가 계약이다 — 사실 시트의 조임 사다리는 앞에서부터 ``max_fields`` 개만 남기므로 상태·
    사유·핵심 수치가 앞이고 메타가 뒤다(``vix_term_structure.project_for_facts`` 와 동형).
    """
    if not isinstance(payload, Mapping) or not payload:
        return {
            "status": "UNAVAILABLE",
            "blank_reason": (
                "AAII 심리 관측 파일이 없다(수집 슬롯 미가동 또는 약관 미확인으로 OFF)."
            ),
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
        }
    latest = payload.get("latest")
    latest = latest if isinstance(latest, Mapping) else {}
    moment = now or datetime.now(UTC)
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    as_of = payload.get("as_of")
    age_days: float | None = None
    try:
        if as_of:
            age_days = (moment.astimezone(UTC).date() - date.fromisoformat(str(as_of))).days
    except ValueError:
        age_days = None
    stale = age_days is not None and age_days > FACTS_STALE_AFTER_DAYS
    return {
        "status": "STALE" if stale else payload.get("status"),
        "blank_reason": (
            f"최신 설문이 {age_days}일 전이다(기준 {int(FACTS_STALE_AFTER_DAYS)}일) — "
            "현재 심리로 읽지 말 것."
            if stale else payload.get("blank_reason")
        ),
        "bull_bear_spread": latest.get("bull_bear_spread"),
        "spread_zscore": payload.get("spread_zscore"),
        "as_of": as_of,
        "bullish_pct": latest.get("bullish_pct"),
        "bearish_pct": latest.get("bearish_pct"),
        "sample_size": payload.get("sample_size"),
        "window_note": payload.get("window_note") or WINDOW_NOTE,
        "note": (
            "시장 전체 축(DAY_LEVEL)이며 종목별 신호가 아니다. 역발상 임계는 이 저장소에서 "
            "측정된 적이 없다(UNMEASURED_PRIOR). 가중 0 — 진입·사이징에 쓰지 않는다."
        ),
        "analysis_unit": "DAY_LEVEL",
        "decision_weight": 0.0,
    }


__all__ = [
    "AAII_SENTIMENT_ENABLED_ENV",
    "AAII_SENTIMENT_SCHEMA",
    "FACTS_STALE_AFTER_DAYS",
    "LICENSE_NOTE",
    "LICENSE_STATUS",
    "MAX_RESPONSE_BYTES",
    "MIN_REFETCH_INTERVAL_SEC",
    "MIN_ZSCORE_WEEKS",
    "PAST_RESULTS_URL",
    "SOURCE_ATTRIBUTION",
    "SOURCE_NAME",
    "SUM_TOLERANCE_PCT",
    "WINDOW_NOTE",
    "AaiiSentimentConfig",
    "AaiiWeek",
    "collect_aaii_sentiment",
    "derive_sentiment",
    "load_aaii_sentiment",
    "parse_aaii_past_results",
    "project_for_facts",
    "refresh_aaii_sentiment",
]
