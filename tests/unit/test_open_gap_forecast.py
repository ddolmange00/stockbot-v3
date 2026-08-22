from trade.observe.providers.open_gap_forecast import OpenGapModel, forecast_next_open


def _model(n_train: int = 120) -> OpenGapModel:
    return OpenGapModel(
        weights={"KORU": 0.25, "NQ": 0.4, "SMSN": 0.1},
        intercept=0.0,
        residual_q20=-0.4,
        residual_q80=0.5,
        training_end_session="20260820",
        n_train=n_train,
    )


def test_gap_forecast_drops_stale_and_extreme_proxy_inputs() -> None:
    out = forecast_next_open({
        "KORU": {"return_pct": 3.0, "age_s": 60, "quality": "OK"},
        "NQ": {"return_pct": 0.4, "age_s": 60, "quality": "OK"},
        "SMSN": {"return_pct": 80.0, "age_s": 60, "quality": "THIN_BOOK"},
    }, _model())

    assert "SMSN" in out["excluded_inputs"]
    assert out["status"] == "OBSERVED"
    assert out["authority"] == "OBSERVE_ONLY"


def test_missing_independent_groups_and_small_sample_are_honest() -> None:
    only_index = {"NQ": {"return_pct": 0.4, "age_s": 60, "quality": "OK"}}
    assert forecast_next_open(only_index, _model())["status"] == "UNAVAILABLE_INSUFFICIENT_INPUTS"
    assert forecast_next_open(only_index, _model(59))["status"] == "INSUFFICIENT_SAMPLE"
