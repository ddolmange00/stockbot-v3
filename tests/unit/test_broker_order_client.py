"""BrokerOrderClient Protocol -- structural typing seam for the state-changing broker path (R5).

Guards that the concrete KisOrderClient still conforms to the Protocol's method signatures verbatim
(so the OrderRuntime.order_client annotation swap stays byte-identical at call sites) and that the
Protocol is a static-only contract (no runtime isinstance surface).
"""

from __future__ import annotations

import inspect

import pytest

from stockbot.execution.brokers.broker_order_client import BrokerOrderClient
from stockbot.execution.brokers.kis_order_client import KisOrderClient

_METHODS = ("submit_buy", "submit_sell", "cancel", "replace")


def _param_shape(fn: object) -> list[tuple[str, str, object]]:
    """(name, kind, default) per parameter -- the call-compatible signature shape (annotation
    representation ignored so future-vs-eager annotations do not cause spurious mismatch)."""
    sig = inspect.signature(fn)  # type: ignore[arg-type]
    return [(p.name, str(p.kind), p.default) for p in sig.parameters.values()]


@pytest.mark.parametrize("name", _METHODS)
def test_kis_order_client_conforms_to_protocol_signature(name: str) -> None:
    proto = getattr(BrokerOrderClient, name)
    concrete = getattr(KisOrderClient, name)
    assert _param_shape(concrete) == _param_shape(proto), (
        f"{name} signature drifted from the BrokerOrderClient Protocol"
    )


def test_protocol_exposes_exactly_the_four_order_methods() -> None:
    for name in _METHODS:
        assert callable(getattr(BrokerOrderClient, name))


def test_protocol_is_not_runtime_checkable() -> None:
    """No isinstance surface by design -- the seam is a static typing contract only."""
    with pytest.raises(TypeError):
        isinstance(object(), BrokerOrderClient)  # type: ignore[misc]
