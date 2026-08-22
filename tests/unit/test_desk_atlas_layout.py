from pathlib import Path

_HTML = (
    Path(__file__).resolve().parents[2] / "dashboard" / "templates" / "desk.html"
).read_text(encoding="utf-8")


def test_desk_uses_atlas_flat_shell_and_responsive_information_plane() -> None:
    for contract in (
        ".atlas-surface{",
        ".atlas-grid-3{",
        ".atlas-grid-2{",
        ".atlas-focus-grid{",
        ".atlas-market-board{",
        ".atlas-dual-sector{",
        ".atlas-news-columns{",
        ".atlas-pane+.atlas-pane{border-left:1px solid var(--border)}",
        ".atlas-heat{",
        ".atlas-flow-row{",
        "@media (max-width:760px)",
    ):
        assert contract in _HTML
    assert "--radius:0px" in _HTML
    assert ".navitem .glyph{display:none}" in _HTML


def test_briefing_today_matches_atlas_information_order() -> None:
    start = _HTML.index("function renderBrief(s)")
    render = _HTML[start : _HTML.index("</script>", start)]
    today = render[render.rindex("  } else {") :]
    expected = (
        "atlasGlobalMarketCard(s)",
        "atlasWatchEventCard(s)",
        "atlasCandidateCard(s)",
        "atlasDualSectorCard(s)",
        "atlasFlowCard(s)",
        "atlasMacroCard(s)",
        "atlasCalendarCard(s)",
        "atlasTokenCard(s)",
    )
    positions = [today.index(token) for token in expected]
    assert positions == sorted(positions)
    assert 'class="atlas-house"' in _HTML
    assert "야간 · 정규 종료 후에만 전면 표시" in _HTML
    assert "벤치마크 레이스 · 보조 근거" in _HTML


def test_briefing_lenses_share_one_accessible_atlas_shell() -> None:
    assert 'role="tablist" aria-label="브리핑 보기"' in _HTML
    assert 'class="atlas-surface" aria-label="주식 브리핑"' in _HTML
    for label in (
        "오늘",
        "지표 해석",
        "뉴스",
        "인물 레이더",
        "큰손·지분",
        "대표주·예보",
        "연계 아이디어",
        "흐름",
        "리서치",
    ):
        assert label in _HTML
    assert "['explore','종목 탐색']" not in _HTML
    assert "briefLensNav(s)" in _HTML


def test_briefing_unifies_indices_and_labels_market_observation_time_in_kst() -> None:
    assert "function atlasGlobalMarketCard(s)" in _HTML
    assert 'aria-label="국내와 미국 통합 지수"' in _HTML
    assert "function fmtKstStamp(value)" in _HTML
    assert "timeZone:'Asia/Seoul'" in _HTML
    assert "market_data_at_utc" in _HTML
    assert "KIS 장중 관측" in _HTML and "KIS 마지막 관측" in _HTML
    assert "완료 종가" in _HTML
    start = _HTML.index("function renderBrief(s)")
    render = _HTML[start : _HTML.index("</script>", start)]
    today = render[render.index("} else {") :]
    assert "atlasGlobalMarketCard(s)" in today
    assert "atlasUsCard(s)" not in today


def test_briefing_has_dual_market_sector_heatmap_without_false_market_cap_area() -> None:
    body = _HTML[_HTML.index("function atlasDualSectorCard(s)") :]
    assert "국장 섹터" in body and "미장 섹터 ETF" in body
    assert "sectors_live" in body and "sector_rs" in body
    assert "면적은 시가총액 비중이 아님" in body
    assert "SOURCE_DATE_MISMATCH" in body
    assert "가격과 수급 기준일이 달라" in body


def test_news_lens_and_watchlist_consume_saved_news_with_ai_interpretation() -> None:
    for contract in (
        "function marketNewsRows(s)",
        "function atlasNewsCard(s)",
        "function latestNewsFor(code,s)",
        "s.kr_market_news",
        "국장 시장 영향 피드",
        "interpretation",
        "kr_news_notes",
        "news_notes",
        "최근 관련 뉴스",
        "AI 해석",
    ):
        assert contract in _HTML
    watch = _HTML[_HTML.index("function atlasWatchEventCard(s)") :]
    assert "marketNewsRows(s).forEach" in watch
    assert "latestNewsBySymbol[String(r.symbol||'')]" in watch
    assert "공시→최근 관련 뉴스→당일 변동" in watch


def test_metric_lens_surfaces_us_earnings_estimates_and_honest_kr_gap() -> None:
    body = _HTML[_HTML.index("function atlasEarningsExpectationsCard(s)") :]
    assert "eps_estimate" in body and "revenue_estimate" in body
    assert "fmtBigUSD" in body
    assert "실적 컨센서스 미수집" in body
    assert "예상 숫자를 만들지 않습니다" in body


def test_briefing_uses_completed_session_and_does_not_clamp_house_view() -> None:
    assert "briefing_session" in _HTML
    assert "LATEST_COMPLETED_KR_SESSION" not in _HTML  # producer contract, not a UI literal
    assert ".atlas-house .judge .line{display:block" in _HTML
    assert "이전 Advisor 문장은 최신 장마감과 충돌해 제외" in _HTML
    assert "function thesisNamedPct(text,label)" in _HTML
    assert "Math.abs(kp-close.kospiPct)>0.05" in _HTML
    assert "Math.abs(kd-close.kosdaqPct)>0.05" in _HTML


def test_research_and_decision_context_lenses_render_real_readers() -> None:
    assert "researchLoungeCard()" in _HTML
    assert "fetch('/api/reports/library')" in _HTML
    assert "왜 중요한가" in _HTML and "한국시장 전달 경로" in _HTML
    assert "우호 확인 조건" in _HTML and "부담·무효 조건" in _HTML
    assert "socialRadarPriorityCard(s)" in _HTML
    assert "영문 원제·수집 내용·공식 링크" in _HTML
    assert "whaleEventLabel" in _HTML


def test_company_research_keeps_last_ai_summary_visible_during_refresh() -> None:
    assert "['research','카이브로스 리서치'],['sum','요약']" in _HTML
    assert "if(k==='research') return companyResearchTabHtml" in _HTML
    assert "(an?companyResearchCard(code,an):'')+chartCard" not in _HTML
    assert "'<div class=\"col\">'+chartCard+reportCard" in _HTML
    assert "이전 분석 AI 요약 · 최신 CompanyAnalysis 반영 중" in _HTML
    assert "최신 분석으로 AI 요약 갱신 중 · 아래는 이전 분석 기준" in _HTML
    assert "fetch('/api/stock/research/cached?symbol='" in _HTML
    assert "x.d&&x.d.ok&&x.d.stale" in _HTML
    assert "이전 분석 AI 요약 · 최신 CompanyAnalysis 반영 중" in _HTML
    refresh = _HTML[_HTML.index("if(!skipAutoRefresh){") :]
    assert refresh.index("requestCompanyResearch(code,false)") < refresh.index(
        "requestAnalysis(code)"
    )
    assert "function analysisNeedsRefresh(an)" in _HTML
    assert "var view=an.full||an.quick||an" in _HTML
    assert "if(analysisNeedsRefresh(an)) requestAnalysis(code)" in _HTML


def test_desk_boot_and_poll_use_lightweight_surface_projection() -> None:
    assert _HTML.count("fetch('/api/desk/surface')") == 3


def test_watchlist_separates_registration_return_from_today_move() -> None:
    assert '<th class="num">등록일 대비</th><th class="num">오늘</th>' in _HTML
    assert "function watchRegistrationPctHtml" in _HTML
    assert "function watchTodayPctHtml" in _HTML
    assert "등록 당시 캡처가부터 현재까지의 누적 변화" in _HTML
    assert "관심종목 전수 시세는 KIS 멀티시세로 15초마다 갱신" in _HTML
    assert "if(value==null&&q&&!isExpectedSessionReference(q))" in _HTML
    refresh = _HTML[_HTML.index("function refreshSnap()") : _HTML.index("function setupPagePoll()")]
    assert "Promise.all([" in refresh and "loadQuotes()" in refresh


def test_briefing_watchlist_numeric_headers_align_with_fixed_columns() -> None:
    assert ".watch-focus-table{table-layout:fixed;min-width:920px}" in _HTML
    assert ".watch-focus-table th.num,.watch-focus-table td.num{text-align:right}" in _HTML
    assert '<th class="num">현재가</th><th class="num">등록일 대비</th>' in _HTML
    assert '<th class="num">오늘</th><th class="event">이벤트 메모</th>' in _HTML
    assert "NXT 체결 없음 · 정규장 종가 참고" in _HTML
    assert "'NXT_REFERENCE'].indexOf(q.session)>=0" in _HTML


def test_us_active_session_without_a_print_is_a_neutral_close_reference() -> None:
    assert "function isExpectedSessionReference(q)" in _HTML
    assert "function quoteReferenceSessionName(q)" in _HTML
    assert "function quoteReferenceLabel(q)" in _HTML
    for label in (
        "프리 체결 없음",
        "체결 없음 · 전일 정규장 종가 참고",
        "신규 체결 대기",
        "체결 시 자동 전환",
    ):
        assert label in _HTML
    assert "failure&&failure.code!=='NO_TRADE_THIS_SESSION'" in _HTML
    assert "referenceWaiting&&failure.code==='SESSION_MISMATCH'" in _HTML


def test_briefing_surfaces_fast_watchlist_disclosures_with_interpretation_and_sources() -> None:
    assert "function atlasWatchEventCard(s)" in _HTML
    assert "watchlist_disclosures" in _HTML
    assert "function disclosureAlertCount(s)" in _HTML
    assert "공시 '+fmtNum(filingRecent)" in _HTML
    assert "관심종목 · 오늘 볼 것" in _HTML
    assert "openDisclosureModal" in _HTML
    assert "공시 제목은 요약 팝업" in _HTML
    assert "공식 원문 ↗" in _HTML
    render = _HTML[_HTML.index("function renderBrief(s)") :]
    assert render.index("atlasWatchEventCard(s)") < render.rindex("atlasDualSectorCard(s)")


def test_disclosure_drilldown_merges_fast_feed_and_analysis_into_paged_master_detail() -> None:
    assert "['disc','공시']" in _HTML
    assert "function analysisDisclosureRows(code, full)" in _HTML
    assert "fastDisclosuresFor(code)" in _HTML
    assert "mergeDisclosurePair" in _HTML
    assert "접수일 내림차순 · 10건씩" in _HTML
    assert 'class="filing-workspace"' in _HTML
    assert "function discGoPage(page)" in _HTML
    assert "function selectDisclosure(key)" in _HTML
    assert "공시 내용 · 원문 추출" in _HTML
    assert "AI 한국어 요약" in _HTML
    assert "방향성 가설" in _HTML
    assert "종목분석에서 자세히 →" in _HTML
    assert "소유구조·기관보유·뉴스 보조정보" in _HTML
