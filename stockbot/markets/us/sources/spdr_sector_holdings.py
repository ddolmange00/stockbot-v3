"""W4-P1-2 — SPDR Select Sector ETF 일간 보유종목(관측 전용 섹터 소속 2차 소스).

## 무엇을 재는가 · 왜 관측 전용인가

미장 섹터 소속·시총의 현행 SSOT 는 ``us_trade/observe/providers/us_sector_provider.py`` 의
NASDAQ 스크리너 1콜이다(섹터 RS·섹터 캡의 입력).  그 소스는 **문서화되지 않은 엔드포인트**이고
``api.nasdaq.com/robots.txt`` 가 ``Disallow: /`` 라는 조사 지적(W4 §2 ⚠️)이 열려 있다.  SPDR
Select Sector ETF 의 일간 보유종목 공시는 그와 **독립적인** 소속 관측치다 — 발행사가 매일 내는
구성종목·비중·주식수이며, 지수 편입/제외가 그날 반영된다.

다만 이 모듈은 소속 판정을 **교체하지 않는다**.  두 소스는 분류 체계가 다르고(NASDAQ 12섹터 vs
Select Sector 11펀드 = S&P 500 한정), 산출은 ①보유종목 관측 원장 ②:func:`compare_with_sector_map`
의 **불일치 계량**뿐이며 섹터 RS·섹터 캡 배선은 건드리지 않는다(``decision_weight = 0.0``).

**잣대 결정(owner 2026-09-06 — "US섹터는 나스닥 기준으로 가야하나?")**: 섹터 소속의 SSOT 는
**NASDAQ 스크리너를 유지**한다.  이유는 커버리지다 — 스크리너는 전 상장 보통주를 덮고 현행 섹터
RS·섹터 캡·스크린이 그 라벨 위에 서 있는 반면, Select Sector 11펀드는 **S&P 500 구성종목만**
덮어서 이 저장소가 실제로 거래하는 유니버스(스몰캡 이상 전부)의 상당 부분에 소속을 주지 못한다.
따라서 SPDR 은 **교차검증 전용**이다 — S&P 500 교집합에서 두 소스가 같은 묶음을 만드는지 재고,
불일치는 리포트로만 남긴다(소속을 갈아끼우지 않는다).  이 결정으로 교체 옵션은 닫혔고, 다시 열려면
SPDR 이 아니라 **전 상장을 덮는 다른 정본**이 나타나야 한다.

불일치 계량은 **손으로 만든 분류 대응표를 쓰지 않는다**(그 표 자체가 날조가 된다).  각 펀드의
보유종목이 NASDAQ 라벨로 어디에 모이는지 **최빈 라벨(modal)** 을 데이터에서 뽑고, 그 최빈에서
벗어난 보유종목 수를 센다.  즉 "두 소스가 같은 묶음을 만드는가"만 묻는다.

## 소스·약관 (2026-09-05 실호출·원문)

  * ``GET https://www.ssga.com/robots.txt`` 200 · 2,886 B — 금지 목록에 ``/library-content/assets/
    pdf/documents`` 는 있으나 보유종목 경로는 **없다**.  실제 파일은
    ``https://www.ssga.com/us/en/intermediary/library-content/products/fund-data/etfs/us/
    holdings-daily-us-en-xlk.xlsx`` → **301** → ``https://www.ssga.com/library-content/products/
    fund-data/etfs/us/holdings-daily-us-en-xlk.xlsx`` **200 · 22,902 B · OOXML**(fixture
    ``tests/fixtures/spdr_holdings_xlk_2026_09_03.xlsx``).  두 경로 모두 금지 목록 밖이다.
  * 발행처 이용약관 원문은 **읽지 못했다** — ssga 의 법무 문서 경로(``/doc/Legal``·
    ``/disclaimers/``)가 robots 금지 목록에 있어 자동 조회 자체가 배제 대상이다(우회하지 않는다).
    파일 안에 실린 발행처 문구는 이용 허락이 아니라 투자 유의사항이다: "Portfolio holdings,
    allocations and weightings are as of the date indicated, are subject to change and should not
    be considered a recommendation to buy individual securities." / "(c) 2026 State Street
    Corporation - All Rights Reserved."
  * 그래서 판정은 **회색지대 → 기본 OFF(fail-closed)** 다(:data:`LICENSE_STATUS`).  robots 는
    허용하지만 저작권 유보 문구가 있고 약관을 확인하지 못했으므로, owner 가 확인하기 전에는
    반복 수집을 하지 않는다.  켜진 뒤에도 모든 산출에 :data:`SOURCE_ATTRIBUTION` 이 따라간다.

## 형식 계약 (fixture 실측)

시트 1장, 병합 없음.  ``A1='Fund Name:'`` / ``A2='Ticker Symbol:'`` / ``A3='Holdings:'`` +
``B3='As of 03-Sep-2026'`` · 5행이 컬럼 헤더(``Name/Ticker/Identifier/SEDOL/Weight/Sector/
Shares Held/Local Currency``) · 6행부터 보유종목(XLK 실측 169행).  ``Sector`` 칸은 **``-``**
(섹터 ETF 라 펀드 자체가 섹터다) — 그래서 소속의 근거는 컬럼이 아니라 **펀드 정체성**이다.

xlsx 판독은 ``openpyxl`` 없이 표준 라이브러리(``zipfile`` + ``xml.etree``)로 한다 —
``trade/observe/providers/kr_macro_calendar.parse_annual_plan`` 과 같은 규약이며, 이 저장소의
``.venv`` 에 openpyxl 이 없다(의존성 추가는 별도 승인 사안).

## PIT

행의 as-of 는 **파일이 스스로 밝힌 날짜**(``As of ...``)이고, 우리 조회 시각은
``fetched_at_utc`` 로 따로 남는다.  두 값을 섞지 않는다 — 발행사 공시일이 곧 관측가능일이며,
수집 실패 회차에 as-of 를 현재로 갱신하지 않는다.
"""
from __future__ import annotations

import hashlib
import logging
import re
import xml.etree.ElementTree as ET
import zipfile
from collections import Counter
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, date, datetime
from io import BytesIO
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import httpx

from stockbot.shared.paths import us_sector_etf_holdings_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

log = logging.getLogger(__name__)

US_SECTOR_ETF_HOLDINGS_SCHEMA = "us_sector_etf_holdings.v1"

HOLDINGS_URL_TEMPLATE = (
    "https://www.ssga.com/us/en/intermediary/library-content/products/fund-data/etfs/us/"
    "holdings-daily-us-en-{ticker}.xlsx"
)
_HOST_ALLOWLIST = frozenset({"www.ssga.com"})
MAX_RESPONSE_BYTES = 8_000_000

#: Select Sector SPDR 11종.  **실호출로 확인한 것은 XLK 하나**이고(위 약관 절) 나머지 10종은 같은
#: URL 템플릿 가정이다 — 가정이 틀리면 그 펀드의 receipt 가 ERROR 로 드러난다(조용한 누락 없음).
SECTOR_ETF_TICKERS: tuple[str, ...] = (
    "XLB", "XLC", "XLE", "XLF", "XLI", "XLK", "XLP", "XLRE", "XLU", "XLV", "XLY",
)

SOURCE_NAME = "SPDR Select Sector ETF daily holdings (ssga.com)"
SOURCE_ATTRIBUTION = "State Street Investment Management — SPDR fund daily holdings"
LICENSE_STATUS = "PUBLISHER_TERMS_UNVERIFIED"
LICENSE_NOTE = (
    "ssga robots 는 보유종목 경로를 금지하지 않으나 발행처 이용약관 원문을 확인하지 못했다"
    "(법무 문서 경로가 robots 금지 목록이라 자동 조회 대상이 아니다). 파일에 '(c) 2026 State "
    "Street Corporation - All Rights Reserved' 저작권 유보가 있으므로 반복 수집은 owner 가 "
    "약관을 확인하기 전까지 기본 OFF 다."
)
#: 소비자가 참조하는 env 키 이름(이 모듈은 env 를 직접 읽지 않는다 — kr_macro_calendar 동형).
SPDR_HOLDINGS_ENABLED_ENV = "SPDR_SECTOR_HOLDINGS_ENABLED"

_NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
_CELL_REF_RE = re.compile(r"([A-Z]+)(\d+)")
_AS_OF_RE = re.compile(r"As\s+of\s+(\d{1,2})-([A-Za-z]{3})-(\d{4})", re.I)
_MONTHS = {
    "jan": 1, "feb": 2, "mar": 3, "apr": 4, "may": 5, "jun": 6,
    "jul": 7, "aug": 8, "sep": 9, "oct": 10, "nov": 11, "dec": 12,
}


class SpdrHoldingsParseError(ValueError):
    """보유종목 파일이 계약 형상을 벗어났다(스키마 드리프트 — fail-loud, 호출자 fail-soft)."""


@dataclass(frozen=True)
class SpdrHolding:
    """한 보유종목.  ``weight_pct`` 는 퍼센트 값 그대로(14.904975 = 14.9%)."""

    symbol: str
    name: str
    weight_pct: float | None
    shares_held: float | None
    identifier: str
    currency: str


@dataclass(frozen=True)
class SpdrFundHoldings:
    """한 펀드의 공시 1회분."""

    fund_ticker: str
    fund_name: str
    as_of: str
    holdings: tuple[SpdrHolding, ...]


@dataclass(frozen=True)
class SpdrHoldingsConfig:
    """수집 파라미터.  ``fetch_bytes`` 미주입 시 기본 HTTPS GET(리다이렉트 1회 추종)."""

    tickers: tuple[str, ...] = SECTOR_ETF_TICKERS
    fetch_bytes: Callable[[str], bytes] | None = None
    timeout_sec: float = 30.0
    max_response_bytes: int = MAX_RESPONSE_BYTES


# ── xlsx 판독(순수) ───────────────────────────────────────────────────────────────


def _shared_strings(archive: zipfile.ZipFile) -> list[str]:
    try:
        raw = archive.read("xl/sharedStrings.xml")
    except KeyError:
        return []
    root = ET.fromstring(raw)
    return [
        "".join(node.text or "" for node in item.iter(f"{_NS}t"))
        for item in root.findall(f"{_NS}si")
    ]


def _sheet_rows(archive: zipfile.ZipFile, strings: Sequence[str]) -> list[dict[str, str]]:
    names = [n for n in archive.namelist() if n.startswith("xl/worksheets/sheet")]
    if not names:
        raise SpdrHoldingsParseError("holdings xlsx has no worksheet")
    root = ET.fromstring(archive.read(sorted(names)[0]))
    rows: list[dict[str, str]] = []
    for row_node in root.iter(f"{_NS}row"):
        cells: dict[str, str] = {}
        for cell in row_node.findall(f"{_NS}c"):
            match = _CELL_REF_RE.match(cell.get("r") or "")
            if match is None:
                continue
            column = match.group(1)
            kind = cell.get("t")
            value_node = cell.find(f"{_NS}v")
            inline = cell.find(f"{_NS}is")
            if kind == "s" and value_node is not None:
                try:
                    text = strings[int(value_node.text or "-1")]
                except (ValueError, IndexError):
                    text = ""
            elif inline is not None:
                text = "".join(node.text or "" for node in inline.iter(f"{_NS}t"))
            elif value_node is not None:
                text = value_node.text or ""
            else:
                text = ""
            cells[column] = text.strip()
        if any(cells.values()):
            rows.append(cells)
    return rows


def _as_of(value: str) -> str | None:
    match = _AS_OF_RE.search(value or "")
    if match is None:
        return None
    month = _MONTHS.get(match.group(2).lower())
    if month is None:
        return None
    try:
        return date(int(match.group(3)), month, int(match.group(1))).isoformat()
    except ValueError:
        return None


def _float_or_none(value: str) -> float | None:
    text = (value or "").strip().replace(",", "").replace("%", "")
    if not text or text == "-":
        return None
    try:
        parsed = float(text)
    except ValueError:
        return None
    return parsed


def normalize_symbol(symbol: object) -> str:
    """SPDR 티커 → ``us_sector_provider`` 조인 형(점 표기).

    ``us_sector_provider._normalize_symbol`` 과 **같은 규칙**이다(``/``→``.``) — 두 소스를 비교하는
    것이 이 모듈의 목적이므로 조인 키가 다르면 비교 자체가 성립하지 않는다.  (반대로
    ``us_edgar_fts`` 는 SEC 표기인 대시 형을 쓴다 — 조인 상대가 다르기 때문이다.)
    """
    return str(symbol or "").strip().upper().replace("/", ".")


def parse_holdings_xlsx(content: bytes) -> tuple[SpdrFundHoldings, dict[str, Any]]:
    """SPDR 보유종목 xlsx → ``(펀드 공시, 통계)``.  머리글 결손은 :class:`SpdrHoldingsParseError`."""
    try:
        archive = zipfile.ZipFile(BytesIO(content))
    except zipfile.BadZipFile as exc:
        raise SpdrHoldingsParseError(f"holdings file is not a valid xlsx: {exc}") from exc
    with archive:
        rows = _sheet_rows(archive, _shared_strings(archive))

    fund_name = ""
    fund_ticker = ""
    as_of: str | None = None
    header_index: int | None = None
    for index, cells in enumerate(rows):
        label = (cells.get("A") or "").rstrip(":").strip().lower()
        if label == "fund name":
            fund_name = cells.get("B") or ""
        elif label == "ticker symbol":
            fund_ticker = normalize_symbol(cells.get("B"))
        elif label == "holdings":
            as_of = _as_of(cells.get("B") or "")
        elif label == "name" and (cells.get("B") or "").strip().lower() == "ticker":
            header_index = index
            break
    if header_index is None:
        raise SpdrHoldingsParseError("holdings sheet has no 'Name'/'Ticker' header row")
    if not fund_ticker:
        raise SpdrHoldingsParseError("holdings sheet has no fund ticker")
    if as_of is None:
        raise SpdrHoldingsParseError("holdings sheet has no parsable 'As of' date")

    stats: dict[str, Any] = {"data_rows": 0, "dropped_counts": {}}

    def drop(reason: str) -> None:
        counts = stats["dropped_counts"]
        counts[reason] = int(counts.get(reason, 0)) + 1

    holdings: list[SpdrHolding] = []
    seen: set[str] = set()
    for cells in rows[header_index + 1:]:
        stats["data_rows"] += 1
        symbol = normalize_symbol(cells.get("B"))
        name = (cells.get("A") or "").strip()
        if not symbol or symbol == "-":
            # 현금·미결제 항목은 티커가 없다.  종목이 아니므로 소속 관측에서 제외한다.
            drop("NO_TICKER")
            continue
        if symbol in seen:
            drop("DUPLICATE_TICKER")
            continue
        seen.add(symbol)
        holdings.append(SpdrHolding(
            symbol=symbol,
            name=name,
            weight_pct=_float_or_none(cells.get("E") or ""),
            shares_held=_float_or_none(cells.get("G") or ""),
            identifier=(cells.get("C") or "").strip(),
            currency=(cells.get("H") or "").strip(),
        ))
    stats["holding_count"] = len(holdings)
    return (
        SpdrFundHoldings(
            fund_ticker=fund_ticker,
            fund_name=fund_name.strip(),
            as_of=as_of,
            holdings=tuple(holdings),
        ),
        stats,
    )


# ── 불일치 계량(순수 · 대응표 없음) ─────────────────────────────────────────────────


def compare_with_sector_map(
    funds: Sequence[SpdrFundHoldings],
    sector_by_symbol: Mapping[str, str],
) -> dict[str, Any]:
    """두 소스가 **같은 묶음을 만드는가**를 손수 만든 대응표 없이 계량한다.

    각 펀드의 보유종목이 NASDAQ 라벨로 어디에 모이는지 최빈값을 데이터에서 뽑고, 그 최빈에서
    벗어난 수(``disagree``)와 라벨 자체가 없는 수(``unlabeled``)를 센다.  ``multi_fund_symbols``
    는 두 개 이상 섹터 ETF 에 동시에 든 종목이다(Select Sector 계열은 서로소가 설계이므로 0 이
    기대값이며, 0 이 아니면 그 자체가 관측 대상이다).
    """
    membership: dict[str, list[str]] = {}
    per_fund: list[dict[str, Any]] = []
    for fund in funds:
        labels = Counter()
        unlabeled = 0
        for holding in fund.holdings:
            membership.setdefault(holding.symbol, []).append(fund.fund_ticker)
            label = str(sector_by_symbol.get(holding.symbol) or "").strip()
            if label:
                labels[label] += 1
            else:
                unlabeled += 1
        modal, modal_count = (labels.most_common(1) or [(None, 0)])[0]
        labeled = sum(labels.values())
        per_fund.append({
            "fund_ticker": fund.fund_ticker,
            "fund_name": fund.fund_name,
            "as_of": fund.as_of,
            "holdings": len(fund.holdings),
            "labeled": labeled,
            "unlabeled": unlabeled,
            "modal_sector": modal,
            "modal_count": modal_count,
            "disagree": labeled - modal_count,
            "label_counts": dict(labels.most_common()),
        })
    multi = sorted(sym for sym, funds_in in membership.items() if len(funds_in) > 1)
    return {
        "per_fund": per_fund,
        "fund_count": len(funds),
        "symbol_count": len(membership),
        "labeled_total": sum(row["labeled"] for row in per_fund),
        "unlabeled_total": sum(row["unlabeled"] for row in per_fund),
        "disagree_total": sum(row["disagree"] for row in per_fund),
        "multi_fund_symbols": multi,
        "basis": (
            "NASDAQ 라벨의 펀드별 최빈값 대비 이탈 수. 손수 만든 분류 대응표를 쓰지 않는다."
        ),
    }


# ── 수집(네트워크 경계) ──────────────────────────────────────────────────────────


def _check_url(url: str) -> None:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("spdr holdings URL is not allowlisted")


def _default_fetch_bytes(config: SpdrHoldingsConfig, url: str) -> bytes:
    _check_url(url)
    # 실측: 원 경로는 301 → 같은 호스트의 정규 경로로 간다.  호스트 허용목록 안에서만 추종한다.
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        if response.status_code in (301, 302, 307, 308):
            location = str(response.headers.get("location") or "")
            _check_url(location)
            response = client.get(
                location, headers={"User-Agent": "stockbot-v3 desk research"}
            )
        response.raise_for_status()
        body = response.content
    if len(body) > config.max_response_bytes:
        raise ValueError("spdr holdings response exceeds size cap")
    return body


def collect_spdr_holdings(
    config: SpdrHoldingsConfig | None = None,
) -> tuple[list[SpdrFundHoldings], list[dict[str, Any]]]:
    """펀드별 1콜 → ``(공시 목록, receipt 목록)``.  한 펀드의 실패가 나머지를 죽이지 않는다."""
    cfg = config or SpdrHoldingsConfig()
    fetch = cfg.fetch_bytes or (lambda url: _default_fetch_bytes(cfg, url))
    funds: list[SpdrFundHoldings] = []
    receipts: list[dict[str, Any]] = []
    for ticker in cfg.tickers:
        url = HOLDINGS_URL_TEMPLATE.format(ticker=ticker.lower())
        try:
            content = fetch(url)
            if not isinstance(content, bytes | bytearray):
                raise TypeError("holdings response must be bytes")
            body = bytes(content)
            if len(body) > cfg.max_response_bytes:
                raise ValueError("spdr holdings response exceeds size cap")
            fund, stats = parse_holdings_xlsx(body)
            funds.append(fund)
            receipts.append({
                "source": SOURCE_NAME,
                "fund_ticker": ticker,
                "status": "OK" if fund.holdings else "PARSED_NONE",
                "as_of": fund.as_of,
                "holding_count": len(fund.holdings),
                "raw_sha256": hashlib.sha256(body).hexdigest(),
                "parse_stats": stats,
                "source_url": url,
            })
        except Exception as exc:
            receipts.append({
                "source": SOURCE_NAME,
                "fund_ticker": ticker,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "holding_count": 0,
                "source_url": url,
            })
    return funds, receipts


# ── 일 캐시(워커 슬롯 진입점) ─────────────────────────────────────────────────────


def _zulu(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _fund_payload(fund: SpdrFundHoldings) -> dict[str, Any]:
    return {
        "fund_ticker": fund.fund_ticker,
        "fund_name": fund.fund_name,
        "as_of": fund.as_of,
        "holding_count": len(fund.holdings),
        "holdings": [
            {
                "symbol": h.symbol,
                "name": h.name,
                "weight_pct": h.weight_pct,
                "shares_held": h.shares_held,
                "identifier": h.identifier,
                "currency": h.currency,
            }
            for h in fund.holdings
        ],
    }


def _read_state(path: Path) -> dict[str, Any] | None:
    """``None`` = 부재 또는 판독 실패.  손상은 조용히 빈 관측으로 강등하지 않고 경고를 남긴다."""
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return None
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        log.warning("spdr_sector_holdings: 관측 판독 실패 — 부재로 취급한다")
        return None
    return raw


def refresh_us_sector_etf_holdings(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    enabled: bool = False,
    sector_by_symbol: Mapping[str, str] | None = None,
    config: SpdrHoldingsConfig | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """관측 원장 갱신.  **기본 OFF**(약관 미확인 fail-closed) · **절대 raise 하지 않는다**.

    같은 UTC 날짜에 이미 수집했으면 콜 0(``force`` 제외).  ``sector_by_symbol`` 을 주면 같은
    회차에 불일치 계량을 함께 각인한다(주지 않으면 계량 없이 보유종목만 남는다).
    """
    moment = now or datetime.now(UTC)
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    today = moment.astimezone(UTC).date().isoformat()
    path = us_sector_etf_holdings_path(state_dir)
    try:
        if not enabled:
            return {
                "status": "DISABLED_BY_LICENSE",
                "fund_count": 0,
                "reason": LICENSE_STATUS,
                "blank_reason": LICENSE_NOTE,
            }
        cached = _read_state(path)
        if not force and cached is not None and cached.get("utc_date") == today:
            return {
                "status": str((cached.get("health") or {}).get("status") or "OK"),
                "fund_count": len(cached.get("funds") or []),
                "cached": True,
                "last_success_at": str(cached.get("generated_at_utc") or ""),
            }

        funds, receipts = collect_spdr_holdings(config)
        errors = sorted(
            str(r["fund_ticker"]) for r in receipts if r["status"] == "ERROR"
        )
        empty = sorted(
            str(r["fund_ticker"]) for r in receipts if r["status"] == "PARSED_NONE"
        )
        if not funds:
            if cached is not None and cached.get("funds"):
                log.warning("spdr_sector_holdings: 전 펀드 실패 — 구 관측 유지 (%s)", errors)
                return {
                    "status": "PARTIAL",
                    "fund_count": len(cached.get("funds") or []),
                    "kept_cache": True,
                    "source_errors": errors,
                    "blank_reason": "이번 회차 전 펀드 수집 실패 — 직전 관측을 유지한다.",
                }
            return {
                "status": "UNAVAILABLE_NO_FUND",
                "fund_count": 0,
                "source_errors": errors,
                "blank_reason": "SPDR 보유종목 첫 수집이 전 펀드에서 실패했다.",
            }

        comparison = (
            compare_with_sector_map(funds, sector_by_symbol)
            if sector_by_symbol is not None
            else {
                "status": "NOT_COMPUTED",
                "blank_reason": "비교 대상 섹터 맵이 주어지지 않았다(호출자 미주입).",
            }
        )
        payload = {
            "schema": US_SECTOR_ETF_HOLDINGS_SCHEMA,
            "utc_date": today,
            "generated_at_utc": _zulu(moment),
            "source": SOURCE_NAME,
            "attribution": SOURCE_ATTRIBUTION,
            "license": {"status": LICENSE_STATUS, "note": LICENSE_NOTE},
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
            "role": "OBSERVATION_ONLY_NOT_SECTOR_SSOT",
            "funds": [_fund_payload(fund) for fund in funds],
            "comparison": comparison,
            "receipts": receipts,
            "health": {
                "status": "PARTIAL" if errors or empty else "OK",
                "source_errors": errors,
                "empty_sources": empty,
                "fund_count": len(funds),
            },
        }
        write_json(path, payload)
        return {
            "status": "PARTIAL" if errors or empty else "OK",
            "fund_count": len(funds),
            "holding_count": sum(len(f.holdings) for f in funds),
            "disagree_total": comparison.get("disagree_total"),
            "source_errors": errors,
            "empty_sources": empty,
            "last_success_at": _zulu(moment),
        }
    except Exception as exc:  # 워커 무중단 계약 — 전파 금지
        log.warning("spdr_sector_holdings refresh 실패(fail-soft): %r", exc)
        return {
            "status": "ERROR",
            "fund_count": 0,
            "error_type": type(exc).__name__,
            "blank_reason": "SPDR 섹터 ETF 보유종목 갱신 실패",
        }


# ── 판독기(소비자) ──────────────────────────────────────────────────────────────


def load_us_sector_etf_holdings(state_dir: str | Path) -> dict[str, Any] | None:
    """durable 관측 판독(부재·손상 = None — 호출자가 사유를 붙인다)."""
    return _read_state(us_sector_etf_holdings_path(state_dir))


def read_sector_membership(
    state_dir: str | Path,
    symbol: str,
    *,
    payload: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """한 종목의 SPDR 섹터 ETF 소속 관측(**소속 판정이 아니라 2차 관측**).

    부재는 "그 종목이 어느 섹터 ETF 에도 없다"는 사실이며(S&P 500 밖이면 정상), 사유와 함께 낸다.
    """
    cache = payload if payload is not None else load_us_sector_etf_holdings(state_dir)
    wanted = normalize_symbol(symbol)
    if not isinstance(cache, Mapping) or not wanted:
        return {
            "status": "UNAVAILABLE",
            "blank_reason": "SPDR 보유종목 관측 파일이 없다(수집 슬롯 미가동 또는 약관 OFF).",
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
        }
    matches: list[dict[str, Any]] = []
    for fund in cache.get("funds") or []:
        if not isinstance(fund, Mapping):
            continue
        for holding in fund.get("holdings") or []:
            if isinstance(holding, Mapping) and holding.get("symbol") == wanted:
                matches.append({
                    "fund_ticker": fund.get("fund_ticker"),
                    "fund_name": fund.get("fund_name"),
                    "as_of": fund.get("as_of"),
                    "weight_pct": holding.get("weight_pct"),
                })
    if not matches:
        return {
            "status": "NOT_A_MEMBER",
            "blank_reason": f"{wanted} 는 수집된 SPDR 섹터 ETF 어디에도 없다(S&P 500 밖일 수 있다).",
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
        }
    return {
        "status": "OK",
        "memberships": matches,
        "note": (
            "관측 전용 2차 소스다. 섹터 소속 판정 SSOT 는 us_sector_provider(NASDAQ 스크리너)이며 "
            "가중 0 — 진입·사이징·섹터 캡에 쓰지 않는다."
        ),
        "analysis_unit": "DAY_LEVEL",
        "decision_weight": 0.0,
    }


def sector_map_from_holdings(
    funds: Iterable[SpdrFundHoldings],
) -> dict[str, str]:
    """``symbol -> fund_ticker`` (owner 가 교체를 승인했을 때 쓸 소속 투영).

    두 펀드에 동시에 든 종목은 **넣지 않는다** — 모호한 소속을 임의로 하나 고르지 않는다.
    """
    membership: dict[str, list[str]] = {}
    for fund in funds:
        for holding in fund.holdings:
            membership.setdefault(holding.symbol, []).append(fund.fund_ticker)
    return {
        symbol: tickers[0]
        for symbol, tickers in membership.items()
        if len(tickers) == 1
    }


__all__ = [
    "HOLDINGS_URL_TEMPLATE",
    "LICENSE_NOTE",
    "LICENSE_STATUS",
    "MAX_RESPONSE_BYTES",
    "SECTOR_ETF_TICKERS",
    "SOURCE_ATTRIBUTION",
    "SOURCE_NAME",
    "SPDR_HOLDINGS_ENABLED_ENV",
    "US_SECTOR_ETF_HOLDINGS_SCHEMA",
    "SpdrFundHoldings",
    "SpdrHolding",
    "SpdrHoldingsConfig",
    "SpdrHoldingsParseError",
    "collect_spdr_holdings",
    "compare_with_sector_map",
    "load_us_sector_etf_holdings",
    "normalize_symbol",
    "parse_holdings_xlsx",
    "read_sector_membership",
    "refresh_us_sector_etf_holdings",
    "sector_map_from_holdings",
]
