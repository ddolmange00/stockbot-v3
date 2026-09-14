"""Order-book imbalance (OBI) pure signal + live provider parse (T4/AB-0002, "OFI" gate).

네트워크 0: compute_obi는 순수, provider는 fake KIS 클라이언트(query) 주입. probe-verified
필드명(bidp_rsqn{i}/askp_rsqn{i}, output1[0] dict, 값=STRING)으로만 parse 검증.
"""
from __future__ import annotations

from types import SimpleNamespace

import pytest

from stockbot.markets.kr.sources.kis_order_book_provider import (
    KisOrderBookProvider,
    _parse_snapshot,
)
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError
from stockbot.strategies.signals.flow_signals.order_book_imbalance import (
    ObiParams,
    OrderBookSnapshot,
    compute_obi,
)

# --------------------------------------------------------------------------- #
# compute_obi (pure)
# --------------------------------------------------------------------------- #

def test_bid_heavy_positive_tag():
    snap = OrderBookSnapshot(bid_sizes=[100, 90, 80, 70, 60], ask_sizes=[10, 9, 8, 7, 6])
    sig = compute_obi(snap)
    assert sig is not None
    assert sig.obi > 0
    assert sig.is_bid_heavy is True
    assert sig.is_ask_heavy is False


def test_ask_heavy_negative_tag():
    snap = OrderBookSnapshot(bid_sizes=[10, 9, 8, 7, 6], ask_sizes=[100, 90, 80, 70, 60])
    sig = compute_obi(snap)
    assert sig is not None
    assert sig.obi < 0
    assert sig.is_ask_heavy is True
    assert sig.is_bid_heavy is False


def test_balanced_book_below_threshold_neither_heavy():
    snap = OrderBookSnapshot(bid_sizes=[100, 100, 100, 100, 100],
                             ask_sizes=[100, 100, 100, 100, 100])
    sig = compute_obi(snap)
    assert sig is not None
    assert sig.obi == 0.0
    assert sig.is_bid_heavy is False
    assert sig.is_ask_heavy is False  # vote() turns this into None (omit)


def test_k_level_summation_correctness_known_values():
    """top-K=5만 합산: L6의 거대 잔량은 무시돼야 한다(부분 합 날조 금지의 역 — 정확히 K개만)."""
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, 5, 9999], ask_sizes=[5, 4, 3, 2, 1, 9999])
    sig = compute_obi(snap, ObiParams(levels=5))
    assert sig is not None
    assert sig.bid_depth == 15.0   # 1+2+3+4+5 (L6=9999 ignored)
    assert sig.ask_depth == 15.0
    assert sig.levels_used == 5
    assert sig.obi == 0.0


def test_k_param_changes_summation():
    snap = OrderBookSnapshot(bid_sizes=[10, 0, 0], ask_sizes=[0, 0, 0])
    # K=1: only L1 → bid 10 / ask 0 → obi = +1
    s1 = compute_obi(snap, ObiParams(levels=1))
    assert s1 is not None and s1.obi == 1.0 and s1.bid_depth == 10.0
    # K=3: still only L1 has volume → same totals, obi +1
    s3 = compute_obi(snap, ObiParams(levels=3))
    assert s3 is not None and s3.bid_depth == 10.0 and s3.ask_depth == 0.0 and s3.obi == 1.0


def test_threshold_param_gates_tag():
    snap = OrderBookSnapshot(bid_sizes=[60, 50, 40, 30, 20], ask_sizes=[40, 30, 20, 10, 5])
    sig_default = compute_obi(snap)            # threshold 0.3
    assert sig_default is not None
    # raise the threshold above the actual obi → neither heavy
    sig_strict = compute_obi(snap, ObiParams(obi_threshold=0.99))
    assert sig_strict is not None
    assert sig_strict.is_bid_heavy is False and sig_strict.is_ask_heavy is False


def test_fewer_than_k_levels_is_none():
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3], ask_sizes=[1, 2, 3])  # only 3 < K=5
    assert compute_obi(snap) is None


def test_zero_total_size_is_none():
    snap = OrderBookSnapshot(bid_sizes=[0, 0, 0, 0, 0], ask_sizes=[0, 0, 0, 0, 0])
    assert compute_obi(snap) is None  # 분모 0 → OBI 미정의


def test_non_finite_size_is_none():
    nan = float("nan")
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, nan], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap) is None
    inf = float("inf")
    snap_inf = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, inf], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap_inf) is None


def test_negative_size_is_none():
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, -5], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap) is None


def test_bool_size_rejected():
    """bool은 int 서브타입 — 잔량으로 들어오면 손상으로 보고 None(타입 위생)."""
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, True], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap) is None


def test_params_validation():
    with pytest.raises(ValueError):
        ObiParams(levels=0)
    with pytest.raises(ValueError):
        ObiParams(levels=11)
    with pytest.raises(ValueError):
        ObiParams(obi_threshold=0.0)
    with pytest.raises(ValueError):
        ObiParams(obi_threshold=1.0)


# --------------------------------------------------------------------------- #
# provider parse (verified field names, injected payload, no network)
# --------------------------------------------------------------------------- #

def _book_payload(bid_size: str, ask_size: str, *, levels: int = 10):
    """probe-verified envelope: output1[0] dict, sizes are STRINGS, bidp_rsqn{i}/askp_rsqn{i}."""
    d: dict[str, str] = {}
    for i in range(1, levels + 1):
        d[f"bidp{i}"] = str(329000 - (i - 1) * 100)   # prices (unused by OBI)
        d[f"askp{i}"] = str(329500 + (i - 1) * 100)
        d[f"bidp_rsqn{i}"] = bid_size
        d[f"askp_rsqn{i}"] = ask_size
    return {"output1": [d]}


def test_parse_verified_fields_string_to_number():
    """Samsung-shape sample: bidp_rsqn1=125911, askp_rsqn1=1672 (strings) → floats."""
    snap = _parse_snapshot(_book_payload("125911", "1672"))
    assert snap is not None
    assert len(snap.bid_sizes) == 10 and len(snap.ask_sizes) == 10
    assert snap.bid_sizes[0] == 125911.0
    assert snap.ask_sizes[0] == 1672.0
    # bid-heavy book → positive obi tag
    sig = compute_obi(snap)
    assert sig is not None and sig.is_bid_heavy is True


def test_parse_output1_as_dict_not_list():
    """stockbot.markets.kr.feed.kis_feed parses both shapes — output1 may be the dict directly."""
    book = _book_payload("10", "5")["output1"][0]
    snap = _parse_snapshot({"output1": book})
    assert snap is not None and len(snap.bid_sizes) == 10


def test_parse_missing_levels_fail_soft_to_none_via_compute():
    """L1-3만 있는 book → 3 levels → compute_obi(K=5) None(missing-level fail-soft)."""
    book = {"output1": [{
        "bidp_rsqn1": "10", "askp_rsqn1": "5",
        "bidp_rsqn2": "10", "askp_rsqn2": "5",
        "bidp_rsqn3": "10", "askp_rsqn3": "5",
    }]}
    snap = _parse_snapshot(book)
    assert snap is not None and len(snap.bid_sizes) == 3
    assert compute_obi(snap) is None  # K=5 not satisfied


def test_parse_non_numeric_size_truncates_book():
    """L3 size가 비숫자 → L1-2까지만 파싱(contiguous top-down) → compute_obi None."""
    book = {"output1": [{
        "bidp_rsqn1": "10", "askp_rsqn1": "5",
        "bidp_rsqn2": "10", "askp_rsqn2": "5",
        "bidp_rsqn3": "??", "askp_rsqn3": "5",
        "bidp_rsqn4": "10", "askp_rsqn4": "5",
        "bidp_rsqn5": "10", "askp_rsqn5": "5",
    }]}
    snap = _parse_snapshot(book)
    assert snap is not None and len(snap.bid_sizes) == 2
    assert compute_obi(snap) is None


def test_parse_missing_output1_is_none():
    assert _parse_snapshot({"rt_cd": "0"}) is None


def test_parse_empty_output1_list_is_none():
    assert _parse_snapshot({"output1": []}) is None


def test_parse_non_dict_row_is_none():
    assert _parse_snapshot({"output1": ["not-a-dict"]}) is None


# --------------------------------------------------------------------------- #
# provider fail-soft / systemic-failure (injected fake client, no network)
# --------------------------------------------------------------------------- #

class _FakeClient:
    """stockbot.shared.kis KisReadOnlyClient 표면 중 provider가 쓰는 부분만(config.tr_ids + query)."""

    def __init__(self, payload=None, *, raise_exc=None):
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(orderbook="FHKST01010200"))
        self._payload = payload
        self._raise = raise_exc
        self.calls = []

    def query(self, *, tr_id, path, params):
        self.calls.append(params)
        if self._raise is not None:
            raise self._raise
        return self._payload


def test_provider_capabilities_advertise_order_book():
    prov = KisOrderBookProvider(_FakeClient(_book_payload("10", "5")))
    assert "order_book" in prov.capabilities
    assert prov.name == "kis_order_book"


def test_provider_calls_orderbook_tr_with_j_market_div():
    client = _FakeClient(_book_payload("125911", "1672"))
    prov = KisOrderBookProvider(client)
    snap = prov.get_order_book("005930")
    assert snap is not None
    assert client.calls[0]["FID_COND_MRKT_DIV_CODE"] == "J"
    assert client.calls[0]["FID_INPUT_ISCD"] == "005930"


def test_provider_fail_soft_on_kis_error_returns_none():
    prov = KisOrderBookProvider(_FakeClient(raise_exc=KisApiError("rate limit")))
    assert prov.get_order_book("005930") is None


def test_provider_fail_soft_on_auth_error_returns_none():
    """KisAuthError(첫 종목 토큰 발급 실패) → None — 전체 스캔 크래시 안 함."""
    prov = KisOrderBookProvider(_FakeClient(raise_exc=KisAuthError("token http 500")))
    assert prov.get_order_book("005930") is None


def test_provider_non_kis_exception_propagates():
    prov = KisOrderBookProvider(_FakeClient(raise_exc=ValueError("wiring bug")))
    with pytest.raises(ValueError):
        prov.get_order_book("005930")


def test_provider_unparseable_envelope_returns_none_not_error():
    """손상 envelope → None(omit), but NOT counted as a systemic error."""
    prov = KisOrderBookProvider(_FakeClient({"rt_cd": "0"}))
    assert prov.get_order_book("005930") is None
    assert prov.had_systemic_failure is False  # parse-None ≠ KIS error


def test_provider_systemic_failure_when_every_fetch_errors():
    prov = KisOrderBookProvider(_FakeClient(raise_exc=KisApiError("endpoint denied")))
    for sym in ("005930", "000660", "035720"):
        assert prov.get_order_book(sym) is None
    assert prov.had_systemic_failure is True
    assert prov.failure_summary == "3/3"


def test_provider_no_systemic_failure_when_all_empty_no_errors():
    prov = KisOrderBookProvider(_FakeClient({"output1": []}))
    for sym in ("005930", "000660"):
        assert prov.get_order_book(sym) is None  # parse-None, not an error
    assert prov.had_systemic_failure is False
    assert prov.failure_summary == "0/2"
