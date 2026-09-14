"""Conservative OpenDART annual-report business text parser and immutable caches."""
from __future__ import annotations

import hashlib
import html
import io
import re
import xml.etree.ElementTree as ET
import zipfile
from collections.abc import Callable
from pathlib import Path, PurePosixPath

from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

_BASE_URL = "https://opendart.fss.or.kr/api"
_LIST_URL = f"{_BASE_URL}/list.json"
_DOCUMENT_URL = f"{_BASE_URL}/document.xml"
_PARSER_REVISION = "dart_business_text.v1"
_REPORT_SELECTOR_REVISION = "dart_business_report_selector.v3"
_NO_DATA = frozenset({"013", "014"})
_TITLE_RE = re.compile(r"<TITLE\b[^>]*>(.*?)</TITLE\s*>", re.IGNORECASE | re.DOTALL)
_PARAGRAPH_RE = re.compile(r"<P\b[^>]*>(.*?)</P\s*>", re.IGNORECASE | re.DOTALL)
_TAG_RE = re.compile(r"<[^>]+>")
_SENTENCE_BOUNDARY = re.compile(r"(?<=[.!?])\s*(?=[가-힣A-Za-z])")


def _receipt(value: object) -> str:
    text = value if isinstance(value, str) else ""
    if len(text) != 14 or not text.isdigit():
        raise ValueError("receipt_no must be fourteen digits")
    return text


def _date(value: object, name: str) -> str:
    text = value if isinstance(value, str) else ""
    if len(text) != 8 or not text.isdigit():
        raise ValueError(f"{name} must be YYYYMMDD")
    return text


def _clean_markup(value: str) -> str:
    text = _TAG_RE.sub(" ", value)
    return " ".join(html.unescape(text).replace("\xa0", " ").split())


def _dart_error_payload(data: bytes) -> str | None:
    try:
        root = ET.fromstring(data)
    except ET.ParseError:
        return None
    status = root.findtext("status")
    return status.strip() if isinstance(status, str) else None


def _decode_document(data: bytes) -> str:
    for encoding in ("utf-8", "euc-kr"):
        try:
            return data.decode(encoding)
        except UnicodeDecodeError:
            continue
    raise DartApiError("DART document encoding is unsupported")


def _business_region(document: str) -> str | None:
    titles = list(_TITLE_RE.finditer(document))
    start = next(
        (
            match.end() for match in titles
            if re.search(r"(?:^|\s)II\.?\s*사업의\s*내용", _clean_markup(match.group(1)))
            or _clean_markup(match.group(1)) == "사업의 내용"
        ),
        None,
    )
    if start is None:
        return None
    end = next(
        (
            match.start() for match in titles
            if match.start() > start
            and (
                re.search(
                    r"(?:^|\s)III\.?\s*재무에\s*관한\s*사항",
                    _clean_markup(match.group(1)),
                )
                or _clean_markup(match.group(1)) == "재무에 관한 사항"
            )
        ),
        len(document),
    )
    return document[start:end]


def parse_business_document_zip(
    payload: bytes,
    *,
    receipt_no: str,
    max_uncompressed_bytes: int = 20_000_000,
    max_files: int = 30,
    max_sentences: int = 5,
) -> tuple[str, ...]:
    """Return only paragraph sentences copied from the official business section."""
    _receipt(receipt_no)
    if not isinstance(payload, bytes) or not payload:
        raise DartApiError("DART document payload is empty")
    stream = io.BytesIO(payload)
    if not zipfile.is_zipfile(stream):
        status = _dart_error_payload(payload)
        if status in _NO_DATA:
            return ()
        raise DartApiError(f"DART document status={status or 'MALFORMED'}")
    stream.seek(0)
    try:
        with zipfile.ZipFile(stream) as archive:
            infos = archive.infolist()
            if len(infos) > max_files:
                raise DartApiError("DART document archive file count exceeds limit")
            if sum(info.file_size for info in infos) > max_uncompressed_bytes:
                raise DartApiError("DART document uncompressed size exceeds limit")
            candidates: list[str] = []
            for info in infos:
                path = PurePosixPath(info.filename)
                if path.is_absolute() or ".." in path.parts:
                    raise DartApiError("DART document archive contains unsafe path")
                if info.is_dir() or path.suffix.lower() not in {".xml", ".html", ".htm"}:
                    continue
                candidates.append(_decode_document(archive.read(info)))
    except (zipfile.BadZipFile, OSError, KeyError) as exc:
        raise DartApiError(f"DART document archive is unreadable: {exc}") from exc

    regions = [region for document in candidates if (region := _business_region(document))]
    if not regions:
        return ()
    # One receipt may contain attachments. Use the largest explicit business section, never join
    # unrelated attachment text into the company description.
    region = max(regions, key=len)
    sentences: list[str] = []
    for paragraph in _PARAGRAPH_RE.findall(region):
        clean = _clean_markup(paragraph)
        if not clean or clean.startswith(("☞", "※")) or "참고하시기 바랍니다" in clean:
            continue
        for sentence in _SENTENCE_BOUNDARY.split(clean):
            sentence = sentence.strip()
            if not 10 <= len(sentence) <= 500 or sentence in sentences:
                continue
            sentences.append(sentence)
            if len(sentences) >= max_sentences:
                return tuple(sentences)
    return tuple(sentences)


def parse_latest_business_report_receipt(payload: object) -> str | None:
    if not isinstance(payload, dict):
        raise DartApiError("DART report list is not an object")
    status = payload.get("status")
    if status == "013":
        return None
    if status != "000":
        raise DartApiError(f"DART report list status={status}")
    rows = payload.get("list")
    if not isinstance(rows, list):
        raise DartApiError("DART status=000 but report list is missing")
    candidates: list[tuple[str, str]] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        detail = row.get("pblntf_detail_ty")
        name = str(row.get("report_nm") or "")
        receipt = str(row.get("rcept_no") or "")
        received = str(row.get("rcept_dt") or "")
        if detail not in {None, "", "A001"} or "사업보고서" not in name:
            continue
        # ``[첨부정정]`` 접수건은 보고서 본문이 아니라 첨부파일만 고친 공시다. OpenDART 목록에는
        # A001 사업보고서로 잡히지만 document.xml 은 status=014(파일 없음)를 반환할 수 있다
        # (경동나비엔 20260403000835 실측). 본문을 고친 ``[기재정정]``은 제외하지 않는다.
        if name.lstrip().startswith("[첨부"):
            continue
        if len(receipt) == 14 and receipt.isdigit() and len(received) == 8 and received.isdigit():
            candidates.append((received, receipt))
    return max(candidates, default=("", ""))[1] or None


def load_latest_business_report_receipt_cached(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    begin_date: str,
    end_date: str,
    cache_path: str | Path,
) -> str | None:
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("api_key is required")
    if len(corp_code) != 8 or not corp_code.isdigit():
        raise ValueError("corp_code must be eight digits")
    begin = _date(begin_date, "begin_date")
    end = _date(end_date, "end_date")
    if begin > end:
        raise ValueError("begin_date cannot exceed end_date")
    request = {
        "corp_code": corp_code,
        "begin_date": begin,
        "end_date": end,
        "selector_revision": _REPORT_SELECTOR_REVISION,
    }
    cached = read_json_or_none(cache_path)
    if isinstance(cached, dict) and cached.get("request") == request:
        receipt = cached.get("receipt_no")
        if receipt is None or (isinstance(receipt, str) and len(receipt) == 14 and receipt.isdigit()):
            return receipt
    payload = get_json(_LIST_URL, {
        "crtfc_key": api_key,
        "corp_code": corp_code,
        "bgn_de": begin,
        "end_de": end,
        # 정정 이력을 숨기면 최신 ``[첨부정정]``을 제외한 뒤 같은 사업연도의 원문 접수건까지
        # 사라진다. 전체 이력을 받아 첨부 전용 건만 selector에서 제외한다.
        "last_reprt_at": "N",
        "pblntf_detail_ty": "A001",
        "page_count": "100",
    })
    receipt = parse_latest_business_report_receipt(payload)
    write_json(cache_path, {"request": request, "receipt_no": receipt})
    return receipt


def load_business_document_cached(
    get_bytes: Callable[[str, dict[str, str]], bytes],
    api_key: str,
    receipt_no: str,
    cache_path: str | Path,
) -> tuple[str, ...]:
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("api_key is required")
    receipt = _receipt(receipt_no)
    cached = read_json_or_none(cache_path)
    if (
        isinstance(cached, dict)
        and cached.get("receipt_no") == receipt
        and cached.get("parser_revision") == _PARSER_REVISION
        and isinstance(cached.get("sentences"), list)
        and bool(cached["sentences"])
        and all(isinstance(item, str) and item.strip() for item in cached["sentences"])
    ):
        return tuple(cached["sentences"])
    payload = get_bytes(_DOCUMENT_URL, {"crtfc_key": api_key, "rcept_no": receipt})
    sentences = parse_business_document_zip(payload, receipt_no=receipt)
    # status=013/014 또는 아직 지원하지 않는 문서 구조를 빈 성공으로 영구 캐시하면, 원문이 늦게
    # 게시되거나 파서가 개선돼도 같은 접수번호가 다시 조회되지 않는다. 검증된 문장만 immutable
    # cache로 승격하고 빈 결과는 다음 사용자 재분석에서 공식 원문을 다시 확인한다.
    if sentences:
        write_json(cache_path, {
            "receipt_no": receipt,
            "parser_revision": _PARSER_REVISION,
            "source_sha256": hashlib.sha256(payload).hexdigest(),
            "sentences": list(sentences),
        })
    return sentences


__all__ = [
    "load_business_document_cached", "load_latest_business_report_receipt_cached",
    "parse_business_document_zip", "parse_latest_business_report_receipt",
]
