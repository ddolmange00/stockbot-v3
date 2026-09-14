"""KIS 순위 TR provider 단위 테스트 (SH-8.12 그룹 B). 네트워크 0 — client 는 전부 stub.

마지막 클래스(``TestBreadthReplacementIsUnsafe``)는 provider 테스트가 아니라 **판정 근거의 실행
가능한 증거**다: 등락률 순위 30행을 breadth 로 쓰면 왜 조용히 거짓값이 되는지 수치로 고정한다.
"""
from __future__ import annotations

import pytest

from stockbot.market_data.market_context.market_breadth import (
    BreadthMember,
    MarketBreadthParams,
    compute_market_breadth,
)
from stockbot.markets.kr.sources.kis_ranking import (
    FLUCTUATION_RANK_TICKER_KEY,
    FLUCTUATION_RANK_TR_ID,
    VOLUME_RANK_PATH,
    VOLUME_RANK_TICKER_KEY,
    VOLUME_RANK_TR_ID,
    KisRankSnapshot,
    fetch_fluctuation_rank,
    fetch_volume_rank,
    parse_rank_rows,
    realtime_seed_symbols,
)


class _StubClient:
    """KisReadOnlyClient.query 만 흉내내는 stub(네트워크 0). 호출 인자를 기록한다."""

    def __init__(self, payload: object = None, *, raises: Exception | None = None) -> None:
        self._payload = payload
        self._raises = raises
        self.calls: list[dict] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> object:
        self.calls.append({"tr_id": tr_id, "path": path, "params": params})
        if self._raises is not None:
            raise self._raises
        return self._payload


def _volume_payload(tickers: list[str], *, name: str | None = None) -> dict:
    rows: list[dict] = []
    for t in tickers:
        row: dict = {VOLUME_RANK_TICKER_KEY: t}
        if name is not None:
            row["hts_kor_isnm"] = name
        rows.append(row)
    return {"rt_cd": "0", "output": rows}


class TestParseRankRows:
    def test_parses_confirmed_ticker_field(self) -> None:
        """실측 확정 키(mksc_shrn_iscd)로 티커를 읽고 배열 순서를 rank 로 부여한다."""
        snap = parse_rank_rows(
            _volume_payload(["252670", "005930"]),
            ticker_key=VOLUME_RANK_TICKER_KEY,
            tr_id=VOLUME_RANK_TR_ID,
        )
        assert snap.blank_reason is None
        assert [r.ticker for r in snap.rows] == ["252670", "005930"]
        assert [r.rank for r in snap.rows] == [1, 2]
        assert snap.symbols == frozenset({"252670", "005930"})

    def test_reads_name_when_present_else_none(self) -> None:
        """종목명은 실측 확정된 fluctuation 에서만 보장 — 부재 시 None(날조 금지)."""
        with_name = parse_rank_rows(
            {"output": [{FLUCTUATION_RANK_TICKER_KEY: "303030", "hts_kor_isnm": "지니틱스"}]},
            ticker_key=FLUCTUATION_RANK_TICKER_KEY,
            tr_id=FLUCTUATION_RANK_TR_ID,
        )
        assert with_name.rows[0].name == "지니틱스"

        without = parse_rank_rows(
            _volume_payload(["252670"]), ticker_key=VOLUME_RANK_TICKER_KEY, tr_id=VOLUME_RANK_TR_ID
        )
        assert without.rows[0].name is None

    def test_rank_keeps_response_position_when_rows_skipped(self) -> None:
        """손상 행을 걸러도 남은 행의 rank 는 응답 배열 위치를 유지한다(순위 왜곡 방지)."""
        payload = {
            "output": [
                {VOLUME_RANK_TICKER_KEY: "252670"},
                {VOLUME_RANK_TICKER_KEY: "BAD"},      # 6자리 숫자 아님 → skip
                {VOLUME_RANK_TICKER_KEY: "005930"},
            ]
        }
        snap = parse_rank_rows(
            payload, ticker_key=VOLUME_RANK_TICKER_KEY, tr_id=VOLUME_RANK_TR_ID
        )
        assert [(r.ticker, r.rank) for r in snap.rows] == [("252670", 1), ("005930", 3)]

    @pytest.mark.parametrize(
        ("payload", "reason"),
        [
            ({"output": []}, "output_empty"),
            ({"rt_cd": "0"}, "output_missing_or_not_list"),
            ({"output": "nope"}, "output_missing_or_not_list"),
            ("not-a-dict", "payload_not_dict"),
            ({"output": [{"wrong_key": "005930"}]}, "no_valid_rows"),
        ],
    )
    def test_blank_reason_never_silent(self, payload: object, reason: str) -> None:
        """빈 결과는 항상 사유를 동반한다 — 조용한 폴백(거짓 정상) 금지."""
        snap = parse_rank_rows(
            payload,  # type: ignore[arg-type]
            ticker_key=VOLUME_RANK_TICKER_KEY,
            tr_id=VOLUME_RANK_TR_ID,
        )
        assert snap.rows == ()
        assert snap.blank_reason == reason

    def test_ticker_key_is_not_guessed_across_trs(self) -> None:
        """TR 마다 티커 키가 다르다 — 틀린 키로는 행을 만들어내지 않는다(추측 파싱 금지)."""
        snap = parse_rank_rows(
            {"output": [{FLUCTUATION_RANK_TICKER_KEY: "303030"}]},
            ticker_key=VOLUME_RANK_TICKER_KEY,   # 일부러 반대 키
            tr_id=VOLUME_RANK_TR_ID,
        )
        assert snap.rows == ()
        assert snap.blank_reason == "no_valid_rows"


class TestFetch:
    def test_volume_rank_uses_probe_confirmed_tr_and_path(self) -> None:
        client = _StubClient(_volume_payload(["252670"]))
        snap = fetch_volume_rank(client)  # type: ignore[arg-type]
        assert snap.symbols == frozenset({"252670"})
        assert len(client.calls) == 1, "순위 조회는 1콜 고정(rate-limit 앱키 전역)"
        assert client.calls[0]["tr_id"] == VOLUME_RANK_TR_ID
        assert client.calls[0]["path"] == VOLUME_RANK_PATH
        assert client.calls[0]["params"]["FID_COND_MRKT_DIV_CODE"] == "J"

    def test_fluctuation_rank_uses_lowercase_params_as_probed(self) -> None:
        """params 대소문자는 TR 별로 다르다 — 실응답을 받은 조합 그대로 보낸다."""
        client = _StubClient({"output": [{FLUCTUATION_RANK_TICKER_KEY: "303030"}]})
        snap = fetch_fluctuation_rank(client)  # type: ignore[arg-type]
        assert snap.symbols == frozenset({"303030"})
        assert client.calls[0]["tr_id"] == FLUCTUATION_RANK_TR_ID
        assert "fid_cond_mrkt_div_code" in client.calls[0]["params"]

    def test_fetch_does_not_mutate_module_params(self) -> None:
        """호출자가 params dict 를 건드려도 모듈 상수가 오염되지 않는다."""
        client = _StubClient(_volume_payload(["252670"]))
        fetch_volume_rank(client)  # type: ignore[arg-type]
        client.calls[0]["params"]["FID_INPUT_ISCD"] = "MUTATED"
        client2 = _StubClient(_volume_payload(["252670"]))
        fetch_volume_rank(client2)  # type: ignore[arg-type]
        assert client2.calls[0]["params"]["FID_INPUT_ISCD"] == "0000"

    def test_exception_becomes_blank_reason_not_crash(self) -> None:
        """조회 실패는 예외 전파도 조용한 빈 값도 아닌, 사유가 붙은 빈 스냅샷."""
        client = _StubClient(raises=RuntimeError("boom"))
        snap = fetch_volume_rank(client)  # type: ignore[arg-type]
        assert snap.rows == ()
        assert snap.blank_reason == "exception:RuntimeError"


class TestRealtimeSeedSymbols:
    def test_unions_snapshots(self) -> None:
        a = parse_rank_rows(
            _volume_payload(["252670", "005930"]),
            ticker_key=VOLUME_RANK_TICKER_KEY, tr_id=VOLUME_RANK_TR_ID,
        )
        b = parse_rank_rows(
            {"output": [{FLUCTUATION_RANK_TICKER_KEY: "303030"},
                        {FLUCTUATION_RANK_TICKER_KEY: "005930"}]},
            ticker_key=FLUCTUATION_RANK_TICKER_KEY, tr_id=FLUCTUATION_RANK_TR_ID,
        )
        assert realtime_seed_symbols(a, b) == frozenset({"252670", "005930", "303030"})

    def test_failed_snapshot_contributes_nothing(self) -> None:
        ok = parse_rank_rows(
            _volume_payload(["252670"]),
            ticker_key=VOLUME_RANK_TICKER_KEY, tr_id=VOLUME_RANK_TR_ID,
        )
        failed = KisRankSnapshot(rows=(), tr_id=VOLUME_RANK_TR_ID, blank_reason="exception:X")
        assert realtime_seed_symbols(ok, failed) == frozenset({"252670"})

    def test_no_snapshots_is_empty(self) -> None:
        assert realtime_seed_symbols() == frozenset()


class TestBreadthReplacementIsUnsafe:
    """30행 순위로 breadth 를 대체하면 안 되는 이유를 **수치로** 고정한다(SH-8.12 판정 (b) 근거).

    provider 동작 테스트가 아니라 판정의 회귀 가드다 — 누군가 나중에 "KIS 로 breadth 도 대체하자"고
    할 때 이 테스트가 실패 모드를 즉시 보여준다.
    """

    def test_top_gainers_fabricate_permanent_strong_breadth(self) -> None:
        """등락률 상위 30종목은 정의상 전부 advance → ad_ratio 30.0 → STRONG 영구 고정."""
        top_gainers = [
            BreadthMember(symbol=f"{i:06d}", open=100.0, close=110.0, market_cap_krw=1e11)
            for i in range(30)
        ]
        snap = compute_market_breadth(top_gainers)
        assert snap is not None, "30행은 min_members=20 을 넘어 '표본 부족' 가드에 안 걸린다"
        assert snap.decline_count == 0
        assert snap.advance_decline_ratio == 30.0
        assert snap.health == "STRONG"
        assert snap.is_bullish is True

    def test_min_members_guard_does_not_catch_30_rows(self) -> None:
        """min_members 기본값이 20 이라 30행은 fail-loud 없이 통과한다(조용한 거짓값의 경로)."""
        assert MarketBreadthParams().min_members == 20
        assert MarketBreadthParams().min_members < 30

    def test_whole_tape_gives_a_different_verdict_on_same_day(self) -> None:
        """같은 날 전체 tape 는 WEAK 인데 상위 30행만 보면 STRONG — 표본이 결론을 뒤집는다."""
        whole_tape = (
            [BreadthMember(symbol=f"A{i:05d}", open=100.0, close=110.0, market_cap_krw=1e11)
             for i in range(30)]
            + [BreadthMember(symbol=f"D{i:05d}", open=100.0, close=90.0, market_cap_krw=1e11)
               for i in range(200)]
        )
        broad = compute_market_breadth(whole_tape)
        assert broad is not None
        assert broad.health == "WEAK"

        narrow = compute_market_breadth(whole_tape[:30])   # 상승 상위 30행만
        assert narrow is not None
        assert narrow.health == "STRONG"
        assert broad.health != narrow.health
