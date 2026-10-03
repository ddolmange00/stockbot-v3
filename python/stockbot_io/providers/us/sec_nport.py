"""SEC Form N-PORT Data Sets(펀드·ETF 보유, 분기) → lake ``relations``(ETF→구성 종목 간선) + 종목 ``features`` 보유 집계
(DAT-24 US ③, 관측 전용 · 가중 0).

원천(SEC DERA, 키 없음 · 연락처 User-Agent): ``https://www.sec.gov/files/dera/data/form-n-port-data-sets/<YYYY>q<N>_nport.zip``
(분기 400MB 안팎). 칸 정의 = SEC ``nport_readme.pdf``(2026-10-03 실독): ``SUBMISSION``(ACCESSION_NUMBER·FILING_DATE·SUB_TYPE·
REPORT_DATE) · ``REGISTRANT``(CIK·REGISTRANT_NAME) · ``FUND_REPORTED_INFO``(SERIES_ID·SERIES_NAME·NET_ASSETS) ·
``FUND_REPORTED_HOLDING``(HOLDING_ID·ISSUER_NAME·ISSUER_LEI·ISSUER_TITLE·ISSUER_CUSIP·BALANCE·UNIT·CURRENCY_CODE·
CURRENCY_VALUE·PERCENTAGE·PAYOFF_PROFILE·ASSET_CAT·ISSUER_TYPE·INVESTMENT_COUNTRY) · ``IDENTIFIERS``(HOLDING_ID·
IDENTIFIER_ISIN·IDENTIFIER_TICKER). 공개 범위 = 분기 셋째 달 보고(NPORT-P), 정정판(NPORT-P/A) 포함 as-filed.

* **정정판 하나만**: 같은 (시리즈, REPORT_DATE)에 원본과 정정판이 함께 있으면 FILING_DATE 가 늦은(같으면 접수번호가 큰) 한
  제출만 쓴다 — 둘을 더하면 보유가 두 번 잡힌다. 버린 제출 수는 사유.
* **간선**(``relations`` ``source=sec_nport``): 시리즈가 SEC ``company_tickers_mf.json`` 의 클래스 티커로 symbol master 에서
  판정되는 펀드(ETF 등)의 보유 전부 → ``STAKE``(src = ``nport_series:<SERIES_ID>`` → dst = ``cusip:<CUSIP>``/``isin:``/
  ``lei:``/``name:``), dst 영구 id = 보유 행 티커(IDENTIFIERS)가 판정될 때만. 가중치 = PERCENTAGE(순자산 대비 %, 원문 그대로),
  attrs = 잔고·단위·통화·평가액·자산·발행자 구분·국가·접수번호·보고일. ``period`` = REPORT_DATE.
* **집계**(종목 ``features`` ``us_nport__*``): 보유 행 티커가 판정되는 발행 종목마다, REPORT_DATE 별로 그 셋 안 승자 제출들의
  ``fund_holders``(서로 다른 시리즈 수) · ``balance_shares_sum``(UNIT = NS 주식 수 합) · ``value_sum``(CURRENCY_VALUE 합 —
  N-PORT C.2.b 는 미 달러 평가액) — 정의 = "이 분기 데이터셋에 실린 공개 보고의 합"이지 전체 기관 보유가 아니다(13F·비공개 달
  제외). ``ts_ns`` = REPORT_DATE 16:00 ET 라벨.
* 가용 시각 = 데이터셋 zip 의 ``Last-Modified``(수신 이하) — 각 보고는 그보다 먼저 EDGAR 에 공개됐지만 날짜(FILING_DATE)뿐이고,
  이 묶음으로 우리가 알 수 있었던 순간은 게시 시각이다. 없으면 수신 순간(사유).
* 처리: zip 은 캐시 폴더로 스트리밍 다운로드, 보유·식별자 표는 SQLite 임시 파일로 옮겨 조인(수백만 행을 dict 로 들지 않는다).
  끝나면 둘 다 지운다(``--keep-cache`` 면 zip 만 남김).
"""

from __future__ import annotations

import contextlib
import sqlite3
import zipfile
from collections.abc import Callable, Iterable, Mapping
from pathlib import Path
from typing import Any

from ...normalize.features import instrument_feature_row
from ...normalize.relations import exact_decimal, node, relation_row
from ..base import ProviderError, as_text
from ..open_data import Collected, Pending, day_of, us_close_label_ns
from ..public_http import PublicHttp, published_ns
from .sec_fsds import read_tsv

SOURCE_ID = "sec_nport"
PROVIDER_VERSION = "1.1.0"
URL = "https://www.sec.gov/files/dera/data/form-n-port-data-sets/{period}_nport.zip"
MF_TICKERS_URL = "https://www.sec.gov/files/company_tickers_mf.json"
FEATURE_SET = "us_nport"
HOLDING_COLUMNS = (
    "accession_number",
    "holding_id",
    "issuer_name",
    "issuer_lei",
    "issuer_title",
    "issuer_cusip",
    "balance",
    "unit",
    "currency_code",
    "currency_value",
    "percentage",
    "payoff_profile",
    "asset_cat",
    "issuer_type",
    "investment_country",
)


def series_ticker_map(body: Mapping[str, Any]) -> dict[str, list[str]]:
    """``company_tickers_mf.json`` (``{"fields": [...], "data": [[cik, seriesId, classId, symbol], …]}``) → 시리즈 → 클래스 티커."""
    fields = body.get("fields")
    data = body.get("data")
    if not isinstance(fields, list) or not isinstance(data, list):
        raise ProviderError("company_tickers_mf.json 모양이 아니다(fields·data)")
    try:
        series_at, symbol_at = fields.index("seriesId"), fields.index("symbol")
    except ValueError:
        raise ProviderError("company_tickers_mf.json 에 seriesId·symbol 칸이 없다") from None
    out: dict[str, list[str]] = {}
    for row in data:
        if not isinstance(row, list) or len(row) <= max(series_at, symbol_at):
            continue
        series, symbol = as_text(row[series_at]), as_text(row[symbol_at]).upper()
        if series and symbol and symbol not in out.get(series, []):
            out.setdefault(series, []).append(symbol)
    return out


def _dst_node(row: Mapping[str, Any]) -> str:
    cusip = as_text(row.get("issuer_cusip")).upper()
    if len(cusip) == 9 and cusip.isalnum() and cusip != "000000000":
        return node("cusip", cusip)
    isin = as_text(row.get("isin")).upper()
    if len(isin) == 12 and isin.isalnum():
        return node("isin", isin)
    lei = as_text(row.get("issuer_lei")).upper()
    if len(lei) == 20 and lei.isalnum():
        return node("lei", lei)
    return node(
        "name", as_text(row.get("issuer_name")) or as_text(row.get("issuer_title")) or "unknown"
    )


class SecNportSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        period: str,
        cache_dir: Path,
        series_tickers: Mapping[str, list[str]],
        fund_resolver: Callable[[Iterable[str]], Mapping[str, str]],
        keep_cache: bool = False,
        now_ns: Callable[[], int],
    ) -> None:
        self._http = http
        self._period = period
        self._cache = cache_dir
        self._series_tickers = series_tickers
        self._fund_resolver = fund_resolver
        self._keep = keep_cache
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        dest = self._cache / f"nport_{self._period}.zip"
        fetched = self._http.download(URL.format(period=self._period), dest)
        revision = f"{SOURCE_ID}:{self._period}:{fetched.sha256[:16]}"
        out.revisions.append(revision)
        available, basis = published_ns(fetched)
        if basis != "last_modified":
            out.note("sec_nport: 데이터셋 Last-Modified 없음 — 가용 시각 = 수신 순간")
        db_path = self._cache / f"nport_{self._period}.sqlite"
        db_path.unlink(missing_ok=True)
        try:
            with (
                zipfile.ZipFile(dest) as archive,
                contextlib.closing(sqlite3.connect(db_path)) as db,
            ):
                self._load(archive, db, out)
                self._edges(db, out, available, fetched.received_ns, revision)
                self._aggregates(db, out, available, revision)
        except zipfile.BadZipFile:
            raise ProviderError(f"{dest.name}: zip 이 아니다") from None
        finally:
            db_path.unlink(missing_ok=True)
            if not self._keep:
                dest.unlink(missing_ok=True)
        out.calls = self._http.calls
        return out

    # ── 적재 ───────────────────────────────────────────────────────────────
    def _load(self, archive: zipfile.ZipFile, db: sqlite3.Connection, out: Collected) -> None:
        db.execute("PRAGMA journal_mode=OFF")
        db.execute("PRAGMA synchronous=OFF")
        db.execute(
            "CREATE TABLE sub (acc TEXT PRIMARY KEY, filing_date TEXT, sub_type TEXT, report_date TEXT,"
            " series_id TEXT, series_name TEXT, cik TEXT, registrant TEXT, net_assets TEXT)"
        )
        rows = {}
        bad_dates = 0
        for row in read_tsv(archive, "submission.tsv"):
            acc = as_text(row.get("accession_number"))
            if acc:
                # 원천 날짜 = ``24-APR-2026`` (2026q2 zip 실측) — ISO 로 바꿔 넣는다: 승자 정렬(``ORDER BY filing_date``)이
                # 글자 순서가 아니라 날짜 순서여야 하고, 보고일을 못 읽으면 그 제출은 승자 후보가 아니다(사유).
                filed, report = day_of(row.get("filing_date")), day_of(row.get("report_date"))
                if filed is None or report is None:
                    bad_dates += 1
                rows[acc] = [
                    acc,
                    filed.isoformat() if filed else "",
                    as_text(row.get("sub_type")),
                    report.isoformat() if report else "",
                    "",
                    "",
                    "",
                    "",
                    "",
                ]
        if bad_dates:
            out.note(
                f"sec_nport: 제출일·보고일을 날짜로 읽지 못한 제출 {bad_dates}건 — 보고일이 없으면 승자에서 빠짐"
            )
        for row in read_tsv(archive, "registrant.tsv"):
            entry = rows.get(as_text(row.get("accession_number")))
            if entry:
                entry[6], entry[7] = as_text(row.get("cik")), as_text(row.get("registrant_name"))
        for row in read_tsv(archive, "fund_reported_info.tsv"):
            entry = rows.get(as_text(row.get("accession_number")))
            if entry:
                entry[4], entry[5] = as_text(row.get("series_id")), as_text(row.get("series_name"))
                entry[8] = as_text(row.get("net_assets"))
        db.executemany("INSERT INTO sub VALUES (?,?,?,?,?,?,?,?,?)", rows.values())
        # 승자 = (시리즈 또는 등록인, 보고일)마다 늦게 낸 하나.
        db.execute(
            "CREATE TABLE win AS SELECT acc FROM (SELECT acc, ROW_NUMBER() OVER (PARTITION BY"
            " COALESCE(NULLIF(series_id,''), 'cik:' || cik), report_date ORDER BY filing_date DESC, acc DESC)"
            " AS n FROM sub WHERE report_date <> '') WHERE n = 1"
        )
        db.execute("CREATE UNIQUE INDEX win_acc ON win(acc)")
        losers = db.execute(
            "SELECT COUNT(*) FROM sub WHERE acc NOT IN (SELECT acc FROM win)"
        ).fetchone()[0]
        if losers:
            out.note(
                f"sec_nport: 같은 (시리즈, 보고일)의 앞선 제출 {losers}건 — 정정판이 대신함(두 번 세지 않음)"
            )
        winners = {r[0] for r in db.execute("SELECT acc FROM win")}
        db.execute(f"CREATE TABLE hold ({', '.join(c + ' TEXT' for c in HOLDING_COLUMNS)})")
        batch: list[tuple[str, ...]] = []
        for row in read_tsv(archive, "fund_reported_holding.tsv"):
            if as_text(row.get("accession_number")) not in winners:
                continue
            batch.append(tuple(as_text(row.get(c)) for c in HOLDING_COLUMNS))
            if len(batch) >= 50_000:
                db.executemany(
                    f"INSERT INTO hold VALUES ({','.join('?' * len(HOLDING_COLUMNS))})", batch
                )
                batch.clear()
        if batch:
            db.executemany(
                f"INSERT INTO hold VALUES ({','.join('?' * len(HOLDING_COLUMNS))})", batch
            )
        db.execute("CREATE INDEX hold_id ON hold(holding_id)")
        db.execute("CREATE TABLE ident (holding_id TEXT, isin TEXT, ticker TEXT)")
        batch = []
        for row in read_tsv(archive, "identifiers.tsv"):
            isin, ticker = (
                as_text(row.get("identifier_isin")),
                as_text(row.get("identifier_ticker")),
            )
            if isin or ticker:
                batch.append((as_text(row.get("holding_id")), isin, ticker))
            if len(batch) >= 50_000:
                db.executemany("INSERT INTO ident VALUES (?,?,?)", batch)
                batch.clear()
        if batch:
            db.executemany("INSERT INTO ident VALUES (?,?,?)", batch)
        db.execute(
            "CREATE TABLE idn AS SELECT holding_id, MIN(NULLIF(isin,'')) AS isin,"
            " MIN(NULLIF(UPPER(TRIM(ticker)),'')) AS ticker FROM ident GROUP BY holding_id"
        )
        db.execute("CREATE UNIQUE INDEX idn_id ON idn(holding_id)")
        counts = db.execute("SELECT COUNT(*) FROM hold").fetchone()[0]
        out.note(f"sec_nport: 제출 {len(rows)} · 승자 {len(winners)} · 보유 행 {counts}")

    # ── 간선 ───────────────────────────────────────────────────────────────
    def _edges(
        self, db: sqlite3.Connection, out: Collected, available: int, received: int, revision: str
    ) -> None:
        # 펀드 티커를 먼저 판정한다 — symbol master 에 없는 시리즈(대부분의 뮤추얼 펀드)의 보유를 행 재료로 들지 않게.
        candidates = {t for tickers in self._series_tickers.values() for t in tickers}
        resolved = self._fund_resolver(candidates) if candidates else {}
        funds = []
        for series, tickers in self._series_tickers.items():
            ticker = next((t for t in tickers if t in resolved), None)
            if ticker is not None:
                funds.append((series, ticker, resolved[ticker]))
        out.note(f"sec_nport: 클래스 티커 {len(candidates)}개 중 판정된 펀드 시리즈 {len(funds)}개")
        if not funds:
            return
        db.execute(
            "CREATE TEMP TABLE fund (series_id TEXT PRIMARY KEY, ticker TEXT, instrument_id TEXT)"
        )
        db.executemany("INSERT OR IGNORE INTO fund VALUES (?,?,?)", funds)
        query = (
            "SELECT s.series_id, s.series_name, f.instrument_id, s.acc, s.filing_date, s.sub_type, s.report_date,"
            f" {', '.join('h.' + c for c in HOLDING_COLUMNS[1:])}, i.isin, i.ticker"
            " FROM hold h JOIN sub s ON s.acc = h.accession_number JOIN fund f ON f.series_id = s.series_id"
            " LEFT JOIN idn i ON i.holding_id = h.holding_id ORDER BY s.series_id, s.report_date, h.holding_id"
        )
        names = [
            "series_id",
            "series_name",
            "fund_id",
            "accession",
            "filing_date",
            "sub_type",
            "report_date",
            *HOLDING_COLUMNS[1:],
            "isin",
            "ticker",
        ]
        by_fund: dict[str, list[dict[str, Any]]] = {}
        for values in db.execute(query):
            by_fund.setdefault(values[0], []).append(dict(zip(names, values, strict=True)))
        bad_period = 0
        for series, holdings in by_fund.items():
            fund_id = holdings[0]["fund_id"]
            for h in holdings:
                report = day_of(h["report_date"])
                if report is None:
                    bad_period += 1
                    continue
                weight = exact_decimal(h["percentage"]) if h["percentage"] else None
                attrs = {k: h[k] for k in names if k != "fund_id" and h[k] not in ("", None)}
                holding_ticker = h["ticker"] or None

                def make(ids, h=h, report=report, weight=weight, attrs=attrs, fund_id=fund_id):
                    row = relation_row(
                        source_id=SOURCE_ID,
                        source_edge_id=f"{h['accession']}:{h['holding_id']}",
                        relation_kind="STAKE",
                        source_relation_kind="N-PORT holding",
                        src_node=node("nport_series", h["series_id"]),
                        src_instrument_id=fund_id,
                        dst_node=_dst_node(h),
                        dst_instrument_id=ids[0],
                        period=report.isoformat(),
                        weight=weight,
                        attrs=attrs,
                        ingested_at_ns=received,
                        available_at_ns=available,
                    )
                    row["_rev"] = revision
                    return [row]

                out.pending.append(
                    Pending(
                        "relations",
                        ((holding_ticker, None) if holding_ticker else None,),
                        make,
                        (False,),
                        f"nport:{series}",
                    )
                )
        if bad_period:
            out.note(f"sec_nport: 보고일 없는 보유 {bad_period}행 — 간선 없음")
        out.note(f"sec_nport: 보유를 실은 판정 펀드 시리즈 {len(by_fund)}개")

    # ── 집계 ───────────────────────────────────────────────────────────────
    def _aggregates(
        self, db: sqlite3.Connection, out: Collected, available: int, revision: str
    ) -> None:
        query = (
            "SELECT i.ticker, s.report_date, COUNT(DISTINCT COALESCE(NULLIF(s.series_id,''), s.acc)),"
            " GROUP_CONCAT(CASE WHEN UPPER(h.unit) = 'NS' THEN h.balance END, '|'),"
            " GROUP_CONCAT(h.currency_value, '|')"
            " FROM hold h JOIN sub s ON s.acc = h.accession_number JOIN idn i ON i.holding_id = h.holding_id"
            " WHERE i.ticker IS NOT NULL AND s.report_date <> '' GROUP BY i.ticker, s.report_date"
        )
        groups = 0
        for ticker, report_text, holders, balances, values in db.execute(query):
            report = day_of(report_text)
            if report is None:
                continue
            groups += 1
            ts_ns = us_close_label_ns(report)
            sums = {
                name: _exact_sum(text)
                for name, text in (("balance_shares_sum", balances), ("value_sum", values))
            }

            def make(ids, ts_ns=ts_ns, holders=holders, sums=sums):
                rows = [
                    instrument_feature_row(
                        ids[0],
                        f"{FEATURE_SET}__fund_holders",
                        ts_ns,
                        max(available, ts_ns),
                        kind="QTY",
                        raw=int(holders),
                        scale=0,
                        sample_n=int(holders),
                    )
                ]
                for name, (exact, n) in sums.items():
                    rows.append(
                        instrument_feature_row(
                            ids[0],
                            f"{FEATURE_SET}__{name}",
                            ts_ns,
                            max(available, ts_ns),
                            kind="QTY",
                            raw=exact[0] if exact else None,
                            scale=exact[1] if exact else None,
                            sample_n=n if exact else None,
                            quality=None if exact else "MISSING",
                        )
                    )
                for row in rows:
                    row["_rev"] = revision
                return rows

            out.pending.append(
                Pending("features", ((ticker, None),), make, (True,), f"nport_agg:{ticker}")
            )
        out.note(f"sec_nport: 집계 (티커, 보고일) {groups}개")


def _exact_sum(joined: str | None) -> tuple[tuple[int, int] | None, int]:
    """``|`` 로 이은 원문 수들의 정확 합(Decimal) → ((raw, scale) | None, 더한 개수). 수 아닌 칸은 더하지 않는다."""
    from decimal import Decimal, InvalidOperation

    total = Decimal(0)
    count = 0
    for part in (joined or "").split("|"):
        part = part.strip()
        if not part:
            continue
        try:
            value = Decimal(part)
        except InvalidOperation:
            continue
        if value.is_finite():
            total += value
            count += 1
    if not count:
        return None, 0
    return exact_decimal(total), count


__all__ = [
    "FEATURE_SET",
    "MF_TICKERS_URL",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "URL",
    "SecNportSource",
    "series_ticker_map",
]
