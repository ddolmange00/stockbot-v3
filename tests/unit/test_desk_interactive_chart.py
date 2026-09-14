from pathlib import Path

_HTML = Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"


def test_analysis_chart_prefers_lightweight_charts_and_keeps_an_internal_canvas_fallback() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "lightweight-charts" in html
    assert 'id="tvChart"' in html
    assert 'id="cvChart" hidden' in html
    assert "#cvChart[hidden]{display:none;}" in html
    assert "LightweightCharts.createChart" in html
    assert "addCandlestickSeries" in html
    assert "addHistogramSeries" in html
    assert "handleScroll" in html and "handleScale" in html


def test_analysis_chart_falls_back_to_saved_candles_when_the_cdn_renderer_is_missing() -> None:
    html = _HTML.read_text(encoding="utf-8")
    start = html.index("function drawAnalysisChart(data)")
    body = html[start : html.index("function updateInteractiveBar", start)]

    assert "drawInteractiveChart('tvChart',data)" in body
    assert "catch(e){ error=e; destroyInteractiveChart(); }" in body
    assert "fallback.hidden=false" in body
    assert "drawStockChart('cvChart','cvTooltip',data)" in body
    assert "내장 차트로 표시 중" in body
    assert 'id="chartRendererNote" role="status"' in html

    live = html[html.index("function refreshLiveAnalysisChart(code)") :]
    live = live[: live.index("function startLiveChartPoll", 1)]
    assert "fallback&&!fallback.hidden&&_lwcLastData" in live
    assert "Object.assign({},_lwcLastData,{candles:merged})" in live


def test_analysis_chart_preserves_overlays_and_consumes_guarded_live_bars() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "assembleLevels" in html and "assemblePlan" in html and "assembleAvgLines" in html
    assert "createPriceLine" in html
    assert "/api/stock/chart/live" in html
    assert ".update(" in html
    assert "d.series.freshness" in html
    assert "_liveChartSignature" in html
    assert "canIncrement" in html
    assert "complete" in html


def test_each_minute_button_requests_its_exact_persisted_interval_and_revision() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "var dataTF=minuteTF(_chartTF)?_chartTF:'1d'" in html
    assert "ms2.intraday_bar_revisions" in html
    assert "intradayPins[_chartTF]" in html
    assert "&interval='+encodeURIComponent(dataTF)" in html
    assert "mergeChartCandles(_lwcBaseCandles,live)" in html
    assert "_chartTF==='15m'?_lwcBaseCandles.slice():[]" not in html


def test_chart_uses_latest_durable_pointer_and_keeps_decision_revision_separate() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "/api/stock/chart/latest?market=" in html
    assert "decision_bar_set_id" in html
    assert "is_newer_than_decision" in html
    assert "최신 표시봉(판단 revision과 분리)" in html
    assert "function exactFallback" in html


def test_daily_weekly_and_monthly_charts_append_new_regular_session_partial_bar() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "function resampleLiveDaily" in html
    assert "session||'REGULAR'" in html
    assert "String(c.time)>lastDurable" in html
    assert "resampleCandles(mergeChartCandles(_lwcSourceCandles,live),_chartTF)" in html
    assert "if(!minuteTF(_chartTF)" not in html


def test_chart_hover_shows_exchange_local_date_time_and_ohlcv() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert 'id="cvTooltip"' in html
    assert "subscribeCrosshairMove" in html
    assert "if(tip) tip.style.display='none'" in html
    assert "typeof param.time==='string'" in html
    assert "lwcFormatInTz(param.time,exchangeTz" in html
    for label in ("시 ", " 고 ", " 저 ", " 종 ", "거래량"):
        assert label in html


def test_chart_offers_one_five_fifteen_minute_and_visual_only_tradingview_reference() -> None:
    html = _HTML.read_text(encoding="utf-8")
    for token in ("['1m','1분']", "['5m','5분']", "['15m','15분']"):
        assert token in html
    assert "TradingView 참고" in html
    assert "표시 전용" in html


def test_selecting_a_stock_requests_analysis_unless_fresh() -> None:
    # 계약: 선택 시 분석이 없거나(pit_cutoff 미상 포함) 15분보다 낡았으면 재분석을 요청한다.
    # 신선(<15분) 분석은 재요청하지 않는다 — 무조건 재요청하던 구 계약은 폐기.
    html = _HTML.read_text(encoding="utf-8")
    assert "function openAnalysis(code, skipAutoRefresh, loaded)" in html
    assert "function analysisNeedsRefresh(an)" in html
    assert "if(!an) return true" in html
    assert ">15*60*1000" in html
    assert "if(analysisNeedsRefresh(an)) requestAnalysis(code)" in html
    assert "if(!an) requestAnalysis(code)" not in html
    assert "최신 데이터 갱신 중" in html


def test_analysis_polling_waits_for_the_exact_new_job_receipt() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "pollAnalysis(code, d.request_id, 0)" in html
    assert "function pollAnalysis(code, requestId, tries)" in html
    assert "jobs[i].request_id===requestId" in html
    assert "job.status==='SUCCEEDED'" in html
    assert "job.status==='FAILED'" in html
    assert "latest.analysis_id===job.analysis_id" in html
    assert "latest.revision===job.analysis_revision" not in html
    assert "openAnalysis(code, true)" in html


def test_quote_header_renders_only_active_session_and_latest_regular_close() -> None:
    html = _HTML.read_text(encoding="utf-8")
    for label in ("데이", "프리", "정규", "애프터", "전일 종가 대비", "전일 종가"):
        assert label in html
    assert "renderSessionQuoteLadder" not in html
    assert "activeQuoteChangePct" in html
    assert "quoteBasisClose" in html
    assert "quoteRegularStats" in html
    assert "PREVIOUS_REGULAR" in html
    assert "정규장 종가" in html
    assert "regular.changePct" in html
    head = html[html.index("function openAnalysis(code, skipAutoRefresh, loaded)"):]
    head = head[:head.index("var actions=")]
    assert "분석 시점" not in head
    assert "ms.price" not in head
    assert "전일 종가 미확보" in html


def test_closed_quote_labels_latest_close_and_keeps_previous_close_as_basis() -> None:
    html = _HTML.read_text(encoding="utf-8")
    start = html.index("function renderQuoteHeader(code)")
    body = html[start:start + 4000]

    assert "fmtPrice(q.price,q.market)" in body
    assert "regular.changePct" in body
    assert "regular.previousClose" in body
    assert "전일 종가 <b" in body
    assert "등락률 미확보" in body


def test_shadcn_inspired_surface_tokens_are_consistent() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "--bg-app: #09090b" in html
    assert "--bg-surface: #18181b" in html
    assert "--border: #29292e" in html
    assert "--radius: 14px" in html
    assert ".quote-live-row" in html


def test_chart_prior_close_prefers_live_quote_over_stale_scan_key_levels() -> None:
    """스캔 prior_close 는 스캔일 기준이라 헤더 전일종가와 어긋날 수 있다 — 라이브 시세 분모 우선.

    NXT·NXT 마감 세션의 분모는 당일 정규장 종가라 '전일종가' 고정 라벨이 거짓이 된다
    (2026-08-26 실사고) — 라벨은 세션에 따라 갈린다."""
    html = _HTML.read_text(encoding="utf-8")
    start = html.index("function assembleLevels")
    body = html[start:start + 4200]
    assert "quoteBasisClose(q)" in body
    assert "시세 전일종가" in body and "시세 정규장종가" in body
    # 전일 기준은 스캔 단독 경로가 아니라 공통 우선순위 블록에서 붙인다.
    assert "lv(kl.prior_close,'전일종가'" not in body
    assert "lv(priorClose,basisIsRegularClose?'정규장종가':'전일종가'" in body
    # NXT 마감 행은 공식 전일 종가(prev_close)를 별도 레벨로 함께 그린다.
    assert "q.session==='NXT_CLOSE'&&q.prev_close!=null" in body


def test_quote_header_refreshes_faster_than_marker_ttl() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "_quoteRefreshTimer" in html
    assert "}, 5000);" in html
    assert "}, 30000);" in html  # marker TTL renewal remains independent


def test_live_chart_asof_is_replaced_not_appended_forever() -> None:
    html = _HTML.read_text(encoding="utf-8")
    assert "_chartBaseAsOfText" in html
    assert "asEl.textContent=_chartBaseAsOfText+' · 확장/실시간 '" in html
    assert "asEl.textContent=(asEl.textContent||'')+' · WS '" not in html
