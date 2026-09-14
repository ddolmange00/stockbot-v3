"""공매도 **순보유잔고** 인박스 임포터 + 판독 provider — 네트워크 0, 사람이 내려받은 CSV 가 소스.

KR 에서 마지막까지 ``UNSUPPORTED`` 로 비어 있던 축이 공매도 순보유잔고다. 정본은 KRX MDC
``[33001] 개별종목 공매도 순보유잔고``(bld ``dbms/MDC/STAT/srt/MDCSTAT30501``) 하나뿐인데 그 화면은
**로그인 세션**이 있어야 열려서 자동 수집이 불가하다 — 그래서 DK-18 S8 에서 provider 를 통째로
삭제했다(``krx_supply_short_providers`` 모듈 docstring). KIS ``daily-short-sale`` 은 공매도 *거래량*
이라 잔고의 대용재가 아니다(``kis_supply_short_providers`` §②).

이 모듈은 그 축을 **사람 손 수집 + 기계 처리**로 되살린다. owner/lead 가 MDC 세션으로 CSV 를
내려받아 인박스에 떨어뜨리면, 임포터가 원장으로 옮기고 provider 가 그 원장만 읽는다(콜 0).

수집 절차(2026-09-06 lead 실측)
------------------------------
1. 브라우저에서 KRX 정보데이터시스템 로그인 세션을 연 뒤 ``[33001] 개별종목 공매도 순보유잔고``
   화면을 열고 시장(KOSPI/KOSDAQ)과 조회일자를 고른다. **T+2 공표 지연**이 정상이다(9/5 시점
   최신 = 20260902).
2. 화면의 CSV 다운로드(다운로드 팝업 → CSV)로 받는다. 무세션 ``getJsonData.cmd`` 는 HTTP 400
   ``LOGOUT`` 이고, 세션이 있으면 200 이다. OTP 경로는
   ``/comm/fileDn/GenerateOTP/generate.cmd`` → ``/comm/fileDn/download_csv/download.cmd``
   (Chrome 다중 다운로드 권한 필요).
3. 받은 파일을 ``data/inbox/krx_mdc/short_balance/`` 에
   ``<KOSPI|KOSDAQ>_<YYYYMMDD>.csv`` 이름으로 둔다. 날짜 = **공표 기준일**(파일 안의 조회일자).
4. 임포터를 돌린다(:func:`drain_short_balance_inbox`). 원본은 지우지 않고
   ``processed/<원래이름>__<sha12>.csv`` 로 옮긴다 — 인박스 계약상 owner 자산이다.

파일 계약(실측 2026-09-06 · KOSPI 943행 / KOSDAQ 1,822행)
--------------------------------------------------------
* 인코딩 ``cp949``. 헤더 =
  ``종목코드,종목명,수량_공매도순보유잔고수량,수량_상장주식수,금액_공매도순보유잔고금액,금액_시가총액,비중``
* 값은 따옴표로 감싸여 있고 숫자에 천단위 콤마가 섞일 수 있다(현 표본은 콤마 없음 — 둘 다 받는다).
* ``비중`` = 공매도순보유잔고수량 / 상장주식수 x 100 (소수 2자리 반올림). **재계산하지 않고 그대로**
  싣는다(정본 반올림 보존). 대신 분모(``listed_shares``)를 함께 적재해 나중에 검증·재현이 되게 하고,
  적재 시 ``qty/listed`` 와의 불일치를 세어 컬럼 오정렬을 잡는다(:data:`_RATIO_TOLERANCE_PCT`).

원장 형상(``data/state/krx_supply_short/short_balance/KR_short_balance_<공표일>.json``)
---------------------------------------------------------------------------------------
구 KRX MDC 일 캐시와 **같은 골격**(``{"version":1,"bars":{"<6자리>":[{...}]}}``)이고 행의 3 핵심 키
(``date``·``short_ratio_pct``·``balance_qty``)도 같다 — ``ShortBalanceDay`` 로 그대로 복원된다.
다른 점 둘:

* 파일 1개 = **공표일 1개**(구 캐시는 "스캔일 기준 lookback 시계열 1벌"). 시계열은 provider 가 여러
  공표일 파일을 모아 조립한다. 이렇게 두면 같은 파일을 두 writer 가 만지지 않고(임포터 단일 writer),
  같은 날짜 재임포트의 멱등·충돌 판정이 파일 하나 안에서 끝난다.
* 행에 ``listed_shares``·``market`` 를 병기하고, 파일 머리에 ``published_for``·``imported_at_utc``·
  원본 ``sources``(파일명·sha256·행수)를 남긴다.

디렉토리를 형제 ``short/``(구 자동수집 캐시)와 분리한 이유도 같다 — 섞으면 임포터와 구 캐시
write-back 이 한 파일의 두 writer 가 되고, 구 파일의 lookback 시계열과 공표일 스냅샷이 한 자리에
겹쳐 계보가 흐려진다.

경계
----
* **네트워크 0**. 이 모듈은 로컬 파일만 읽고 쓴다(MDC 를 크롤링하지 않는다 — 세션 자동화 금지).
* **덮어쓰기 0**. 같은 공표일에 이미 있는 심볼이 다른 값으로 다시 들어오면 기존 값을 유지하고
  ``conflicts`` 에 양쪽 값을 남긴다(조용한 정정 금지).
* **조용한 0 금지**. 헤더 불일치·인코딩 실패·이름 규약 위반은 사유를 담은 outcome 으로 나오고
  원본은 인박스에 그대로 남는다(사람이 보고 고쳐야 하는 것이라 processed 로 숨기지 않는다).
"""
from __future__ import annotations

import csv
import hashlib
import io
import os
import re
from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.market_data.bar_integrity import expected_sessions_between
from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
from stockbot.shared.paths import (
    inbox_krx_short_balance_dir,
    inbox_krx_short_balance_processed_dir,
    krx_short_balance_ledger_dir,
)
from stockbot.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso
from stockbot.strategies.signals.flow_signals.short_interest import ShortBalanceDay

log = get_logger(__name__)

_LEDGER_VERSION = 1
_LEDGER_PREFIX = "KR_short_balance"
_ENCODING = "cp949"
# 파일명 = 시장 + 공표 기준일. 시장을 이름에 두는 이유: 한 공표일이 두 파일(KOSPI/KOSDAQ)로 오고,
# 그 둘이 같은 원장 파일에 합쳐지기 때문이다(심볼이 겹치면 그것이 곧 이상신호 = conflict).
_FILENAME_RE = re.compile(r"^(?P<market>KOSPI|KOSDAQ)_(?P<date>\d{8})\.csv$", re.IGNORECASE)
_EXPECTED_HEADER = (
    "종목코드",
    "종목명",
    "수량_공매도순보유잔고수량",
    "수량_상장주식수",
    "금액_공매도순보유잔고금액",
    "금액_시가총액",
    "비중",
)
# 종목코드는 6자리이되 **숫자만이 아니다** — 신형우선주·전환우선주는 영문이 섞인다(실측
# 2026-09-02: KOSPI 943행 중 27건 `00104K`·`37550L` 형, KOSDAQ 1,822행 중 53건 `0099X0` 형).
# 숫자 6자리로 좁히면 그 종목들이 통째로 조용히 사라진다.
_SYMBOL_RE = re.compile(r"^[0-9A-Z]{6}$")
# 비중(정본, 소수 2자리 반올림) 과 qty/listed x100 의 허용 오차(%p). 반올림 폭 0.005 의 2배 +
# 여유. 이 값을 넘는 행이 _MAX_RATIO_MISMATCH_RATIO 를 초과하면 컬럼 배치가 바뀐 것으로 보고
# 파일 전체를 거절한다 — 숫자를 잘못된 칸에서 읽어 원장에 박는 것이 최악이다.
_RATIO_TOLERANCE_PCT = 0.02
_MAX_RATIO_MISMATCH_RATIO = 0.01
_MIN_ROWS = 1

# provider 가 시계열 조립에 훑는 공표일 파일 수 상한. compute_short_signal 의 기본
# lookback_days=5 를 채우려면 6개면 충분하고, 수집이 하루이틀 빠져도 창이 남도록 여유를 둔다.
_LEDGER_LOOKBACK_FILES = 15
# 신선도 한계. 공표가 T+2 라 "오늘 기준 최신"이어도 2 거래일 전이고, 사람이 하루 늦게 받아 넣으면
# 3 이 된다. 그 이상은 수집이 멈춘 것이므로 STALE 로 말한다(정상 지연을 STALE 로 오판하지 않는다).
_MAX_FRESH_SESSIONS = 3
# XKRX 캘린더가 모르는 구간(패키지 범위 밖 등)에서만 쓰는 폴백. 3 거래일이 주말을 끼면 최대 5
# 캘린더일이다 — 모르는 상태를 LIVE 로 넉넉히 접지 않기 위해 그 상한을 그대로 쓴다.
_MAX_FRESH_CALENDAR_DAYS = 5

STATE_LIVE = "LIVE"
STATE_STALE = "STALE"
STATE_UNSUPPORTED = "UNSUPPORTED"

UNSUPPORTED_REASON = (
    "공매도 순보유잔고 원장 없음 — KRX MDC 세션 수동 수집(CSV → data/inbox/krx_mdc/short_balance/) 필요"
)


class ShortBalanceCsvError(ValueError):
    """인박스 CSV 계약 위반(인코딩·헤더·컬럼 수·행 부재)."""


@dataclass(frozen=True)
class ShortBalanceCsvRow:
    """CSV 한 행의 원본 값(파생 계산 없음)."""

    symbol: str
    name: str
    balance_qty: float
    listed_shares: float
    ratio_pct: float


@dataclass(frozen=True)
class ShortBalanceImportOutcome:
    """파일 1건 처리 결과. 예외로 던지지 않고 사유를 값으로 돌려준다."""

    status: str  # IMPORTED / DUPLICATE / CONFLICT / SKIPPED / FAILED
    filename: str
    published_for: str | None = None
    market: str | None = None
    rows_read: int = 0
    rows_written: int = 0
    conflicts: int = 0
    reason: str | None = None


@dataclass(frozen=True)
class ShortBalanceFreshness:
    """원장 신선도 판정 — 판단 소비(신호 발화) 가부의 단일 근거."""

    state: str
    last_published_for: str | None
    session_gap: int | None
    reason: str | None

    @property
    def is_live(self) -> bool:
        return self.state == STATE_LIVE


# ── CSV 파싱 ────────────────────────────────────────────────────────────────────


def _number(raw: str, *, field: str) -> float:
    """따옴표 벗겨진 숫자 문자열 → float. 천단위 콤마 허용, 빈칸/하이픈은 계약 위반."""
    text = raw.strip().replace(",", "").replace('"', "")
    if text in ("", "-"):
        raise ShortBalanceCsvError(f"{field} 값이 비어 있음")
    try:
        return float(text)
    except ValueError as exc:
        raise ShortBalanceCsvError(f"{field} 숫자 파싱 실패: {raw!r}") from exc


def parse_short_balance_csv(raw: bytes) -> tuple[ShortBalanceCsvRow, ...]:
    """MDC ``[33001]`` CSV 바이트 → 행 튜플. 계약 위반은 :class:`ShortBalanceCsvError`.

    헤더가 하나라도 다르면 **파싱하지 않는다** — 컬럼 순서가 바뀐 파일을 그대로 읽으면 잔고와
    시가총액을 맞바꿔 적재하게 된다(조용한 오적재 > 시끄러운 실패).
    """
    try:
        text = raw.decode(_ENCODING)
    except UnicodeDecodeError as exc:
        raise ShortBalanceCsvError(f"cp949 디코딩 실패: {exc}") from exc
    reader = csv.reader(io.StringIO(text, newline=""))
    try:
        header = next(reader)
    except StopIteration as exc:
        raise ShortBalanceCsvError("빈 파일(헤더 없음)") from exc
    normalized = tuple(cell.strip().lstrip("﻿") for cell in header)
    if normalized != _EXPECTED_HEADER:
        raise ShortBalanceCsvError(
            f"헤더 불일치: 기대 {_EXPECTED_HEADER} · 실제 {normalized}"
        )
    rows: list[ShortBalanceCsvRow] = []
    for lineno, cells in enumerate(reader, start=2):
        if not any(cell.strip() for cell in cells):
            continue
        if len(cells) != len(_EXPECTED_HEADER):
            raise ShortBalanceCsvError(
                f"{lineno}행 컬럼 수 {len(cells)} != {len(_EXPECTED_HEADER)}"
            )
        symbol = cells[0].strip().replace('"', "").upper()
        if not _SYMBOL_RE.match(symbol):
            raise ShortBalanceCsvError(f"{lineno}행 종목코드 형식 위반: {symbol!r}")
        rows.append(
            ShortBalanceCsvRow(
                symbol=symbol,
                name=cells[1].strip(),
                balance_qty=_number(cells[2], field="공매도순보유잔고수량"),
                listed_shares=_number(cells[3], field="상장주식수"),
                ratio_pct=_number(cells[6], field="비중"),
            )
        )
    if len(rows) < _MIN_ROWS:
        raise ShortBalanceCsvError("데이터 행 0개")
    return tuple(rows)


def _ratio_mismatches(rows: Sequence[ShortBalanceCsvRow]) -> int:
    """정본 ``비중`` 과 ``잔고/상장주식수`` 의 불일치 행 수(컬럼 오정렬 탐지용)."""
    bad = 0
    for row in rows:
        if row.listed_shares <= 0:
            bad += 1
            continue
        computed = 100.0 * row.balance_qty / row.listed_shares
        if abs(computed - row.ratio_pct) > _RATIO_TOLERANCE_PCT:
            bad += 1
    return bad


# ── 원장 write(임포터) ──────────────────────────────────────────────────────────


def ledger_path(published_for: str, *, state_dir: str | Path | None = None) -> Path:
    return krx_short_balance_ledger_dir(state_dir) / f"{_LEDGER_PREFIX}_{published_for}.json"


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _load_ledger(path: Path) -> dict[str, Any] | None:
    try:
        payload = read_json_or_none(path)
    except JSON_STATE_READ_ERRORS as exc:
        log.warning("short_balance_ledger_unreadable", extra={"path": str(path), "error": str(exc)})
        return None
    if not isinstance(payload, dict) or payload.get("version") != _LEDGER_VERSION:
        return None
    if not isinstance(payload.get("bars"), dict):
        return None
    return payload


def _processed_destination(
    source: Path, digest: str, *, inbox_dir: str | Path | None
) -> Path:
    stem = source.stem[:80] or "short_balance"
    return inbox_krx_short_balance_processed_dir(inbox_dir) / f"{stem}__{digest[:12]}.csv"


def _move_original(source: Path, destination: Path) -> str | None:
    try:
        destination.parent.mkdir(parents=True, exist_ok=True)
        os.replace(source, destination)
    except OSError as exc:
        return f"원본 이동 실패({destination.name}): {exc}"[:200]
    return None


def import_short_balance_file(
    path: str | Path,
    *,
    state_dir: str | Path | None = None,
    inbox_dir: str | Path | None = None,
    now_iso: str | None = None,
) -> ShortBalanceImportOutcome:
    """CSV 1건 → 공표일 원장에 병합. 예외를 던지지 않는다.

    순서: **원장을 먼저 쓰고 원본을 옮긴다**. 반대로 하면 이동 직후 죽었을 때 원본만 사라진다.
    중간에 죽어도 다음 드레인이 같은 sha256 을 보고 ``DUPLICATE`` 로 이동만 마저 끝낸다.
    """
    source = Path(path)
    now = now_iso or utc_now_iso()
    matched = _FILENAME_RE.match(source.name)
    if matched is None:
        return ShortBalanceImportOutcome(
            "SKIPPED",
            source.name,
            reason="파일명 규약 위반 — <KOSPI|KOSDAQ>_<YYYYMMDD>.csv 로 다시 넣어 주십시오",
        )
    market = matched.group("market").upper()
    published_for = matched.group("date")
    try:
        datetime.strptime(published_for, "%Y%m%d")
    except ValueError:
        return ShortBalanceImportOutcome(
            "SKIPPED", source.name, reason=f"파일명 날짜 해석 불가: {published_for}"
        )

    try:
        raw = source.read_bytes()
        digest = hashlib.sha256(raw).hexdigest()
    except OSError as exc:
        return ShortBalanceImportOutcome(
            "FAILED", source.name, published_for, market, reason=f"파일 읽기 실패: {exc}"[:200]
        )

    try:
        rows = parse_short_balance_csv(raw)
    except ShortBalanceCsvError as exc:
        # 원본은 인박스에 남긴다 — 사람이 고쳐 다시 넣어야 하는 것이라 processed 로 숨기지 않는다.
        return ShortBalanceImportOutcome(
            "SKIPPED", source.name, published_for, market, reason=str(exc)[:300]
        )

    mismatches = _ratio_mismatches(rows)
    if mismatches > max(1, int(len(rows) * _MAX_RATIO_MISMATCH_RATIO)):
        return ShortBalanceImportOutcome(
            "SKIPPED",
            source.name,
            published_for,
            market,
            rows_read=len(rows),
            reason=(
                f"비중 자기검증 실패 {mismatches}/{len(rows)}행 — 컬럼 배치가 바뀐 파일로 보입니다"
            ),
        )

    target = ledger_path(published_for, state_dir=state_dir)
    target.parent.mkdir(parents=True, exist_ok=True)
    lock_path = target.parent / f".{_LEDGER_PREFIX}_{published_for}.lock"
    with lock_path.open("a", encoding="utf-8") as lock_file:
        if not try_lock_exclusive(lock_file, nonblocking=False):
            return ShortBalanceImportOutcome(
                "FAILED", source.name, published_for, market, reason="원장 락 획득 실패"
            )
        try:
            outcome = _merge_into_ledger(
                target,
                rows=rows,
                market=market,
                published_for=published_for,
                filename=source.name,
                digest=digest,
                now_iso=now,
                mismatches=mismatches,
            )
        finally:
            unlock(lock_file)

    if outcome.status in ("IMPORTED", "DUPLICATE", "CONFLICT"):
        move_reason = _move_original(
            source, _processed_destination(source, digest, inbox_dir=inbox_dir)
        )
        if move_reason is not None:
            # 데이터는 이미 원장에 있다. 다음 드레인이 같은 sha 를 DUPLICATE 로 보고 이동만 재시도.
            log.warning("short_balance_move_failed", extra={"file": source.name})
            outcome = ShortBalanceImportOutcome(
                outcome.status,
                outcome.filename,
                outcome.published_for,
                outcome.market,
                outcome.rows_read,
                outcome.rows_written,
                outcome.conflicts,
                "; ".join(filter(None, (outcome.reason, move_reason))),
            )
    return outcome


def _merge_into_ledger(
    target: Path,
    *,
    rows: Sequence[ShortBalanceCsvRow],
    market: str,
    published_for: str,
    filename: str,
    digest: str,
    now_iso: str,
    mismatches: int,
) -> ShortBalanceImportOutcome:
    payload = _load_ledger(target)
    if payload is None:
        payload = {
            "version": _LEDGER_VERSION,
            "published_for": published_for,
            "imported_at_utc": now_iso,
            "sources": [],
            "conflicts": [],
            "bars": {},
        }
    sources: list[dict[str, Any]] = list(payload.get("sources") or [])
    if any(entry.get("sha256") == digest for entry in sources):
        return ShortBalanceImportOutcome(
            "DUPLICATE",
            filename,
            published_for,
            market,
            rows_read=len(rows),
            reason="같은 sha256 이 이미 적재됨(재임포트 무변경)",
        )

    bars: dict[str, Any] = dict(payload.get("bars") or {})
    conflicts: list[dict[str, Any]] = list(payload.get("conflicts") or [])
    written = 0
    conflicted = 0
    for row in rows:
        record = {
            "date": published_for,
            "short_ratio_pct": row.ratio_pct,
            "balance_qty": row.balance_qty,
            "listed_shares": row.listed_shares,
            "market": market,
        }
        existing_rows = bars.get(row.symbol)
        existing = existing_rows[0] if isinstance(existing_rows, list) and existing_rows else None
        if existing is None:
            bars[row.symbol] = [record]
            written += 1
            continue
        if (
            existing.get("short_ratio_pct") == row.ratio_pct
            and existing.get("balance_qty") == row.balance_qty
            and existing.get("listed_shares") == row.listed_shares
        ):
            continue  # 멱등 — 같은 값 재적재는 무변경
        conflicted += 1
        conflicts.append(
            {
                "symbol": row.symbol,
                "date": published_for,
                "kept": existing,
                "incoming": record,
                "incoming_source": filename,
                "incoming_sha256": digest,
                "observed_at_utc": now_iso,
            }
        )

    sources.append(
        {
            "filename": filename,
            "market": market,
            "sha256": digest,
            "rows": len(rows),
            "rows_written": written,
            "conflicts": conflicted,
            "ratio_selfcheck_mismatches": mismatches,
            "imported_at_utc": now_iso,
        }
    )
    payload.update(
        {
            "version": _LEDGER_VERSION,
            "published_for": published_for,
            "imported_at_utc": now_iso,
            "sources": sources,
            "conflicts": conflicts,
            "bars": bars,
        }
    )
    # per-date 전종목 원장이라 들여쓰기 공백이 파일 크기의 절반을 넘는다(실측: 1년치 241일
    # 135.5MB → 86.8MB). 사람이 직접 읽는 파일이 아니라 형제 벌크 스토어와 같은 관례를 쓴다
    # (``us_ohlcv_history_store``·``core_screen``).
    write_json(target, payload, indent=None)
    status = "CONFLICT" if conflicted else "IMPORTED"
    reason = (
        f"기존 값 유지 · 충돌 {conflicted}건을 conflicts 에 기록(덮어쓰지 않음)"
        if conflicted
        else None
    )
    return ShortBalanceImportOutcome(
        status,
        filename,
        published_for,
        market,
        rows_read=len(rows),
        rows_written=written,
        conflicts=conflicted,
        reason=reason,
    )


def drain_short_balance_inbox(
    *,
    state_dir: str | Path | None = None,
    inbox_dir: str | Path | None = None,
    now_iso: str | None = None,
    limit: int | None = None,
) -> list[ShortBalanceImportOutcome]:
    """인박스의 CSV 를 이름 순으로 처리(비재귀 — ``processed/`` 는 건드리지 않는다)."""
    root = inbox_krx_short_balance_dir(inbox_dir)
    if not root.is_dir():
        return []
    files = sorted(
        (item for item in root.iterdir() if item.is_file() and not item.name.startswith(".")),
        key=lambda item: item.name,
    )
    if limit is not None:
        files = files[:limit]
    outcomes: list[ShortBalanceImportOutcome] = []
    for item in files:
        try:
            outcomes.append(
                import_short_balance_file(
                    item, state_dir=state_dir, inbox_dir=inbox_dir, now_iso=now_iso
                )
            )
        except Exception as exc:  # 한 파일의 예기치 못한 실패가 나머지를 막지 않는다
            log.warning("short_balance_import_failed", extra={"file": item.name, "error": repr(exc)})
            outcomes.append(
                ShortBalanceImportOutcome(
                    "FAILED", item.name, reason=f"처리 중 예외: {type(exc).__name__} {exc}"[:200]
                )
            )
    return outcomes


# ── 원장 read(provider) ─────────────────────────────────────────────────────────


def _ledger_dates(root: Path) -> list[str]:
    if not root.is_dir():
        return []
    out: list[str] = []
    for item in root.iterdir():
        if not item.is_file() or not item.name.startswith(f"{_LEDGER_PREFIX}_"):
            continue
        stem = item.name[len(_LEDGER_PREFIX) + 1 : -len(".json")]
        if item.name.endswith(".json") and len(stem) == 8 and stem.isdigit():
            out.append(stem)
    return sorted(out)


def _session_gap(published_for: str, trading_date: str) -> tuple[int | None, str | None]:
    """공표일 → 요청일의 **거래일** 간격. 캘린더 미상이면 (None, 사유)."""
    sessions = expected_sessions_between(published_for, trading_date, kr_is_open_day)
    if sessions is None:
        return None, "XKRX 캘린더 미상 구간 — 캘린더일 폴백"
    if not sessions:
        return 0, None
    # 공표일 자신이 거래일이면 그날은 간격에 세지 않는다(공표일 당일 = 간격 0).
    return max(0, len(sessions) - 1), None


class KrxShortBalanceProvider:
    """공매도 순보유잔고 ``ShortInterestProvider`` — 인박스 원장 판독 전용(네트워크 0).

    ``get_short_balances(symbol, trading_date)`` 계약은
    ``trade.strategy.signals.enrich.flow.ShortInterestProvider`` 그대로다.

    ⚠️ 형제 provider 와 달리 :class:`~trade.observe.providers.krx_supply_short_providers.
    DailySeriesProvider` 를 상속하지 **않는다**. 그 기반 클래스는 *네트워크* 소스를 위한 것이고
    (심볼별 fetch·일 캐시 write-back·연속 실패 breaker), 여기서는 셋 다 해가 된다:
      ① write-back = 임포터가 소유한 원장 파일에 두 번째 writer 가 생긴다,
      ② 심볼별 fetch = 파일 하나에 전 종목이 들어 있어 심볼마다 열 이유가 없다(한 번 읽어 색인),
      ③ breaker = "빈 응답 = 실패" 규칙이 **커버리지 밖 종목**(ETF·신규상장 — 잔고 공표 대상이
         아님)을 소스 장애로 오판해 연속 3건이면 축 전체를 꺼버린다.
    대신 이 클래스는 같은 계약(프로토콜)과 같은 정직성 규율을 자기 안에서 지킨다 — 원장 부재는
    :data:`STATE_UNSUPPORTED`, 수집 정체는 :data:`STATE_STALE` 로 **사유와 함께** 말한다.
    """

    name = "krx_short_balance_inbox"
    capabilities = frozenset({"short_interest"})

    def __init__(
        self,
        ledger_dir: str | Path | None = None,
        *,
        lookback_files: int = _LEDGER_LOOKBACK_FILES,
    ) -> None:
        if lookback_files < 1:
            raise ValueError("lookback_files must be >= 1")
        self.ledger_dir = (
            Path(ledger_dir) if ledger_dir is not None else krx_short_balance_ledger_dir()
        )
        self._lookback_files = lookback_files
        self._index: dict[str, dict[str, tuple[ShortBalanceDay, ...]]] = {}
        self._latest: dict[str, str | None] = {}

    # -- 색인 -------------------------------------------------------------
    def _build_index(self, normalized: str) -> dict[str, tuple[ShortBalanceDay, ...]]:
        dates = [d for d in _ledger_dates(self.ledger_dir) if d <= normalized]
        chosen = dates[-self._lookback_files :]
        merged: dict[str, dict[str, ShortBalanceDay]] = {}
        for published_for in chosen:
            payload = _load_ledger(self.ledger_dir / f"{_LEDGER_PREFIX}_{published_for}.json")
            if payload is None:
                log.warning(
                    "short_balance_ledger_skipped",
                    extra={"published_for": published_for, "reason": "unreadable or bad version"},
                )
                continue
            for symbol, raw_rows in (payload.get("bars") or {}).items():
                if not isinstance(raw_rows, list):
                    continue
                for row in raw_rows:
                    day = _row_to_day(row)
                    if day is None:
                        continue
                    merged.setdefault(symbol, {})[day.date] = day
        self._latest[normalized] = chosen[-1] if chosen else None
        return {
            symbol: tuple(days[key] for key in sorted(days))
            for symbol, days in merged.items()
        }

    def _index_for(self, trading_date: str) -> dict[str, tuple[ShortBalanceDay, ...]]:
        normalized = trading_date.replace("-", "")
        cached = self._index.get(normalized)
        if cached is None:
            cached = self._build_index(normalized)
            self._index[normalized] = cached
        return cached

    # -- 공개 계약 ---------------------------------------------------------
    def get_short_balances(self, symbol: str, trading_date: str) -> tuple[ShortBalanceDay, ...]:
        """오름차순 잔고 시계열. 커버리지 밖 심볼·원장 부재는 빈 튜플(날조 0)."""
        return self._index_for(trading_date).get(symbol, ())

    def latest_published_for(self, trading_date: str) -> str | None:
        """마지막 공표일(``<= trading_date``). **원장 파일을 열지 않는다** — 디렉토리 목록만 본다.

        :meth:`freshness` 만 필요한 호출자(owner 요청 슬롯 등)가 전 종목 색인(파일 15개 × 수천 행)
        을 태우지 않게 하기 위함이다. 값은 :meth:`_build_index` 가 각인하는 ``chosen[-1]`` 과
        같다 — 둘 다 조건을 만족하는 공표일의 최댓값이고, 색인이 이미 만들어졌으면 그 값을 쓴다.
        """
        normalized = trading_date.replace("-", "")
        if normalized not in self._latest:
            dates = [d for d in _ledger_dates(self.ledger_dir) if d <= normalized]
            self._latest[normalized] = dates[-1] if dates else None
        return self._latest[normalized]

    def coverage(self, trading_date: str) -> int:
        """그 시점 색인이 덮는 종목 수(표시·진단용)."""
        return len(self._index_for(trading_date))

    def freshness(self, trading_date: str) -> ShortBalanceFreshness:
        """LIVE(판단 소비 가능) / STALE(표시만) / UNSUPPORTED(원장 없음) 판정.

        판정은 **마지막 공표일 하나**로 한다 — 중간에 빠진 날은 시계열 길이를 줄일 뿐이고,
        최신성이 곧 "이 축을 지금 믿어도 되는가"이기 때문이다.
        """
        normalized = trading_date.replace("-", "")
        latest = self.latest_published_for(normalized)
        if latest is None:
            return ShortBalanceFreshness(
                STATE_UNSUPPORTED, None, None, UNSUPPORTED_REASON
            )
        gap, calendar_note = _session_gap(latest, normalized)
        if gap is None:
            days = (
                datetime.strptime(normalized, "%Y%m%d").date()
                - datetime.strptime(latest, "%Y%m%d").date()
            ).days
            if days <= _MAX_FRESH_CALENDAR_DAYS:
                return ShortBalanceFreshness(STATE_LIVE, latest, None, calendar_note)
            return ShortBalanceFreshness(
                STATE_STALE,
                latest,
                None,
                f"MDC 세션 수동 수집 필요 — 마지막 공표일 {latest}({days}일 전, {calendar_note})",
            )
        if gap <= _MAX_FRESH_SESSIONS:
            return ShortBalanceFreshness(STATE_LIVE, latest, gap, None)
        return ShortBalanceFreshness(
            STATE_STALE,
            latest,
            gap,
            f"MDC 세션 수동 수집 필요 — 마지막 공표일 {latest}({gap} 거래일 전)",
        )


def _row_to_day(row: Any) -> ShortBalanceDay | None:
    """원장 행 → ``ShortBalanceDay``. 3 핵심 키만 쓰고 나머지(분모·시장)는 provenance 로 남긴다."""
    if not isinstance(row, dict):
        return None
    date = row.get("date")
    ratio = row.get("short_ratio_pct")
    qty = row.get("balance_qty")
    if not isinstance(date, str) or len(date) != 8 or not date.isdigit():
        return None
    if not isinstance(ratio, (int, float)) or isinstance(ratio, bool):
        return None
    balance = float(qty) if isinstance(qty, (int, float)) and not isinstance(qty, bool) else float("nan")
    return ShortBalanceDay(date=date, short_ratio_pct=float(ratio), balance_qty=balance)


def build_short_balance_provider(
    state_dir: str | Path | None = None,
) -> KrxShortBalanceProvider:
    """원장 루트를 state 계층에서 해석해 provider 를 만든다(조립 시 파일 IO 0)."""
    return KrxShortBalanceProvider(krx_short_balance_ledger_dir(state_dir))


__all__ = [
    "STATE_LIVE",
    "STATE_STALE",
    "STATE_UNSUPPORTED",
    "UNSUPPORTED_REASON",
    "KrxShortBalanceProvider",
    "ShortBalanceCsvError",
    "ShortBalanceCsvRow",
    "ShortBalanceFreshness",
    "ShortBalanceImportOutcome",
    "build_short_balance_provider",
    "drain_short_balance_inbox",
    "import_short_balance_file",
    "ledger_path",
    "parse_short_balance_csv",
]
