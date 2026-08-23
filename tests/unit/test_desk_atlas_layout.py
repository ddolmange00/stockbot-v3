from pathlib import Path

_HTML = (
    Path(__file__).resolve().parents[2] / "dashboard" / "templates" / "desk.html"
).read_text(encoding="utf-8")


def _fn(name: str) -> str:
    """desk.html 인라인 JS 의 최상위 ``function <name>(`` 한 개 본문(다음 최상위 함수 직전까지).

    파일 전체 grep 은 다른 카드의 문자열에 걸려 통과·실패가 둘 다 거짓이 된다 — 검사 단위를
    함수로 좁힌다. 함수가 사라지면(이름 변경·삭제) 그 자체가 회귀이므로 실패시킨다."""
    start = _HTML.index(f"\nfunction {name}(")
    end = _HTML.index("\nfunction ", start + 1)
    return _HTML[start:end]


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
    # 통합 지수판이 미국 축을 흡수했으므로 별도 미국 레인 카드는 함수째 없다(호출부 0 = dead code).
    assert "atlasUsCard" not in _HTML
    # 같은 이유로 atlasDualSectorCard 의 별칭 래퍼도 남기지 않는다.
    assert "atlasSectorCard" not in _HTML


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


def test_blank_paths_carry_the_section_error_instead_of_calling_failure_absence() -> None:
    """섹션이 BROKEN 이면 blankBlock 이 그 사유(error)를 그대로 내야 한다.

    error 를 빼고 blank_reason 만 넘기면 저장소 판독 실패가 "아직 없음"으로 둔갑한다
    (producer 계약: surface_export._read_macro_release_analysis/_read_public_figure_posts 는
    실패 시 status=BROKEN·error 문자열을 싣는다)."""
    for name in (
        "economicInterpretationCard",
        "publicRadarBlank",
        "openGapForecastCard",
        "linkedIdeasCard",
        "researchLoungeCard",
    ):
        body = _fn(name)
        assert "error:" in body, f"{name} 의 blank 이 섹션 error 를 버린다"
    # 섹션 객체를 통째로 버리던 두 자리 — 사유·health·as-of 가 전부 소실됐다.
    assert "blankBlock({}," not in _HTML
    # 레이더 두 카드는 같은 사유·오류를 말한다(사유 계산이 한 곳).
    for name in ("socialRadarCard", "socialRadarPriorityCard"):
        assert "blankBlock(publicRadarBlank(s)" in _fn(name), f"{name} 이 사유를 따로 만든다"
    news = _fn("atlasNewsCard")
    assert "krNews.blank_reason" in news and "failed_topics" in news
    assert "blankBlock(sec,empty)" in news
    # 사유와 오류가 둘 다 있으면 오류 문자열을 색으로만 암시하지 않고 함께 렌더한다.
    blank = _fn("blankBlock")
    assert "err&&blankReason" in blank and "오류 · " in blank


def test_ownership_radar_shows_partial_degradation_even_when_rows_exist() -> None:
    """파생 프록시 축이 죽어도 원주 공시 행은 남는다 — 그때 PARTIAL/error 를 숨기면
    표가 "전부 관측됨"인 척한다(stock_ownership_radar.py 는 status=PARTIAL + error 를 싣는다)."""
    note = _fn("whaleDegradedNote")
    assert "PARTIAL" in note and "sec.error" in note
    for name in ("stockWhaleCard", "ownershipInterpretationCard"):
        assert "whaleDegradedNote(sec)" in _fn(name), f"{name} 이 섹션 결손을 숨긴다"


def test_open_gap_forecast_shows_excluded_inputs_and_model_error() -> None:
    """예보 숫자만 내고 버린 입력·모델 오차를 감추면 남은 입력으로 만든 값이 전량 입력인 척한다."""
    body = _fn("openGapForecastCard")
    for contract in (
        "excluded_inputs",
        "gapExcludeKo",
        "walk_forward_mae",
        "direction_hit_rate",
        "model_version",
        "제외 입력",
        "워크포워드 MAE",
        "방향 적중률",
    ):
        assert contract in body, f"갭 예보 카드가 {contract} 를 소비하지 않는다"
    # 검증 지표가 스냅샷에 없을 때 0 으로 강등하지 않고 "확인 불가"로 말한다.
    assert "스냅샷에 없습니다" in body
    assert "f.n_train||0" not in body, "표본 수 결측을 0 으로 강등한다"
    exclude = _fn("gapExcludeKo")
    for reason in ("MISSING", "STALE", "EXTREME_RETURN", "QUALITY_", "INVALID_RETURN"):
        assert reason in exclude, f"제외 사유 {reason} 를 통역하지 않는다"


def test_ownership_and_gap_cards_use_the_shared_formatters() -> None:
    """포맷터 SSOT — 카드가 직접 Math.round·문자열 '%' 를 조립하면 표기가 갈린다."""
    whale = _fn("stockWhaleCard")
    assert "Math.round(p.notional_long_ratio*100)" not in whale
    assert "fmtFracPct(p.notional_long_ratio" in whale
    assert "'$'+fmtNum(p.net_notional_usd)" not in whale
    assert "fmtBigUSD(p.net_notional_usd)" in whale
    gap = _fn("openGapForecastCard")
    assert "+'%'" not in gap, "갭 예보 카드가 % 를 직접 붙인다"
    assert "fmtPct(f.interval_low" in gap and "fmtPct(f.interval_high" in gap


def test_mixed_market_tables_color_rows_by_underlying_market() -> None:
    """국장 perp 와 미장 xStock 이 한 표에 섞이는 자리는 행마다 색 관례를 갈라야 한다.

    국장 = 한국식(빨강↑) · 미장 = 서양식(초록↑). 표 전체에 clsOf/pct 를 쓰면 미장 행의 색이
    정반대 뜻이 된다."""
    assert "function marketPct(v, market)" in _HTML
    for name in ("tokenizedMarketsCard", "atlasTokenCard"):
        body = _fn(name)
        assert "marketPct(" in body, f"{name} 이 행별 시장 분기를 하지 않는다"
        assert "clsOf(r.change_24h_pct)" not in body, f"{name} 이 미장 행에 국장 색을 쓴다"
        assert "underlying_market==='KR'" in body
    # 통합 지수 보드는 행마다 market 인자로 갈린다(구 KPI 스트립 briefStrip 은 2026-08-23 삭제).
    row = _fn("atlasIndexRow")
    assert "market==='US'?usPct(change):pct(change)" in row


def test_new_panel_titles_are_reachable_as_headings() -> None:
    """카드 밖 패널 제목도 heading 으로 노출한다(시각 태그는 그대로 <b> 라 스타일 무변화).

    cardT 제목이 aria-level 2 이므로 카드 **안**의 패널 제목은 3, 카드 밖(렌즈 본문 직속)은 2."""
    for name, level, titles in (
        ("atlasGlobalMarketCard", "2", ("국내 지수", "미국 지수 · ETF 프록시")),
        ("atlasDualSectorCard", "3", ("국장 섹터", "미장 섹터 ETF")),
        ("atlasEarningsExpectationsCard", "3", ("미국 예상 실적", "국내 추정 발표일")),
    ):
        body = _fn(name)
        for title in titles:
            marker = f'<b role="heading" aria-level="{level}">{title}</b>'
            assert marker in body, f"{name} 의 {title} 제목이 heading 이 아니다"
    news = _fn("atlasNewsCard")
    assert '<b role="heading" aria-level="2">\'+esc(label)+\'</b>' in news
    for title in ("국장 · 관심종목 뉴스", "미장 · 시장 영향 뉴스"):
        assert f"col('{title}'" in news


def test_watchlist_rows_carry_their_own_collected_news() -> None:
    """관심종목 뉴스는 시장 피드가 아니라 종목 전용 수집(watchlist_news.v1)에서 온다.

    화면 3면(관심종목 표·브리핑 관심종목 카드·홈 미니카드)이 같은 판독기를 쓰고, 링크·문자열은
    esc/httpsHref 를 통과하며, 섹션 결손은 숨기지 않고 사유 한 줄로 말한다."""
    assert "function watchlistNewsMap(s)" in _HTML
    assert "s.watchlist_news" in _HTML
    line = _fn("watchlistNewsLine")
    assert "httpsHref(item&&item.url)" in line and "esc((item&&item.title)||'')" in line
    assert "fmtAgo(item.published_at)" in line
    assert 'rel="noopener noreferrer"' in line

    watch = _fn("renderWatch")
    assert '<th class="l">관련 뉴스</th>' in watch
    assert "watchlistNewsCell(s,r.symbol,2)" in watch
    # US 종목도 같은 셀을 쓴다(Finnhub 배선 — 구 '미지원' 하드코딩은 폐기, 결손은 셀이 — 처리).
    assert "미지원" not in watch
    assert "watchlistNewsBlankNote(s)" in watch

    blank = _fn("watchlistNewsBlankNote")
    assert "wn.blank_reason" in blank and "wn.error" in blank and "failed_symbols" in blank

    card = _fn("atlasWatchEventCard")
    assert "watchlistNewsItems(s,r.symbol,1)" in card
    # 전용 수집이 없을 때만 기존 시장·분석 저장 피드로 내려간다(구 경로 보존).
    assert "latestNewsBySymbol[String(r.symbol||'')]" in card

    mini = _fn("watchMiniCard")
    assert "watchlistNewsItems(s,r.symbol,1)" in mini and "watchlistNewsLine(head)" in mini
    # 헤드라인은 종목명보다 작은 보조선이다(카드 제목 > 본문 위계 유지).
    assert ".wl-news-line{font-size:var(--fs-xs)" in _HTML


def test_source_health_is_consumed_by_the_system_control_view() -> None:
    """소스 헬스(desk_source_health.v1)는 생산만 되고 화면 소비자가 0 이었다(§3-O 생산자→소비자).

    관제 카드는 신선도 카드 **바로 아래**에 두고(같은 질문의 거친 답·세부 답), 평시에는 한 줄
    요약으로 접고 문제 소스만 편다. 분류(data_bearing)는 서버 판정 직독이다."""
    assert "function sourceHealthCard(s)" in _HTML
    assert "sourceHealthCard(s)" in _fn("renderSystem")
    card = _fn("sourceHealthCard")
    assert "s.source_health" in card
    for key in ("sec.partial_reason", "sec.ok_count", "sec.blank_count", "sec.problem_count"):
        assert key in card, f"소스 헬스 카드가 {key} 를 읽지 않는다"
    assert "blankBlock(sec,'소스 헬스 기록 없음')" in card
    assert "정상 소스 " in card, "평시 OK 행 압축(details) 이 없다"
    # 분류는 서버 판정이 있을 때만 말한다 — 구 producer 스냅샷에서 "정상 0"을 지어내지 않는다.
    assert "var classified=sec.ok_count!=null" in card
    assert "구 producer" in card
    row = _fn("srcHealthRow")
    # 실데이터 나이와 시도 나이를 분리해 보인다(store 계약이 둘을 나눈 이유).
    assert "fmtAgo(r.last_success_at)" in row and "fmtAgo(r.last_attempt_at)" in row
    assert "r.stalled" in row and "r.error_code" in row
    assert "실데이터 성공 기록 없음" in row
    tone = _fn("srcHealthTone")
    assert "r.data_bearing" in tone


def test_external_context_signal_layer_is_shown_with_its_own_authority() -> None:
    """외부 컨텍스트 신호층 카드 — 권한 문구는 payload authority 실값 판독이다.

    화면이 자기 말로 "관측 전용"을 쓰면 정책 authority 가 바뀔 때 옛말을 한다(구성 조언 카드와
    같은 규율). 품질 미달이어도 관측값은 그대로 보인다(숨김 금지)."""
    assert "function externalContextCard(s)" in _HTML
    card = _fn("externalContextCard")
    assert "s.external_context_features" in card
    assert "ECTX_AUTH_KO[auth]" in card and "sec.authority" in card
    assert "SHADOW_DECISION:'SHADOW 관측 전용 — 진입 미관여'" in _HTML
    for key in ("aggregate_score", "coverage", "quality_status", "durable_status"):
        assert key in card, f"외부 컨텍스트 카드가 {key} 를 읽지 않는다"
    assert "중립 50" in card
    assert "blankBlock(sec,'외부 컨텍스트 번들 없음')" in card
    judgment = _fn("ectxJudgment")
    for key in ("judgment_status", "judged_delta", "judged_applied_score", "clamped",
                "judgment_reason"):
        assert key in judgment, f"판단 투영이 {key} 를 읽지 않는다"
    # 브리핑 '오늘' 렌즈에 배선(생산자만 있고 화면이 없던 상태의 해소).
    brief = _HTML[_HTML.index("function renderBrief(s)"):]
    brief = brief[: brief.index("</script>")]
    assert "externalContextCard(s)+signalScorecardCard(s)" in brief


def test_signal_scorecard_labels_its_gross_basis_and_empty_sample() -> None:
    """표본 0 을 0% 로 강등하지 않고, 두 레인(정책·LLM 가산)을 나란히 둔다."""
    lane = _fn("scorecardLane")
    assert "표본 축적 중" in lane and "sm.pending_n" in lane
    for key in ("sm.n", "sm.hit_rate", "sm.wilson95_low", "sm.wilson95_high",
                "sm.mean_signed_return_gross", "sm.flat_n", "sm.decided_n"):
        assert key in lane, f"스코어카드 레인이 {key} 를 읽지 않는다"
    assert "(gross)" in lane, "gross 기준 라벨이 없다"
    card = _fn("signalScorecardCard")
    assert "sec.summary" in card and "sec.llm_summary" in card
    assert "sec.llm_policy_version" in card
    assert "gross" in card


def test_composition_slate_shows_its_evidence_sector_and_deferred_queue() -> None:
    """구성 제안 카드는 등수·심볼 칩이 아니라 **근거 축·섹터·보류 사유**를 보인다(B-e 소비 배선).

    보류(SECTOR_CAP·MAX_NAMES)는 숨기지 않고 "다음 차례"로 사유와 함께 남긴다(§3-O⑤)."""
    screen = _fn("pfCompScreen")
    for key in ("sc.deferred", "sc.insufficient_evidence_count", "sc.external_context",
                "sc.notes"):
        assert key in screen, f"구성 제안 카드가 {key} 를 읽지 않는다"
    assert "pfSlateRow" in screen and "다음 차례 " in screen
    row = _fn("pfSlateRow")
    assert "pfEvidenceLine(r.evidence)" in row and "pfSlateSectorText(r)" in row
    sector = _fn("pfSlateSectorText")
    assert "r.held_sector_weight_pct" in sector and "섹터 미상 — 캡 미적용" in sector
    line = _fn("pfEvidenceLine")
    assert "ev.axes" in line and "근거 부족" in line and "ev.cautions" in line
    axis = _fn("pfEvAxisText")
    # 값·단위·출처를 화면이 만들지 않는다(percentile 은 등수이지 수익률이 아니다).
    assert "a.unit==='PERCENTILE'" in axis and "PF_EV_SOURCE_KO[a.source]" in axis
    # 보유 축도 같은 근거 표를 갖는다(후보만 근거 있는 비대칭 금지).
    assert "pfCompEvidence(a.evidence)" in _fn("pfCompositionCard")
    held = _fn("pfCompEvidence")
    assert "ev.axis_note" in held and "매도 신호가 아닙니다" in held


def test_us_cross_section_screen_card_consumes_its_own_api_and_stays_honest() -> None:
    """US-1 횡단면 스크린은 생산자·API 만 있고 화면 소비자가 0 이었다(§3-O 생산자→소비자).

    미장 카드이므로 색 관례는 서양식(usPct)이고, 결측(모멘텀 미적재·재무 부재)·제외 건수·
    정산 미구현은 숨기지 않고 payload 의 사유 문자열 그대로 낸다."""
    assert "_pfFetch('/api/us/screen')" in _fn("loadUs")
    assert "usScreenCard()" in _fn("renderUs")

    card = _fn("usScreenCard")
    # 부재/손상은 payload 사유 우선 — 화면이 "데이터 없음"으로 뭉개지 않는다.
    assert "blankBlock({blank_reason:d.blank_reason, error:d.error, status:d.status}" in card
    for key in ("d.universe_count", "d.ranked_count", "d.excluded_count",
                "d.exclusion_reason_counts", "d.effective_axis_exposure",
                "d.design_weight_covered", "d.missing_design_axes", "d.momentum_window",
                "d.fiscal_vintage_summary", "d.notes", "d.source_file"):
        assert key in card, f"스크린 카드가 {key} 를 읽지 않는다"
    # 행 = 심볼·섹터·family percentile·근거 축 원값.
    for key in ("r.family_scores", "r.axis_values", "r.sector", "r.percentile_basis",
                "r.composite_score", "r.market_cap_usd", "r.blank_reasons", "r.flags"):
        assert key in card, f"스크린 행이 {key} 를 읽지 않는다"
    assert "csBar(f.value" in card and "csBar(f.quality" in card and "csBar(f.momentum" in card
    # 미장 축 색 관례(서양식) — 국장 clsOf/pct 를 쓰면 색이 정반대 뜻이 된다.
    assert "usPct(Number(av.momentum_12_1)*100)" in card
    assert "clsOf(" not in card and "pct(av." not in card
    # 포맷터 SSOT — 카드가 toFixed·통화 기호를 직접 조립하지 않는다.
    assert "toFixed(" not in card
    assert "fmtBigUSD(r.market_cap_usd)" in card and "fmtPrice(r.close,'US')" in card
    # 행 클릭 = 미장 분석 진입(국장 openAnalysis 직행 금지 — 시장 각인이 사라진다).
    assert "openMarketSymbol(\\''+esc(sym)+'\\',\\'US\\')" in card
    # 스냅샷 notes 는 요약하지 않고 그대로 싣는다(생산자가 각인한 경계·한계).
    assert "(d.notes||[]).forEach" in card
    assert "기대수익률이 아닙니다" in card

    # 정산 미구현을 "측정했더니 0"으로 읽지 않게 한다.
    cell = _fn("usScrForwardCell")
    assert "fw.settlement_implemented" in cell and "판정 전" in cell
    block = _fn("usScrForwardBlock")
    assert "fw.settlement_blank_reason" in block and "h.pending_reason" in block
    assert "fw.primary_horizon_days" in block and "fw.required_monthly_observations" in block

    # 결측 사유 통역 — 통역 못 한 코드는 원문 그대로 남긴다(사유 삼킴 금지).
    reason = _fn("usScrReasonKo")
    assert "return s;" in reason
    assert "momentum_history_missing:'가격 원장에 이 종목 봉이 없음'" in _HTML
    assert "sec_facts_missing:'SEC 재무 미수집'" in _HTML
    assert "financials_filed_after_session:'등재 세션 이후 접수된 공시" in _HTML


def test_us_shadow_perf_card_states_the_current_gap_and_decomposes_exits() -> None:
    """빈 원장 사유는 **현재 사실**이어야 한다 — 승인 사슬은 복구됐고 러너 기동만 남았다.

    표본이 생기면 사유별 청산 분해와 사다리 티어가 채워지되, 티어는 왕복의 마지막 leg 기준임을
    명시한다(부분익절 leg 은 EXIT_SIGNAL 원장에 있고 이 payload 에 없다)."""
    card = _fn("usPerfCard")
    assert "가동된 적 없" not in card, "구 '가동된 적 없음' 서술이 남아 있다"
    assert "러너(U4) 기동만 남았습니다" in card
    assert "r.exit_tier" in card and "US_EXIT_TIER_KO[tier]" in card
    assert "usExitBreakdown(closed)" in card
    assert "usExitReasonKo(r.exit_reason)" in card

    breakdown = _fn("usExitBreakdown")
    assert "if(!closed.length) return '';" in breakdown, "표본 0 에서 빈 껍데기를 그린다"
    assert "r.exit_reason" in breakdown and "r.exit_tier" in breakdown
    assert "왕복의 마지막 leg" in breakdown and "EXIT_SIGNAL" in breakdown
    assert "b.netN?usdText(b.net)" in breakdown, "순손익 결측을 0 으로 강등한다"
    # 통역 대상은 이 레인이 실제로 emit 하는 사유뿐(없는 사유를 지어내지 않는다).
    for token in ("TAKE_PROFIT", "PROTECTIVE_STOP_HIT", "BREAKEVEN_STOP_HIT",
                  "TRAILING_STOP_HIT", "TIME_STOP", "DATA_STALE_FORCED_EXIT"):
        assert f"{token}:'" in _HTML, f"US 청산 사유 {token} 통역이 없다"
    # 손실이 이익처럼 보이던 표기 사고(Math.abs 뒤 음수 기호 유실)의 회귀 락.
    usd = _fn("usdText")
    assert "sign=n<0?'-'" in usd
