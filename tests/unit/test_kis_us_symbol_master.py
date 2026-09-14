from __future__ import annotations

import io
import zipfile

import pytest

from stockbot.markets.us.sources.kis_us_symbol_master import (
    KIS_US_MASTER_URLS,
    KisUsMasterError,
    load_kis_us_symbol_names,
    parse_kis_us_master,
)


def _row(symbol: str, name_ko: str, name_en: str, security_type: str = "2") -> str:
    columns = [
        "US", "22", "NAS", "나스닥", symbol, f"NAS{symbol}", name_ko, name_en,
        security_type, "USD", "4", "", "100.0000", "1", "1", "930", "1600",
        "N", "", "000", "0", "0", "", "",
    ]
    assert len(columns) == 24
    return "\t".join(columns)


def _zip(venue: str, text: str, *, member: str | None = None) -> bytes:
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w") as archive:
        archive.writestr(member or f"{venue}mst.cod".upper(), text.encode("cp949"))
    return output.getvalue()


def test_parser_keeps_first_row_and_only_stock_rows() -> None:
    raw = "\n".join([
        _row("AAPL", "애플", "APPLE INC"),
        _row("QQQ", "인베스코 QQQ", "INVESCO QQQ TRUST", security_type="3"),
        _row("TSLA", "테슬라", "TESLA INC"),
        _row("NVDA", "엔비디아", "NVIDIA CORP"),
    ]).encode("cp949")

    names = parse_kis_us_master(raw, venue="nas")

    assert set(names) == {"AAPL", "TSLA", "NVDA"}
    assert names["AAPL"].name_ko == "애플"  # 원본은 header가 없으므로 첫 행도 데이터다.
    assert names["NVDA"].name_en == "NVIDIA CORP"
    assert names["TSLA"].venue == "NASDAQ"


def test_parser_normalizes_kis_slash_class_share_to_listing_dot() -> None:
    names = parse_kis_us_master(
        _row("BRK/A", "버크셔 해서웨이 A", "BERKSHIRE HATHAWAY INC").encode("cp949"),
        venue="nys",
    )
    assert names["BRK.A"].name_ko == "버크셔 해서웨이 A"


def test_loader_reads_only_the_expected_archive_member() -> None:
    payloads = {
        KIS_US_MASTER_URLS[venue]: _zip(
            venue,
            _row(symbol, name_ko, name_en),
        )
        for venue, symbol, name_ko, name_en in (
            ("nas", "AAPL", "애플", "APPLE INC"),
            ("nys", "A", "애질런트 테크놀로지스", "AGILENT TECHNOLOGIES INC"),
            ("ams", "SENS", "센세오닉스 홀딩스", "SENSEONICS HOLDINGS INC"),
        )
    }

    names = load_kis_us_symbol_names(http_get=lambda url: payloads[url])

    assert {"AAPL", "A", "SENS"} <= set(names)
    assert names["AAPL"].name_ko == "애플"


def test_loader_rejects_an_archive_without_the_expected_member() -> None:
    bad = _zip("nas", _row("AAPL", "애플", "APPLE INC"), member="unexpected.cod")
    payloads = dict.fromkeys(KIS_US_MASTER_URLS.values(), bad)
    with pytest.raises(KisUsMasterError, match="expected member"):
        load_kis_us_symbol_names(http_get=lambda url: payloads[url])


def test_parser_rejects_malformed_nonempty_rows() -> None:
    with pytest.raises(KisUsMasterError, match="24 columns"):
        parse_kis_us_master("US\t22\tNAS".encode("cp949"), venue="nas")
