

def test_ohlcv_issue_tolerates_one_ulp_adjustment_drift_but_rejects_real_range_violations():
    """W6-f: 소급조정 부동소수 곱이 만든 1 ULP 이탈은 봉을 버리지 않고, 진짜 모순은 계속 거부한다."""
    from stockbot.shared.contracts.daily_bar import ohlcv_issue_values

    low = 12.345678
    close_below_low_by_ulp = low - 4e-16          # 실측 계열: close 가 low 를 ~4e-16 밑돈다
    assert ohlcv_issue_values(12.5, 12.9, low, close_below_low_by_ulp, 1000) is None
    # 고가주에서도 상대 허용오차가 작동한다(절대 epsilon 이면 무력).
    assert ohlcv_issue_values(4321.0, 4400.0, 4300.0, 4300.0 - 4300.0 * 5e-13, 10) is None
    # 진짜 모순(1틱 이상)은 그대로 거부.
    assert ohlcv_issue_values(12.5, 12.9, low, low - 0.01, 1000) == "OHLC_RANGE_IMPOSSIBLE"
    assert ohlcv_issue_values(12.5, 12.0, 12.1, 12.05, 1000) == "OHLC_RANGE_IMPOSSIBLE"
