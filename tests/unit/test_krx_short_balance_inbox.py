"""W11-C 공매도 순보유잔고 인박스 임포터 + 판독 provider.

실 인박스 파일(``KOSPI_20260902.csv`` 943행 / ``KOSDAQ_20260902.csv`` 1,822행)의 계약을 그대로
재현한 fixture 로 검증한다 — cp949·따옴표·천단위 콤마·영문 섞인 6자리 종목코드까지.
"""
from __future__ import annotations

import json

import pytest

from stockbot.markets.kr.sources.krx_short_balance_inbox import (
    STATE_LIVE,
    STATE_STALE,
    STATE_UNSUPPORTED,
    KrxShortBalanceProvider,
    ShortBalanceCsvError,
    drain_short_balance_inbox,
    import_short_balance_file,
    ledger_path,
    parse_short_balance_csv,
)
from stockbot.shared.paths import (
    inbox_krx_short_balance_dir,
    inbox_krx_short_balance_processed_dir,
    krx_short_balance_ledger_dir,
)

_HEADER = (
    "종목코드,종목명,수량_공매도순보유잔고수량,수량_상장주식수,"
    "금액_공매도순보유잔고금액,금액_시가총액,비중"
)


def _csv(rows: list[tuple[str, str, str, str, str]], *, header: str = _HEADER) -> bytes:
    """(코드, 이름, 잔고수량, 상장주식수, 비중) → 실파일과 같은 따옴표 CSV(cp949)."""
    lines = [header]
    for symbol, name, qty, listed, ratio in rows:
        lines.append(f'"{symbol}","{name}","{qty}","{listed}","0","0","{ratio}"')
    return ("\n".join(lines) + "\n").encode("cp949")


def _drop(inbox_root, name: str, payload: bytes) -> None:
    target = inbox_krx_short_balance_dir(inbox_root)
    target.mkdir(parents=True, exist_ok=True)
    (target / name).write_bytes(payload)


# ── 파싱 ────────────────────────────────────────────────────────────────────────


def test_parse_reads_cp949_quoted_values_and_thousand_separators() -> None:
    raw = _csv(
        [
            ("005930", "삼성전자", "7521987", "5846278608", "0.13"),
            ("086520", "에코프로", "9,807,267", "135,776,152", "7.22"),
        ]
    )
    rows = parse_short_balance_csv(raw)
    assert [row.symbol for row in rows] == ["005930", "086520"]
    assert rows[0].name == "삼성전자"  # cp949 한글 왕복
    assert rows[1].balance_qty == 9_807_267.0  # 천단위 콤마 제거
    assert rows[1].listed_shares == 135_776_152.0
    assert rows[1].ratio_pct == 7.22  # 정본 비중 그대로(재계산 금지)


def test_parse_accepts_alphanumeric_symbol_codes() -> None:
    """신형우선주 코드는 숫자 6자리가 아니다(실측: KOSPI 27건·KOSDAQ 53건)."""
    rows = parse_short_balance_csv(
        _csv(
            [
                ("00104K", "CJ제일제당우", "3199", "4226512", "0.08"),
                ("0099X0", "코스닥신형우", "100", "100000", "0.10"),
            ]
        )
    )
    assert [row.symbol for row in rows] == ["00104K", "0099X0"]


def test_parse_rejects_header_mismatch() -> None:
    bad = _csv([("005930", "삼성전자", "1", "100", "1.00")], header=_HEADER.replace("비중", "비율"))
    with pytest.raises(ShortBalanceCsvError, match="헤더 불일치"):
        parse_short_balance_csv(bad)


def test_parse_rejects_non_cp949_bytes() -> None:
    with pytest.raises(ShortBalanceCsvError, match="cp949"):
        parse_short_balance_csv("종목코드,종목명,✓\n".encode())


def test_parse_rejects_empty_body() -> None:
    with pytest.raises(ShortBalanceCsvError, match="데이터 행 0개"):
        parse_short_balance_csv((_HEADER + "\n").encode("cp949"))


# ── 임포트 ──────────────────────────────────────────────────────────────────────


def test_import_writes_ledger_and_moves_original(tmp_path) -> None:
    state, inbox = tmp_path / "state", tmp_path / "inbox"
    _drop(inbox, "KOSPI_20260902.csv", _csv([("005930", "삼성전자", "7521987", "5846278608", "0.13")]))
    _drop(inbox, "KOSDAQ_20260902.csv", _csv([("086520", "에코프로", "9807267", "135776152", "7.22")]))

    outcomes = drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)
    assert {o.status for o in outcomes} == {"IMPORTED"}
    assert sum(o.rows_written for o in outcomes) == 2

    payload = json.loads(ledger_path("20260902", state_dir=state).read_text(encoding="utf-8"))
    assert payload["version"] == 1
    assert payload["published_for"] == "20260902"
    assert set(payload["bars"]) == {"005930", "086520"}
    # 행의 3 핵심 키 = 구 캐시 형상 그대로 + 분모/시장 병기(provenance)
    row = payload["bars"]["005930"][0]
    assert row["date"] == "20260902"
    assert row["short_ratio_pct"] == 0.13
    assert row["balance_qty"] == 7_521_987.0
    assert row["listed_shares"] == 5_846_278_608.0
    assert row["market"] == "KOSPI"
    # 두 시장 파일의 sha256 영수증이 둘 다 남는다
    assert len(payload["sources"]) == 2
    assert all(len(entry["sha256"]) == 64 for entry in payload["sources"])

    # 원본은 지우지 않고 processed 로 이동(owner 자산)
    assert list(inbox_krx_short_balance_dir(inbox).glob("*.csv")) == []
    assert len(list(inbox_krx_short_balance_processed_dir(inbox).glob("*.csv"))) == 2


def test_reimport_of_same_file_is_idempotent(tmp_path) -> None:
    state, inbox = tmp_path / "state", tmp_path / "inbox"
    body = _csv([("005930", "삼성전자", "7521987", "5846278608", "0.13")])
    _drop(inbox, "KOSPI_20260902.csv", body)
    drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)
    before = ledger_path("20260902", state_dir=state).read_bytes()

    _drop(inbox, "KOSPI_20260902.csv", body)  # owner 가 같은 파일을 또 떨어뜨림
    outcomes = drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)

    assert [o.status for o in outcomes] == ["DUPLICATE"]
    assert outcomes[0].rows_written == 0
    assert ledger_path("20260902", state_dir=state).read_bytes() == before  # 바이트 무변경


def test_conflicting_value_keeps_existing_and_records_both(tmp_path) -> None:
    state, inbox = tmp_path / "state", tmp_path / "inbox"
    _drop(inbox, "KOSPI_20260902.csv", _csv([("005930", "삼성전자", "7521987", "5846278608", "0.13")]))
    drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)

    # 같은 공표일·같은 종목인데 값이 다른 파일(정정본 등) — 덮어쓰지 않는다.
    _drop(inbox, "KOSPI_20260902.csv", _csv([("005930", "삼성전자", "9999999", "5846278608", "0.17")]))
    outcomes = drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)

    assert [o.status for o in outcomes] == ["CONFLICT"]
    assert outcomes[0].conflicts == 1
    payload = json.loads(ledger_path("20260902", state_dir=state).read_text(encoding="utf-8"))
    assert payload["bars"]["005930"][0]["balance_qty"] == 7_521_987.0  # 기존 유지
    conflict = payload["conflicts"][0]
    assert conflict["kept"]["balance_qty"] == 7_521_987.0
    assert conflict["incoming"]["balance_qty"] == 9_999_999.0
    assert conflict["incoming_sha256"]


def test_header_mismatch_is_skipped_with_reason_and_stays_in_inbox(tmp_path) -> None:
    state, inbox = tmp_path / "state", tmp_path / "inbox"
    _drop(
        inbox,
        "KOSPI_20260902.csv",
        _csv([("005930", "삼성전자", "1", "100", "1.00")], header=_HEADER.replace("비중", "비율")),
    )
    outcomes = drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)

    assert outcomes[0].status == "SKIPPED"
    assert "헤더 불일치" in (outcomes[0].reason or "")
    assert not ledger_path("20260902", state_dir=state).exists()  # 조용한 0 대신 미적재
    assert (inbox_krx_short_balance_dir(inbox) / "KOSPI_20260902.csv").exists()  # 사람이 보게 남긴다


def test_filename_contract_violation_is_skipped(tmp_path) -> None:
    state, inbox = tmp_path / "state", tmp_path / "inbox"
    _drop(inbox, "short_balance.csv", _csv([("005930", "삼성전자", "1", "100", "1.00")]))
    outcomes = drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)
    assert outcomes[0].status == "SKIPPED"
    assert "파일명 규약" in (outcomes[0].reason or "")


def test_column_shift_is_caught_by_ratio_selfcheck(tmp_path) -> None:
    """비중이 잔고/상장주식수와 어긋나면 컬럼 배치가 바뀐 파일 — 통째로 거절한다."""
    state, inbox = tmp_path / "state", tmp_path / "inbox"
    rows = [(f"00593{i}", "테스트", "10", "1000", "99.00") for i in range(5)]  # 실제 1.00%
    _drop(inbox, "KOSPI_20260902.csv", _csv(rows))
    outcomes = drain_short_balance_inbox(state_dir=state, inbox_dir=inbox)
    assert outcomes[0].status == "SKIPPED"
    assert "비중 자기검증 실패" in (outcomes[0].reason or "")
    assert not ledger_path("20260902", state_dir=state).exists()


def test_import_uses_default_paths_when_roots_omitted(tmp_path, monkeypatch) -> None:
    """경로 SSOT 회귀 — 기본 루트 해석이 data/inbox·data/state 아래로 떨어진다."""
    monkeypatch.chdir(tmp_path)
    _drop(None, "KOSPI_20260902.csv", _csv([("005930", "삼성전자", "1", "1000", "0.10")]))
    assert (tmp_path / "data/inbox/krx_mdc/short_balance/KOSPI_20260902.csv").exists()
    outcome = import_short_balance_file(
        tmp_path / "data/inbox/krx_mdc/short_balance/KOSPI_20260902.csv"
    )
    assert outcome.status == "IMPORTED"
    assert (
        tmp_path / "data/state/krx_supply_short/short_balance/KR_short_balance_20260902.json"
    ).exists()


# ── provider 판독 ───────────────────────────────────────────────────────────────


def _seed(state, dates: list[tuple[str, str]], symbol: str = "005930") -> None:
    """(공표일, 비중) 목록을 원장에 적재. 잔고 수량은 비중에 비례시킨다."""
    for published_for, ratio in dates:
        payload = _csv([(symbol, "삼성전자", str(int(float(ratio) * 10_000)), "1000000", ratio)])
        path = state / "inbox_tmp"
        path.mkdir(parents=True, exist_ok=True)
        file = path / f"KOSPI_{published_for}.csv"
        file.write_bytes(payload)
        outcome = import_short_balance_file(file, state_dir=state, inbox_dir=state / "inbox_root")
        assert outcome.status == "IMPORTED", outcome


def test_provider_assembles_ascending_series_across_published_dates(tmp_path) -> None:
    state = tmp_path / "state"
    _seed(state, [("20260826", "5.00"), ("20260828", "4.00"), ("20260902", "3.00")])
    provider = KrxShortBalanceProvider(krx_short_balance_ledger_dir(state))

    days = provider.get_short_balances("005930", "20260903")
    assert [d.date for d in days] == ["20260826", "20260828", "20260902"]  # 오름차순
    assert [d.short_ratio_pct for d in days] == [5.0, 4.0, 3.0]
    assert days[-1].balance_qty == 30_000.0


def test_provider_ignores_ledger_after_requested_date(tmp_path) -> None:
    """look-ahead 금지 — 요청 거래일보다 뒤에 공표된 원장은 보이지 않는다."""
    state = tmp_path / "state"
    _seed(state, [("20260826", "5.00"), ("20260902", "3.00")])
    provider = KrxShortBalanceProvider(krx_short_balance_ledger_dir(state))
    assert [d.date for d in provider.get_short_balances("005930", "20260827")] == ["20260826"]


def test_provider_returns_empty_for_uncovered_symbol(tmp_path) -> None:
    state = tmp_path / "state"
    _seed(state, [("20260902", "3.00")])
    provider = KrxShortBalanceProvider(krx_short_balance_ledger_dir(state))
    assert provider.get_short_balances("999999", "20260903") == ()


def test_freshness_live_stale_unsupported(tmp_path) -> None:
    state = tmp_path / "state"
    empty = KrxShortBalanceProvider(krx_short_balance_ledger_dir(state))
    unsupported = empty.freshness("20260905")
    assert unsupported.state == STATE_UNSUPPORTED
    assert unsupported.last_published_for is None
    assert "수동 수집" in (unsupported.reason or "")

    _seed(state, [("20260902", "3.00")])
    provider = KrxShortBalanceProvider(krx_short_balance_ledger_dir(state))
    # 20260902(수) → 20260904(금): 2 거래일 = 정상 T+2 공표 지연
    live = provider.freshness("20260904")
    assert live.state == STATE_LIVE and live.session_gap == 2 and live.is_live
    # 20260902 → 20260908(화): 4 거래일 = 수집 정체
    stale = provider.freshness("20260908")
    assert stale.state == STATE_STALE and stale.session_gap == 4
    assert "20260902" in (stale.reason or "") and not stale.is_live


# ── 소비자 배선 ─────────────────────────────────────────────────────────────────


def test_scan_builder_wires_live_ledger_and_omits_stale(tmp_path, caplog) -> None:
    from stockbot.app.scan.scan_orchestration import _build_short_balance_provider_or_none
    from stockbot.shared.utils.env_loader import Settings

    state = tmp_path / "state"
    settings = Settings({"DATA_STATE_DIR": str(state)}, "test")

    # 원장 부재 = 미주입 + 사유
    with caplog.at_level("WARNING"):
        assert (
            _build_short_balance_provider_or_none(settings, market="KR", trading_date="2026-09-04")
            is None
        )
    assert "short_interest_omitted" in caplog.text

    _seed(state, [("20260826", "5.00"), ("20260902", "3.00")])
    wired = _build_short_balance_provider_or_none(
        settings, market="KR", trading_date="2026-09-04"
    )
    assert wired is not None
    assert wired.get_short_balances("005930", "20260904")

    # 같은 원장이라도 요청일이 멀어지면(수집 정체) 판단 소비를 끊는다
    assert (
        _build_short_balance_provider_or_none(settings, market="KR", trading_date="2026-09-08")
        is None
    )
    # US 스캔은 이 축의 소비자가 아니다
    assert (
        _build_short_balance_provider_or_none(settings, market="US", trading_date="2026-09-04")
        is None
    )


def test_enrich_fires_short_cover_tag_only_with_wired_provider(tmp_path) -> None:
    """LIVE 원장 → SHORT_COVER 발화 · provider 미주입(STALE 로 끊긴 경우) → 무발화."""
    from stockbot.strategies.signals.enrich.flow import TAG_SHORT_COVER, enrich_supply_short

    state = tmp_path / "state"
    # 5일 전 5.0% → 최신 2.0% = 60% 커버(임계 30%)
    _seed(
        state,
        [
            ("20260826", "5.00"),
            ("20260827", "4.50"),
            ("20260828", "4.00"),
            ("20260831", "3.50"),
            ("20260901", "3.00"),
            ("20260902", "2.00"),
        ],
    )
    provider = KrxShortBalanceProvider(krx_short_balance_ledger_dir(state))

    votes = enrich_supply_short("005930", "20260903", short_provider=provider)
    assert [v.engine_name for v in votes] == ["short_interest"]
    assert TAG_SHORT_COVER in votes[0].votes
    assert votes[0].family_scores == {}  # 가중 0 — 랭킹 무영향, 태그만

    assert enrich_supply_short("005930", "20260903", short_provider=None) == []
