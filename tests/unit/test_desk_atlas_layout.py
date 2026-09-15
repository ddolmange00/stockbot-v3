import json
import re
import shutil
import subprocess
from pathlib import Path

_HTML = (
    Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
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
        # W13 C1: 셸 반응형은 3단(≥1100 세로 레일 · 820~1100 아이콘 레일 · <820 하단 탭바)이고
        # 레일 규칙은 이 두 블록만 소유한다(구 760 단·1100 중복 선언 폐기).
        "@media (max-width:1100px)",
        "@media (max-width:820px)",
    ):
        assert contract in _HTML
    assert "--radius:0px" in _HTML
    assert ".navitem .glyph{display:none}" in _HTML
    assert "@media (max-width:760px)" not in _HTML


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
    assert "eps_prior_year_actual" in body and "eps_yoy_status" in body
    for reading in ("증익 예상", "감익 예상", "흑자전환 예상", "적자전환 예상"):
        assert reading in body
    assert "fmtBigUSD" in body
    assert body.index("filter(function(r){return r.eps_estimate!=null||r.revenue_estimate!=null;})") < body.index("slice(0,12)")
    assert "미제공 일정" in body
    assert "실적 컨센서스 미수집" in body
    assert "예상 숫자를 만들지 않습니다" in body


def test_metric_lens_renders_exact_prior_year_eps_comparison_in_node_vm(tmp_path) -> None:
    """미장 예정 실적 reader 필드가 실제 카드 HTML의 판정·근거로 소비된다.

    문자열 등록만 검사하면 필드명은 남았지만 렌더러가 깨진 회귀를 놓친다. Node가
    없으면 검증하지 못했다고 skip하고, 있으면 실제 함수를 스텁 위에서 실행한다."""
    node = shutil.which("node")
    if node is None:
        import pytest

        pytest.skip("node 부재 — 실적 비교 카드 런타임 검증 미실행")

    stubs = r"""
function esc(v){return String(v==null?'':v);}
function fmtNum(v){return String(v==null?'—':v);}
function fmtDec(v,d){return v==null?'—':Number(v).toFixed(d);}
function fmtPct(v,o){return v==null?'—':((Number(v)>0&&o&&o.signed)?'+':'')+Number(v).toFixed((o&&o.digits)||1)+'%';}
function fmtBigUSD(v){return v==null?'—':'$'+String(v);}
function nm(v){return v;}
function blankBlock(){return '<div>blank</div>';}
function cardT(a,title,meta,body){return title+'|'+meta+'|'+body;}
"""
    case = r"""
const rendered=atlasEarningsExpectationsCard({
  us_market:{earnings:[
    {date:'2026-09-08',symbol:'BRZE',hour:'amc',eps_estimate:0.20,revenue_estimate:1000000,
     eps_prior_year_actual:0.15,eps_yoy_status:'PROFIT_GROWTH',eps_yoy_pct:33.333},
    {date:'2026-09-09',symbol:'LOSS',hour:'bmo',eps_estimate:-0.10,revenue_estimate:null,
     eps_prior_year_actual:null,eps_yoy_status:'UNAVAILABLE',eps_yoy_pct:null}
  ]},
  kr_earnings:{rows:[{date:'2026-09-10',symbol:'005930',basis:'statutory'}]}
});
process.stdout.write(rendered);
"""
    source = tmp_path / "desk_earnings_comparison_case.js"
    source.write_text(
        stubs + _fn("earningsHourKo") + _fn("atlasEarningsExpectationsCard") + case,
        encoding="utf-8",
    )
    proc = subprocess.run(
        [node, str(source)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"실적 비교 카드 런타임 실패:\n{proc.stderr}"
    rendered = proc.stdout

    assert '<th class="l">전년동기 비교</th>' in rendered
    assert "증익 예상" in rendered
    assert "전년 0.15 → 예상 0.20 (+33.3%)" in rendered
    assert "적자 예상 · 전년동기 미수집" in rendered
    assert "<th>전년동기 EPS</th>" not in rendered  # 비교 셀과 중복하지 않는다


def test_macro_prediction_probability_stays_separate_from_forecast_in_node_vm(tmp_path) -> None:
    node = shutil.which("node")
    if node is None:
        import pytest

        pytest.skip("node 부재 — 거시 예측시장 런타임 검증 미실행")

    stubs = r"""
function esc(v){return String(v==null?'':v);}
function httpsHref(v){var s=String(v||'');return /^https:\/\//i.test(s)?s:'';}
function fmtPct(v,o){return Number(v).toFixed((o&&o.digits)||1)+'%';}
function fmtKstStamp(v){return String(v||'');}
"""
    case = r"""
const snapshot={macro_release_analysis:{upcoming:[{
  event_id:'US:BLS:CPI:2026-09-11',kind:'CPI',scheduled_at_utc:'2026-09-11T12:30:00Z',
  survey_consensus:0.3,model_nowcast:0.347,prediction_markets:[
    {provider:'POLYMARKET',provider_route:'POLYGON_ONCHAIN',
     mapping_basis:'EXACT_ONCHAIN_TOKEN_REGISTRY',probability_basis:'LAST_CONFIRMED_ONCHAIN_FILL',
     confirmation_basis:'POLYGON_FINALIZED_BLOCK_TAG',decision_use:'CONTEXT_ONLY',
     probability:0.63,question:'Will CPI be above 3%?',outcome_label:'Yes',
     observed_at_utc:'2026-08-27T01:02:03Z',source_url:'https://polymarket.com/event/cpi-above-3',
     evidence_url:'https://polygonscan.com/tx/0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa#eventlog'},
    {provider:'OTHER',mapping_basis:'EXACT_ONCHAIN_TOKEN_REGISTRY',decision_use:'CONTEXT_ONLY',probability:0.99}
  ]
}]}};
const next=macroNextRelease(snapshot,'CPI');
const probabilityOnly=macroNextRelease({macro_release_analysis:{upcoming:[{
  kind:'CPI',scheduled_at_utc:'2026-09-11T12:30:00Z',prediction_markets:next.predictions
}]}},'CPI');
process.stdout.write(JSON.stringify({next:next,probabilityOnly:probabilityOnly,html:macroPredictionMarketsHtml(next)}));
"""
    source = tmp_path / "desk_macro_prediction_case.js"
    source.write_text(
        stubs + _fn("macroNextRelease") + _fn("macroPredictionMarketsHtml") + case,
        encoding="utf-8",
    )
    proc = subprocess.run(
        [node, str(source)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"거시 예측시장 런타임 실패:\n{proc.stderr}"
    rendered = json.loads(proc.stdout)

    assert rendered["next"]["forecast"] == 0.3
    assert rendered["next"]["src"] == "설문"
    assert len(rendered["next"]["predictions"]) == 1
    assert rendered["probabilityOnly"]["forecast"] is None
    assert "시장확률" in rendered["html"] and "63.0%" in rendered["html"]
    assert "CONTEXT_ONLY" in rendered["html"]
    assert "현재 호가/호가창 아님" in rendered["html"]
    assert "체결 증거" in rendered["html"]
    assert "https://polymarket.com/event/cpi-above-3" in rendered["html"]


def test_scan_kind_filter_and_horizon_scores_render_in_node_vm(tmp_path) -> None:
    """DK-18 S6-②: 스캔 레일의 종류별 모아보기·2축 점수·전량 태그를 실제 렌더로 검증한다.

    문자열 등록만 보면 "필드명은 남았는데 렌더러가 깨진" 회귀를 놓친다. 칩 어휘·건수는 전부
    생산자 값(intake_by_playbook·strategy_vocab·candidate_types)에서 나와야 하고, 발화 0 전략도
    자리를 지켜야 하며(관측), 점수 결손은 0 이 아니라 — 로 남아야 한다."""
    node = shutil.which("node")
    if node is None:
        import pytest

        pytest.skip("node 부재 — 스캔 종류별 모아보기 런타임 검증 미실행")

    stubs = r"""
var _scanFilter='';
function esc(v){return String(v==null?'':v);}
function fmtNum(n){ if(n==null||n==='') return '—'; var v=Number(n); if(!isFinite(v)) return '—'; return String(v); }
function fmtDec(v,d){ if(v==null||v===''||!isFinite(Number(v))) return '—'; return Number(v).toFixed(d); }
function fmtScore(v){ return fmtDec(v,1); }
function fmtPx(v){ return v==null?'—':String(v); }
function fmtFracPct(v,o){ return v==null?'—':(Number(v)*100).toFixed(0)+'%'; }
function prettyToken(t){ return String(t||'').replace(/_/g,' '); }
function candName(it){ return it.name||null; }
function cardT(a,title,meta,body){ return title+'|'+meta+'|'+body; }
function blankBlock(o,label){ return '<div>blank:'+label+'</div>'; }
function scnEvalToken(token,map){ var raw=String(token==null?'':token); return raw? (map[raw]? map[raw]+'('+raw+')':raw) : '—'; }
var SCN_EVAL_REJECT_KO={rr_below_floor:'R:R 하한 미달'};
"""

    case = r"""
const ITEMS=[
 {symbol:'005930', rank:1, context_score:82.0, intraday_potential_score:67.31, swing_context_score:100.0,
  scan_strategy:'SCREENER_THEME_LEADER', scan_strategies:['SCREENER_THEME_LEADER','SWING_BREAKOUT'],
  entry_strategy:'BREAKOUT_WAIT', candidate_types:['SWING_BREAKOUT','SWING_TREND'],
  sector_rs_flag:'LEADING', key_levels:{support:70000, resistance:75000},
  scenario_match_set:{evaluated_playbooks:['SWING_BREAKOUT']}},
 {symbol:'000660', rank:2, context_score:70.0,
  scan_strategy:'SWING_PULLBACK_BUY', scan_strategies:['SWING_PULLBACK_BUY'],
  candidate_types:['SWING_PULLBACK'], key_levels:{},
  scenario_match_set:{evaluated_playbooks:['SWING_BREAKOUT','SWING_PULLBACK_BUY']}},
 {symbol:'035720', rank:3, context_score:60.0, scan_strategies:[], scan_strategy:null,
  candidate_types:[], key_levels:{}, scenario_match_set:{evaluated_playbooks:[]}}
];
const SNAP={intake_funnel:{candidates:3, converted:2, skipped_total:1, intake_rate:0.667,
   trading_date:'2026-09-03',
   intake_by_playbook:{SWING_BREAKOUT:{converted:2, skipped:1}, WYCKOFF_SPRING:{converted:0, skipped:0}},
   skipped_by_reason:{rr_below_floor:1}},
 candidates:{strategy_vocab:['SCREENER_THEME_LEADER','SCREENER_LIMIT_UP_IMMINENT']}};
const out={};
out.chips=scanFilterChips(ITEMS,SNAP);
out.rows=candRowsHtml(ITEMS);
_scanFilter='ct:SWING_BREAKOUT';
out.byType=ITEMS.filter(candMatchesScanFilter).map(function(i){return i.symbol;});
_scanFilter='pb:__none__';
out.noPlaybook=ITEMS.filter(candMatchesScanFilter).map(function(i){return i.symbol;});
_scanFilter='ss:SCREENER_THEME_LEADER';
out.byStrategy=ITEMS.filter(candMatchesScanFilter).map(function(i){return i.symbol;});
_scanFilter='';
out.all=ITEMS.filter(candMatchesScanFilter).length;
out.funnel=funnelCard(SNAP);
process.stdout.write(JSON.stringify(out));
"""

    source = tmp_path / "desk_scan_kind_filter_case.js"
    source.write_text(
        stubs
        + "".join(
            _fn(name)
            for name in (
                "candPlaybooks", "candScanStrategies", "candTypes",
                # S9-e: 등급 칸은 브리핑 요약 카드와 같은 helper 를 쓴다(문구 이원화 제거).
                "candGrade", "candGradeReason", "candGradeIndex", "candGradeSource",
                "candGradeTitle", "candGradeCell", "candMatchesScanFilter",
                "scanChip", "scanChipVocab", "scanChipGroup", "screenerReceiptsLink",
                "scanFilterChips", "candRowsHtml", "funnelCard",
            )
        )
        + case,
        encoding="utf-8",
    )
    proc = subprocess.run(
        [node, str(source)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"스캔 종류별 모아보기 런타임 실패:\n{proc.stderr}"
    out = json.loads(proc.stdout)

    chips, rows, funnel = out["chips"], out["rows"], out["funnel"]
    # ① 칩 어휘·건수 = 생산자 값. 플레이북은 후보 기준으로 세고(퍼널의 전환 수와 단위가 다르다),
    #    퍼널에만 있고 후보엔 없는 플레이북도 0 칩으로 남는다(관측 유지).
    assert "scanFilter('pb:SWING_BREAKOUT')\">SWING BREAKOUT 2</button>" in chips
    assert "scanFilter('pb:WYCKOFF_SPRING')\">WYCKOFF SPRING 0</button>" in chips
    # ② 발화 0 검색식도 어휘 그대로 자리를 지킨다(빈 칩 = 관측).
    assert "scanFilter('ss:SCREENER_LIMIT_UP_IMMINENT')\">SCREENER LIMIT UP IMMINENT 0</button>" in chips
    assert "scanFilter('ss:SCREENER_THEME_LEADER')\">SCREENER THEME LEADER 1</button>" in chips
    # ③ 어휘 밖 관측 토큰(SWING_BREAKOUT 태그)을 버리지 않는다.
    assert "scanFilter('ss:SWING_BREAKOUT')" in chips
    # ④ 시나리오가 평가되지 않은 후보를 조용히 지우지 않는다.
    assert "scanFilter('pb:__none__')\">시나리오 평가 없음 1</button>" in chips
    assert "scanFilter('ct:SWING_BREAKOUT')\">SWING BREAKOUT 1</button>" in chips
    assert "scanFilter('ct:SWING_TREND')\">SWING TREND 1</button>" in chips

    # ⑤ 필터는 실제로 후보를 고른다(화면 상태만 — 원장 호출 0).
    assert out["byType"] == ["005930"]
    assert out["noPlaybook"] == ["035720"]
    assert out["byStrategy"] == ["005930"]
    assert out["all"] == 3

    # ⑥ 표 = 스캔 전략 전량 태그 + 단타·스윙 2축(결손은 0 이 아니라 —).
    first = rows[: rows.index("035720")]
    assert first.count('class="tag') >= 4, first          # 전략 2 + 후보 유형 2
    # W13 C2: 모바일 표 카드화(data-label)로 칸 이름이 붙었다 — 값·순서 계약은 그대로다.
    assert ('<td class="num" data-label="단타">67.3</td>'
            '<td class="num" data-label="스윙">100.0</td>') in first
    assert ('<td class="num" data-label="적합도">70.0</td>'
            '<td class="num" data-label="단타">—</td>'
            '<td class="num" data-label="스윙">—</td>') in rows
    assert "SCREENER THEME LEADER" in first and "SWING BREAKOUT" in first

    # ⑦ 퍼널이 플레이북별 전환·제외와 제외 사유를 낸다(총계 4셀만 있던 자리).
    assert "전환 2" in funnel and "제외 1" in funnel
    assert "WYCKOFF SPRING" in funnel
    assert "R:R 하한 미달(rr_below_floor) 1" in funnel


def test_scan_grade_chips_and_screener_receipts_render_in_node_vm(tmp_path) -> None:
    """DK-18 S9-c: 후보 등급(A/B/C)·검색식 부정 영수증이 **생산자 산출물 그대로** 렌더된다.

    입력은 손으로 짠 화면 dict 가 아니라 ``surface_export.build_candidates_section`` 산출이다 —
    생산자가 키를 바꾸거나 화면이 다른 키를 읽으면 여기서 깨진다(계약 왕복 락). 검증 축은 ①등급
    칩이 어휘 전량(0건 등급 포함)을 유지하고 ②구 스키마 후보를 "등급 없음"으로 조용히 지우지 않고
    ③등급 옆에 UNMEASURED_PRIOR · 가중 0 이 붙고 ④영수증이 "어디서 죽었나"를 건수와 함께 낸다."""
    node = shutil.which("node")
    if node is None:
        import pytest

        pytest.skip("node 부재 — 등급·영수증 런타임 검증 미실행")

    from datetime import UTC, datetime

    from stockbot.strategies.ranking.screeners import (
        SCREENER_DEATH_INFIX,
        SCREENER_DEATH_TAGS,
        SCREENER_TAGS,
    )
    from stockbot.surface import surface_export

    # 영수증 태그는 **어휘(SCREENER_DEATH_TAGS)에서 집는다** — 리터럴로 지어내면 어휘 밖 태그가 되어
    # 집계가 0 이 되고 테스트만 통과한다.
    hit_tag = SCREENER_TAGS[0]
    death_tag = next(
        t for t in SCREENER_DEATH_TAGS if not t.startswith(hit_tag + SCREENER_DEATH_INFIX)
    )
    dead_tag, death_gate = death_tag.split(SCREENER_DEATH_INFIX, 1)
    doc = {
        "created_at_utc": "2026-09-04T00:30:00+00:00",
        "candidates": [
            {
                "rank": 1, "symbol": "005930", "context_score": 82.0,
                "engine_votes": [hit_tag, death_tag],
                "candidate_types": ["SWING_BREAKOUT"], "key_levels": {},
                "candidate_grade": {
                    "grade": "A",
                    "axes_hit": ["SCREENER_HIT", "CANDIDATE_TYPES", "SUPPORT_CONFLUENCE"],
                    "axes_missing": ["LEADERSHIP"],
                    "basis": "UNMEASURED_PRIOR",
                    "measurement_contract": {"metric": "rank_ic_spearman", "horizon_days": 21},
                },
            },
            {
                "rank": 2, "symbol": "000660", "context_score": 70.0,
                "engine_votes": [death_tag],
                "candidate_types": [], "key_levels": {},
                "candidate_grade": {
                    "grade": "C", "axes_hit": [], "axes_missing": ["LEADERSHIP"],
                    "basis": "UNMEASURED_PRIOR",
                },
            },
            # 구 스키마(등급 산출 이전 파일) — 사유 문자열이 남아야 한다.
            {"rank": 3, "symbol": "035720", "context_score": 60.0, "engine_votes": []},
        ],
    }
    sec = surface_export.build_candidates_section(
        doc, "KR_INTRADAY_2026-09-04.json", now=datetime(2026, 9, 4, 1, tzinfo=UTC)
    )
    assert [i["candidate_grade"]["grade"] for i in sec["items"]] == ["A", "C", None]
    assert sec["items"][2]["candidate_grade"]["status"] == "ABSENT"

    stubs = r"""
var _scanFilter='';
function prettyToken(t){ return String(t||'').replace(/_/g,' '); }
function candName(it){ return it.name||null; }
function fmtScore(v){ return fmtDec(v,1); }
function fmtPx(v){ return v==null?'—':String(v); }
"""
    case = (
        "const CAND=" + json.dumps(sec, ensure_ascii=False) + ";\n"
        "const ITEMS=CAND.items;\n"
        "const out={};\n"
        "out.chips=scanFilterChips(ITEMS,{candidates:CAND});\n"
        "out.rows=candRowsHtml(ITEMS);\n"
        "out.receipts=screenerReceiptsCard(CAND,'KR');\n"
        "_scanFilter='gr:A';\n"
        "out.gradeA=ITEMS.filter(candMatchesScanFilter).map(function(i){return i.symbol;});\n"
        "_scanFilter='gr:__none__';\n"
        "out.noGrade=ITEMS.filter(candMatchesScanFilter).map(function(i){return i.symbol;});\n"
        "_scanFilter='';\n"
        "process.stdout.write(JSON.stringify(out));\n"
    )
    source = tmp_path / "desk_scan_grade_case.js"
    source.write_text(
        _STUBS + stubs
        + "".join(
            _js_fn(name)
            for name in (
                "candPlaybooks", "candScanStrategies", "candTypes",
                # S9-e: 등급 칸은 브리핑 요약 카드와 같은 helper 를 쓴다(문구 이원화 제거).
                "candGrade", "candGradeReason", "candGradeIndex", "candGradeSource",
                "candGradeTitle", "candGradeCell", "candMatchesScanFilter",
                "scanChip", "scanChipVocab", "scanChipGroup", "screenerReceiptsLink",
                "emptyCard", "blankBlock", "screenerReceiptsCard",
                "scanFilterChips", "candRowsHtml",
            )
        )
        + case,
        encoding="utf-8",
    )
    proc = subprocess.run(
        [node, str(source)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"등급·영수증 런타임 실패:\n{proc.stderr}"
    out = json.loads(proc.stdout)
    chips, rows = out["chips"], out["rows"]

    # ① 어휘 전량 유지(0건 등급도 자리를 지킨다) + 실건수.
    assert "scanFilter('gr:A')\">A 1</button>" in chips
    assert "scanFilter('gr:B')\">B 0</button>" in chips
    assert "scanFilter('gr:C')\">C 1</button>" in chips
    # ② 구 스키마 후보를 숨기지 않는다.
    assert "scanFilter('gr:__none__')\">등급 없음(구 스키마) 1</button>" in chips
    # ③ 측정 전 등급을 신호로 오인하지 않게 계약 사실이 칩 옆에 붙는다(생산자 문자열).
    assert "UNMEASURED_PRIOR · 가중 0" in chips
    # ④ 필터는 실제로 후보를 고른다(화면 상태만).
    assert out["gradeA"] == ["005930"] and out["noGrade"] == ["035720"]
    # ⑤ 표의 등급 칸: A 는 강조 태그 + 못 잰 축 개수, 구 스키마는 사유 문자열.
    assert "등급 없음" in rows and "구 스키마" in rows
    assert 'class="tag lead"' in rows and "못 잰 축 1" in rows
    # ⑥ 영수증 **표**의 소유자는 검색식·태그 화면 하나다(W13 C2 — 구 구현은 후보 칩 아래에도
    #    같은 표를 그려 같은 사실이 2벌이었다). 후보 화면에는 입구 한 줄만 남는다.
    receipts = out["receipts"]
    assert "검색식 부정 영수증" in chips and "검색식·태그에서 보기" in chips
    # hit_count 0 인 검색식 수(생산자 행 그대로) — STR-3 으로 단타 2행이 삭제돼 13종이 남았고
    # 이 픽스처는 그중 1종만 발화시킨다.
    assert "0발화 검색식 12종" in chips
    assert "<table" not in chips.split("검색식 부정 영수증")[1], "후보 칩이 영수증 표를 다시 그린다"
    # 두 후보가 같은 게이트에서 죽었다 → 사유 상위에 건수 2 로 합산된다.
    assert prettyish(death_gate) + " 2" in receipts and prettyish(dead_tag) in receipts
    assert "후보 3건에서 영수증 2건" in receipts


def prettyish(token: str) -> str:
    """desk 의 ``prettyToken`` 스텁과 같은 변환(밑줄→공백)."""
    return token.replace("_", " ")


def test_scenario_leadership_evidence_renders_from_the_producer_payload(tmp_path) -> None:
    """DK-18 S9-e: 리더십 근거가 **생산자 산출물 그대로** 큐 표·시나리오 카드에 놓인다.

    입력은 손으로 짠 dict 가 아니라 ``surface_export.build_scenarios_section`` 산출이다 — 생산자가
    ``leadership_evidence`` 키 이름을 바꾸면 여기서 깨진다(뮤테이션 락). 검증 축: ①문장은 매트릭스
    SSOT 것과 **글자 그대로** 같다(화면 재작성 0) ②큐 표는 첫 근거 머리말 + 나머지 개수로 줄이되
    전문을 title 로 보존한다(숨김 0) ③키가 없는 구 스냅샷은 빈 줄이 아니라 사유 문자열이다.
    """
    from stockbot.scenario.scenario_queue import Archetype, ScenarioRecord
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )
    from stockbot.strategies.matrix import LEADERSHIP_EVIDENCE
    from stockbot.strategies.signals.enrich.momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
    )
    from stockbot.surface import surface_export

    view = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_TREND",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(),
        engine_votes=(TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD),
    )
    record = ScenarioRecord(
        symbol="005930", playbook="value_pullback_buy", archetype=Archetype.PULLBACK,
        entry1=100.0, entry2=95.0, stop=90.0, target=120.0, zone_lo=99.0, zone_hi=105.0,
        style="SWING", scan_strategy="SCREENER_SWING_QUALITY", entry_strategy="SUPPORT_WAIT",
        candidate_view=view,
    )
    section = surface_export.build_scenarios_section([record], [])
    row = section["watching"][0]
    expected = [
        LEADERSHIP_EVIDENCE[TAG_COUNTER_TREND_LEADER].line(),
        LEADERSHIP_EVIDENCE[TAG_COUNTER_TREND_LAGGARD].line(),
    ]
    assert row["leadership_evidence"] == expected

    legacy = dict(row)
    legacy.pop("leadership_evidence")
    case = (
        "const R=" + json.dumps(row, ensure_ascii=False) + ";\n"
        "const OLD=" + json.dumps(legacy, ensure_ascii=False) + ";\n"
        "process.stdout.write(scenarioLeadershipCell(R)+'\\n@@@\\n'"
        "+scenarioLeadershipHtml(R)+'\\n@@@\\n'"
        "+scenarioLeadershipCell(OLD)+'\\n@@@\\n'+scenarioLeadershipHtml(OLD));\n"
    )
    out = _node_run(
        tmp_path, "desk_scenario_leadership_case",
        _STUBS + _js_fn("scenarioLeadershipList") + _js_fn("scenarioLeadershipCell")
        + _js_fn("scenarioLeadershipHtml") + case,
    )
    cell, card, old_cell, old_card = out.split("\n@@@\n")

    # ① 카드는 매트릭스 문장을 글자 그대로 낸다(화면이 다시 쓰지 않는다).
    for line in expected:
        assert line in card
    # ② 큐 표는 첫 근거 머리말만 놓되 전문은 title 에 남긴다(줄이는 것 ≠ 버리는 것).
    assert expected[0].split(" — ")[0] in cell and "외 1" in cell
    assert expected[1] in cell          # title 안에 나머지 근거 전문
    # ③ 구 스냅샷(키 부재)은 빈 줄이 아니라 사유다.
    assert "축 없음" in old_cell and "leadership_evidence" in old_cell
    assert "구 스냅샷" in old_card


def test_briefing_candidate_card_joins_the_grade_from_the_main_table(tmp_path) -> None:
    """DK-18 S9-e: 요약 카드의 등급은 **본표(items) 조인**으로 온다(top 화이트리스트 무접촉).

    ``top[]`` 계약은 tests/unit/test_surface_export.py 가 dict 동등으로 못 박고 있어 생산자에서
    등급을 실을 수 없다. 그래서 화면이 심볼로 조인하고, 조인 실패(본표에 행 없음·같은 심볼 중복)는
    **사유 문자열**로 남는다 — 등급 칸을 조용히 비우면 "등급이 없는 후보"로 오독된다.
    """
    from datetime import UTC, datetime

    from stockbot.surface import surface_export

    doc = {
        "created_at_utc": "2026-09-04T00:30:00+00:00",
        "candidates": [
            {
                "rank": 1, "symbol": "005930", "context_score": 82.0, "engine_votes": [],
                "candidate_grade": {
                    "grade": "A", "axes_hit": ["SCREENER_HIT"], "axes_missing": ["LEADERSHIP"],
                    "basis": "UNMEASURED_PRIOR",
                },
            },
            # 구 스키마(등급 산출 이전 파일) — 사유가 남아야 한다.
            {"rank": 2, "symbol": "000660", "context_score": 70.0, "engine_votes": []},
        ],
    }
    section = surface_export.build_candidates_section(
        doc, "KR_INTRADAY_2026-09-04.json", now=datetime(2026, 9, 4, 1, tzinfo=UTC)
    )
    # 생산자 계약 재확인: 등급은 items 에만 있고 top 행에는 없다(조인이 필요한 이유).
    assert "candidate_grade" not in section["top"][0]
    assert section["items"][0]["candidate_grade"]["grade"] == "A"

    case = (
        "const S={candidates:" + json.dumps(section, ensure_ascii=False) + "};\n"
        "const MISS={candidates:{top:[{symbol:'900000',context_score:1}],items:[],"
        "count:1,trading_date:'2026-09-04'}};\n"
        "process.stdout.write(atlasCandidateCard(S)+'\\n@@@\\n'+atlasCandidateCard(MISS));\n"
    )
    out = _node_run(
        tmp_path, "desk_brief_candidate_grade_case",
        _STUBS
        + "function candName(it){ return it.name||null; }\n"
        + "function fmtScore(v){ return fmtDec(v,1); }\n"
        + "function prettyToken(t){ return String(t||'').replace(/_/g,' '); }\n"
        + _js_fn("candGrade") + _js_fn("candGradeReason")
        + _js_fn("candGradeIndex") + _js_fn("candGradeSource") + _js_fn("candGradeTitle")
        + _js_fn("candGradeCell") + _js_fn("atlasCandidateCard") + case,
    )
    joined, missing = out.split("\n@@@\n")

    assert "<th>등급</th>" in joined
    assert 'class="tag lead"' in joined and ">A</span>" in joined
    assert "UNMEASURED_PRIOR" in joined and "가중 0" in joined
    # 구 스키마 후보는 "등급 없음" + 생산자 사유(조용히 비우지 않는다).
    assert "등급 없음" in joined and "구 스키마" in joined
    # 본표에 행이 없는 top 행도 사유를 남긴다(빈 칸 금지).
    assert "본표(items)에 이 종목 행이 없어" in missing



def test_narrative_coverage_renders_from_the_portfolio_payload(tmp_path) -> None:
    """DK-18 S9-e: 서술 커버리지가 **portfolio payload 값 그대로** 슬리브 섹션에 렌더된다.

    입력은 실 생산자(:func:`dashboard.portfolio_reader._sleeve_narrative_health`) 산출이라 키 이름이
    바뀌면 여기서 깨진다. 축 두 개: ①분자·분모가 있으면 n/m 과 % 를 그대로 놓는다(화면 재계산 0)
    ②분모 0 은 0% 가 아니라 사유 문자열이다(§3-O⑤ · 원칙 D).
    """
    from stockbot.surface.dashboard.portfolio_reader import _sleeve_narrative_health

    held = _sleeve_narrative_health(2, {
        "basis": "POSITION_NARRATIVE_VALID_SECTIONS", "denominator": 2, "assembled": 2,
        "rejected": 1, "narrative_covered": 2, "entry_rationale_covered": 1,
        "blank_reason": None,
    })
    empty = _sleeve_narrative_health(0, {
        "basis": "POSITION_NARRATIVE_VALID_SECTIONS", "denominator": 0, "assembled": 0,
        "rejected": 0, "narrative_covered": 0, "entry_rationale_covered": 0,
        "blank_reason": "국장 봇 섀도우 보유 0건 — 분모가 0 이라 커버리지 비율을 내지 않습니다.",
    })
    assert held["metrics"]["narrative_coverage"]["value"] == 100.0
    assert held["metrics"]["entry_rationale_coverage"]["value"] == 50.0
    assert empty["metrics"]["narrative_coverage"]["value"] is None

    case = (
        "const HELD={narrative_health:" + json.dumps(held, ensure_ascii=False) + "};\n"
        "const EMPTY={narrative_health:" + json.dumps(empty, ensure_ascii=False) + "};\n"
        "process.stdout.write(rpSleeveCoverage(HELD)+'\\n@@@\\n'+rpSleeveCoverage(EMPTY)"
        "+'\\n@@@\\n'+rpSleeveCoverage({}));\n"
    )
    out = _node_run(
        tmp_path, "desk_narrative_coverage_case",
        _STUBS + _js_fn("rpSleeveCoverage") + case,
    )
    filled, blank, absent = out.split("\n@@@\n")

    assert "서술 있는 보유" in filled and "<b>2/2</b> (100.0%)" in filled
    assert "진입 논지 있는 보유" in filled and "<b>1/2</b> (50.0%)" in filled
    assert "서술 조립 거부 1건" in filled            # 거부는 분모에 남고 사유가 보인다
    assert "0.0%" not in blank and "보유 0건" in blank   # 분모 0 = 0% 가 아니라 사유
    assert absent == ""                              # payload 축 자체가 없으면 빈 칸(구 스냅샷)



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


def test_people_radar_renders_original_digest_and_observed_reactions() -> None:
    """owner 2026-08-26: 고정 템플릿만 반복하던 레이더 — 원문 실독 해석과 확인 자산 실관측을
    렌더하고, 생산 전/폐기/대기를 '정상'으로 위장하지 않는다."""
    assert "function radarDigestHtml(d)" in _HTML
    assert "AI 원문 해석" in _HTML
    assert "원문 AI 해석 대기" in _HTML and "원문 AI 해석 폐기" in _HTML
    assert "CONTEXT_ONLY — 단독 매매 근거 아님" in _HTML
    assert "function radarReactionHtml(rr)" in _HTML
    assert "확인 자산 실관측" in _HTML
    assert "확인 판정" in _HTML
    assert "발표 후 첫 정규장 종가 대기" in _HTML
    # 우선순위 카드는 관측치가 있으면 숙제("확인하라")가 아니라 실측값을 싣는다.
    priority = _HTML[_HTML.index("function socialRadarPriorityCard(s)") :]
    assert "reaction_reading" in priority
    assert "확인 판정(결정적 규칙)" in priority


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
    # 부팅·브리핑 폴은 경량 projection, 전체 surface는 상세 화면/분석 완료 확인에만 사용한다.
    # W13 C1: surface 요청은 **적재 seam 한 곳**(loadSurface → surfaceUrl)만 만든다. S1 이
    # `?sections=` 를 열면 그 한 곳만 바뀌고 호출부는 화면 이름만 넘긴다.
    assert "function loadSurface(sections)" in _HTML
    assert "function surfaceUrl(sections)" in _HTML
    assert _HTML.count("fetch(surfaceUrl(sections))") == 1
    assert _HTML.count("fetch('/api/desk/surface')") == 0
    assert "'/api/desk/surface?sections='+encodeURIComponent(sections.join(','))" in _HTML
    assert "fetch('/api/desk/briefing')" in _HTML
    assert "function fetchBootBriefing()" in _HTML
    assert "앱 시작 최신 자료 갱신 대기 중" in _HTML


def test_macro_interpretation_uses_observed_actuals_before_slicing() -> None:
    body = _fn("economicInterpretationCard")
    assert body.index("what_changed!=='ACTUAL_UNAVAILABLE'") < body.index("slice(0,12)")
    assert "CURRENT_OFFICIAL_SERIES" in body
    assert "가격반응 미수집" in body


def test_stored_surface_cannot_render_expired_watch_scenario_as_active() -> None:
    assert "function scenarioExpired(r)" in _HTML
    assert "r.symbol===code&&!scenarioExpired(r)" in _HTML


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


def test_watchlist_detail_panel_can_collapse_and_release_the_full_table_width() -> None:
    """11열 원장은 우측 미리보기와 폭을 강제로 나누지 않고 사용자가 상세를 접을 수 있다."""
    for contract in (
        ".watch-workspace.preview-closed{grid-template-columns:minmax(0,1fr)}",
        ".watch-preview-pane[hidden]{display:none}",
        ".watch-table{min-width:1320px}",
    ):
        assert contract in _HTML

    toggle = _fn("wlPreviewToggleHtml")
    assert 'aria-controls="watchPreviewPane"' in toggle
    assert "aria-expanded" in toggle
    assert "상세 접기" in toggle and "상세 펼치기" in toggle

    state = _fn("wlTogglePreview")
    assert "_wlPreviewOpen=!_wlPreviewOpen" in state
    assert "localStorage.setItem(_wlPreviewStorageKey" in state
    assert "btn.focus()" in state

    watch = _fn("renderWatch")
    assert "watch-workspace'+(_wlPreviewOpen?'':' preview-closed')" in watch
    assert 'id="watchPreviewPane"' in watch and " hidden')" in watch
    assert "if(_wlPreviewOpen&&selRow) wlLoadPreviewChart(selRow)" in watch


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


def test_dense_widget_tabs_share_one_roving_keyboard_contract() -> None:
    """렌즈·시장·리포트 탭은 모양만 탭이 아니라 선택 상태와 키보드 동작을 공유한다."""
    for helper in ("tabId", "tabAttrs", "tabPanel", "activateTabButton", "handleTabKeydown"):
        assert f"function {helper}(" in _HTML
    keyboard = _fn("handleTabKeydown")
    for key in ("ArrowLeft", "ArrowRight", "Home", "End"):
        assert key in keyboard
    attrs = _fn("tabAttrs")
    for contract in ("aria-selected", "tabindex", "aria-controls"):
        assert contract in attrs
    # W13 C1: 시장 탭은 화면마다 다른 구현이 아니라 부품 하나(marketTabs)다 — 구 "스캔 시장"·
    # "자동매매 시장" 두 tablist 는 같은 라벨·같은 상태 저장소를 쓰는 한 부품으로 합쳤다.
    for label in ("브리핑 세션", "시장 탭", "종목 분석 구획"):
        assert f'role="tablist" aria-label="{label}"' in _HTML
    for group in ("brief-lens", "brief-report", "analysis"):
        assert f"tabAttrs('{group}'" in _HTML
    assert "tabAttrs(view,k,on,panel)" in _fn("marketTabs")
    assert _HTML.count('aria-label="시장 탭"') == 1
    assert "if(handleTabKeydown(e)) return;" in _HTML


def test_widget_polish_keeps_flat_status_and_removes_decorative_side_accents() -> None:
    """상태는 고정 셸+텍스트로, 강조는 전면 경계로 표현해 왼쪽 색선 의존을 없앤다."""
    for selector in (
        ".atlas-status-shell{",
        ".atlas-status-metric{",
        ".atlas-status-track{",
        ".atlas-surface .subtab{flex:0 0 auto;min-height:38px",
        ".atlas-surface>.brief-lenses .brief-lens{position:relative;flex:0 0 auto;min-height:40px",
        ".rail .navitem{justify-content:center;min-height:44px",
        ".rail .group-label,#railNote{display:none}",
    ):
        assert selector in _HTML
    health = _fn("sourceHealthCard")
    for label in ("전체 소스", "정상", "결손", "이상", "정상 소스 비율"):
        assert label in health
    assert "role=\"progressbar\"" in health and "aria-valuenow" in health
    assert "transform:scaleX(" in health
    for old_accent in (
        "border-left:3px solid var(--accent-line)",
        "border-left:2px solid var(--accent-line)",
        "border-left:2px solid var(--warn)",
    ):
        assert old_accent not in _HTML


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
    assert "externalContextCard(s)" in brief
    # W13 C3: 발행 신호 적중률(스코어카드)의 자리는 **지도·자료실 → 학습** 하나다. 브리핑에
    # 남겨 두면 같은 측정이 두 화면에서 다른 맥락으로 읽힌다(인벤토리 §2 중복 표시 계열).
    assert "signalScorecardCard" not in brief
    assert "signalScorecardCard(s)" in _fn("renderLearn")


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


def test_pf_fetch_checks_http_ok_before_trusting_the_body() -> None:
    """SB-4 티켓: _pfFetch 가 r.ok 를 검사한다 — 5xx JSON 본문을 정상 payload 로 위장하지 않고
    available:false + HTTP 상태·사유로 낸다."""
    fn = _fn("_pfFetch")
    assert "r.ok" in fn
    assert "HTTP_'+r.status" in fn
    assert "FETCH_FAILED" in fn  # 네트워크 실패 봉투는 그대로 유지


def test_system_restart_button_delegates_and_waits_for_new_pid() -> None:
    """R2: 데스크 재기동 버튼 — 프로세스 진단 카드에서 공식 런처 위임 라우트를 부르고,
    서버 pid 변화를 확인한 뒤에만 자동 재접속한다(포트 재청취만 보면 구 프로세스에 붙는다)."""
    assert "restartBtnHtml()" in _fn("opsProcessCard")
    restart = _fn("deskRestart")
    assert "/api/control/restart" in restart
    poll = _fn("_restartPoll")
    assert "/api/dev/status" in poll and "location.reload" in poll


def test_portfolio_wires_scanner_measurement_api() -> None:
    """SB-4 M4: /api/shadow 는 소비자 0(영구 미렌더)이었다(§3-O 생산자→소비자).

    포트폴리오 로더가 실fetch 하고 renderPortfolio 가 측정 카드를 실렌더해야 하며, 리포트 부재는
    offline-honest(사유 표기)로 낸다 — 라우트 제거 대신 재배선이 해결이다(§3-O⑤)."""
    loader = _fn("loadPortfolio")
    assert "_pfFetch('/api/shadow')" in loader
    assert "_SHM=" in loader
    # W13 C3: 복기 4축(회고·개선·코호트·스캐너 판정)은 한 그룹이 소유하고, 전부 미산출이면
    # 카드 4장 대신 한 장으로 접힌다 — 카드 호출부는 그 그룹이다.
    assert "pfReviewGroup()" in _fn("renderPortfolio")
    assert "pfScannerMeasureCard(_SHM)" in _fn("pfReviewGroup")

    card = _fn("pfScannerMeasureCard")
    # offline-honest: 리포트 미산출은 사유와 함께 — "측정 0"을 "효과 없음"으로 읽히게 두지 않는다.
    assert "blankBlock" in card and "미측정" in card
    # verdict passthrough 필드 실소비(재계산 0).
    for key in ("accepted_hit_rate", "universe_opportunity_rate", "rejected_missed_rate",
                "per_gate", "recoverable_missed_per_100_admitted", "per_tag",
                "overall_hit_rate", "performance_series", "data_status", "source_file"):
        assert key in card, f"스캐너 측정 카드가 {key} 를 읽지 않는다"


def test_portfolio_wires_unified_holdings_card() -> None:
    """F1(owner 2026-09-03): 보유 포지션을 국장·미장 합쳐 한 카드에 — 단 비교군은 '관측 전용'
    분리 표기(본장부 합산 금지). 국장 = SNAP.positions, 미장 = /api/us/shadow_perf."""
    loader = _fn("loadPortfolio")
    assert "_pfFetch('/api/us/shadow_perf')" in loader and "_US_PERF=" in loader
    assert "pfHoldingsCard(s, _US_PERF)" in _fn("renderPortfolio")

    card = _fn("pfHoldingsCard")
    for key in ("qty_open", "actual_avg_entry", "r_now", "active_sl",          # 국장 행
                "avg_price_usd", "unrealized_usd", "unrealized_r", "stop_usd",  # 미장 행
                "comparison", "관측 전용", "합산 금지", "MANUAL_EXTERNAL"):
        assert key in card, f"통합 보유 카드가 {key} 를 읽지 않는다"
    assert "blank_reason" in card  # 보유 0 은 사유와 함께(사유 없는 빈 칸 금지)


def test_portfolio_wires_regime_plan_card() -> None:
    """DK-17: 국면 배치 플랜(/api/regime_plan)을 포트폴리오 화면이 실fetch·실렌더한다.

    owner 계약(공격·안정 배합·모든 국면 대비)이 화면에 그대로 드러나야 한다 — 국면·3슬리브
    목표·전이 트리거·선행 포지셔닝·ADVISORY_ONLY 각인. 결측은 blankBlock 사유 정직."""
    loader = _fn("loadPortfolio")
    assert "_pfFetch('/api/regime_plan')" in loader and "_RPL=" in loader
    # A6(2026-09-03): 슬리브 갭·구축 문장은 /api/portfolio 소유라 카드가 두 payload 를 받는다.
    assert "pfRegimePlanCard(_RPL, pf)" in _fn("renderPortfolio")

    card = _fn("pfRegimePlanCard")
    assert "blankBlock" in card
    for key in ("trend_state", "volatility_state", "attack_pct", "core_pct", "cash_pct",
                "triggers", "pre_event", "prediction_probability", "survey_consensus",
                "ADVISORY_ONLY", "prior_basis", "degrade_note", "settlement_blank_reason"):
        assert key in card, f"국면 플랜 카드가 {key} 를 읽지 않는다"
    # "어떤 상황되면 뭐" 트리거 표가 실제로 렌더된다
    assert "전이 트리거" in card and "지표 선행 포지셔닝" in card


def test_us_cross_section_screen_card_consumes_its_own_api_and_stays_honest() -> None:
    """US-1 횡단면 스크린은 생산자·API 만 있고 화면 소비자가 0 이었다(§3-O 생산자→소비자).

    미장 카드이므로 색 관례는 서양식(usPct)이고, 결측(모멘텀 미적재·재무 부재)·제외 건수·
    정산 미구현은 숨기지 않고 payload 의 사유 문자열 그대로 낸다."""
    assert "_pfFetch('/api/us/screen')" in _fn("loadUs")
    # W13 C2: 구 'us' 전용 화면 폐기 — 장기 스크린은 포트폴리오 **미장 탭**이 소비한다.
    assert "usScreenCard()" in _fn("renderPortfolio")

    card = _fn("usScreenCard")
    # 부재/손상은 payload 사유 우선 — 화면이 "데이터 없음"으로 뭉개지 않는다.
    assert "blankBlock({blank_reason:d.blank_reason, error:d.error, status:d.status}" in card
    for key in ("d.universe_count", "d.ranked_count", "d.excluded_count",
                "d.exclusion_reason_counts", "d.effective_axis_exposure",
                "d.realized_axis_exposure", "d.family_row_counts",
                "d.design_weight_covered", "d.missing_design_axes", "d.momentum_window",
                "d.fiscal_vintage_summary", "d.notes", "d.source_file"):
        assert key in card, f"스크린 카드가 {key} 를 읽지 않는다"
    # 행 = 심볼·섹터·family percentile·근거 축 원값.
    for key in ("r.family_scores", "r.axis_values", "r.sector", "r.percentile_basis",
                "r.composite_score", "r.market_cap_usd", "r.total_equity_asof",
                "r.median_dollar_volume_usd", "r.shares_asof", "r.blank_reasons",
                "r.flags"):
        assert key in card, f"스크린 행이 {key} 를 읽지 않는다"
    assert "SECTOR_WITH_MARKET_FALLBACK" in card and "섹터+전시장" in card
    assert "실현 노출" in card and "설계상 유효" in card and "등재 표본" in card
    assert "csBar(f.value" in card and "csBar(f.quality" in card and "csBar(f.momentum" in card
    # 미장 축 색 관례(서양식) — 국장 clsOf/pct 를 쓰면 색이 정반대 뜻이 된다.
    assert "usPct(Number(av.momentum_12_1)*100)" in card
    assert "clsOf(" not in card and "pct(av." not in card
    # 포맷터 SSOT — 카드가 toFixed·통화 기호를 직접 조립하지 않는다.
    assert "toFixed(" not in card
    assert "fmtBigUSD(r.market_cap_usd)" in card and "fmtPrice(r.close,'US')" in card
    assert "fmtBigUSD(r.median_dollar_volume_usd)" in card
    assert "60일 중앙" in card
    # 행 클릭 = 미장 분석 진입(국장 openAnalysis 직행 금지 — 시장 각인이 사라진다).
    assert "openMarketSymbol(\\''+esc(sym)+'\\',\\'US\\')" in card
    # 스냅샷 notes 는 요약하지 않고 그대로 싣는다(생산자가 각인한 경계·한계).
    assert "(d.notes||[]).forEach" in card
    assert "기대수익률이 아닙니다" in card

    # 정산기 가동 중 0셀을 "효과 0"으로 읽지 않고 지평 대기로 표시한다.
    cell = _fn("usScrForwardCell")
    assert "fw.settlement_implemented" in cell and "지평 대기" in cell
    block = _fn("usScrForwardBlock")
    assert "fw.settlement_blank_reason" in block and "h.pending_reason" in block
    assert "fw.primary_horizon_days" in block and "fw.required_monthly_observations" in block

    # 결측 사유 통역 — 통역 못 한 코드는 원문 그대로 남긴다(사유 삼킴 금지).
    reason = _fn("usScrReasonKo")
    assert "return s;" in reason
    assert "momentum_history_missing:'가격 원장에 이 종목 봉이 없음'" in _HTML
    assert "liquidity_history_missing:'가격 원장에 유동성 관측 봉이 없음'" in _HTML
    assert "liquidity_window_unusable:'60일 창의 유효 거래대금 봉 부족" in _HTML
    assert "sec_facts_missing:'SEC 재무 미수집'" in _HTML
    assert "financials_filed_after_session:'등재 세션 이후 접수된 공시" in _HTML


def test_us_shadow_perf_card_states_the_current_gap_and_decomposes_exits() -> None:
    """빈 체결 원장과 armed-but-denied 원장을 섞지 않고, 청산 분해도 그대로 보존한다.

    표본이 생기면 사유별 청산 분해와 사다리 티어가 채워지되, 티어는 왕복의 마지막 leg 기준임을
    명시한다(부분익절 leg 은 EXIT_SIGNAL 원장에 있고 이 payload 에 없다)."""
    card = _fn("usPerfCard")
    assert "가동된 적 없" not in card, "구 '가동된 적 없음' 서술이 남아 있다"
    # W13 C3: 진입 보류(왜 못 샀나)와 슬리브 성과는 **자동매매 미장 탭**이 소유한다. 포트폴리오가
    # 같은 사실을 다른 집계 창으로 2벌 그리면 owner 가 어느 쪽이 맞는지 판정하게 된다.
    assert "usEntryDenyBlock" not in _HTML and "usSleevePerfBlock" not in _HTML
    assert "usPerfCrossLink()" in card
    link = _fn("usPerfCrossLink")
    assert "nav(\\'auto\\',{market:\\'US\\'})" in link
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

    # 진입 보류 원장의 통역·표는 자동매매 '왜 못 샀나' 블록이 소유한다(사유 어휘는 그쪽 SSOT).
    whynot = _fn("autoWhyNotBody")
    assert "rows" in whynot and "obsReasonKo" in whynot


# ── DK-18 S7 A6/D4: 3-슬리브 포트폴리오 구축 계획 · 보유 서술 · 슬리브 성과 렌더 ───────────
# 이 4개 테스트의 입력은 **전부 실제 생산자 산출물**이다(손으로 짠 dict 가 아니다) — 렌더러가
# payload 키를 잘못 읽으면 그 자리에서 깨지고, 생산자가 키를 바꿔도 여기서 잡힌다.

#: 조각 구분자. ``_fn`` 은 다음 함수 직전(개행 앞)까지 잘라 오므로 조각을 그냥 이으면 앞 조각의
#: 꼬리 주석이 다음 조각을 통째로 주석 처리한다(조용히 빈 렌더가 되고 테스트만 통과한다).
NEWLINE = "\n"

_STUBS = r"""
function esc(v){return String(v==null?'':v).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');}
function fmtNum(v){if(v==null||v==='')return '—';var n=Number(v);return isFinite(n)?String(n):'—';}
function fmtDec(v,d,o){o=o||{};if(v==null||v===''||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  var n=Number(v);return (o.signed&&n>0?'+':'')+n.toFixed(d==null?2:d);}
function fmtPct(v,o){o=o||{};if(v==null||v===''||!isFinite(Number(v)))return '—';
  return fmtDec(v,(o.digits==null?2:o.digits),o)+'%';}
function fmtFracPct(v,o){return (v==null||!isFinite(Number(v)))?'—':fmtPct(Number(v)*100,o);}
function fmtRate(v){return fmtFracPct(v,{digits:1});}
function fmtR(v,o){return fmtDec(v,2,o);}
function fmtRatio(v,d){return fmtDec(v,d==null?2:d);}
function fmtWon(v){return (v==null||!isFinite(Number(v)))?'—':String(Math.round(Number(v)));}
function fmtSignedWon(v){if(v==null||!isFinite(Number(v)))return '—';var n=Number(v);
  return (n>0?'+':'')+String(Math.round(n));}
function clsOf(v){return v==null?'flat':(Number(v)>0?'up':(Number(v)<0?'down':'flat'));}
function cardT(tier,title,asof,body){return '<card>'+String(title)+'|'+String(body)+'</card>';}
function blankBlock(sec,fb){return '<blank>'+String(fb||'')+'|'+String((sec&&sec.blank_reason)||'')+'</blank>';}
function inlineToken(v){return encodeURIComponent(String(v==null?'':v));}
"""


def _js_fn(name: str) -> str:
    """``_fn`` + 개행. ``_fn`` 은 다음 함수 직전(개행 앞)까지 자르므로 그냥 ``+`` 로 이으면 앞
    조각의 꼬리 주석이 다음 조각을 통째로 주석 처리한다(조용히 빈 렌더가 된다)."""
    return _fn(name) + NEWLINE


def _js_src(start: str, end: str) -> str:
    """desk.html 원문 구간 1개(함수가 아닌 ``var`` 선언 묶음) + 개행."""
    a = _HTML.index(start)
    b = _HTML.index(end, a)
    return _HTML[a:b] + NEWLINE


def _node_run(tmp_path, name: str, source: str) -> str:
    node = shutil.which("node")
    if node is None:
        import pytest

        pytest.skip(f"node 부재 — {name} 런타임 검증 미실행")
    path = tmp_path / f"{name}.js"
    path.write_text(source, encoding="utf-8")
    proc = subprocess.run(
        [node, str(path)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"{name} 런타임 실패:\n{proc.stderr}"
    return proc.stdout


def _real_sleeve_plan() -> dict:
    """실 생산자 2개(``build_regime_plan`` → ``_sleeve_plan``)를 그대로 통과시킨 payload."""
    from stockbot.portfolio.regime_plan import build_regime_plan
    from stockbot.surface.dashboard.portfolio_reader import _sleeve_plan

    plan = build_regime_plan(
        market_context={
            "kospi": {"trend_state": "bull", "volatility_state": "normal"},
            "asof_session": "2026-09-02",
            "source": {"kind": "SCAN_PROVENANCE"},
        },
        candidate_doc=None, core_doc=None, upcoming_events=None,
        trading_date="2026-09-02", now_utc_iso="2026-09-02T04:00:00+00:00",
    )
    buckets = {
        "available": True, "equity_krw": 10_000_000.0,
        "satellite_value_krw": 4_000_000.0, "core_value_krw": 0.0,
        "cash_krw": 6_000_000.0, "blank_reason": None, "stale_row": False,
    }
    rows = [
        {"symbol": "005930", "sleeve": "DAY", "sleeve_source": "style_at_entry",
         "market_value_krw": 3_000_000.0},
        {"symbol": "000660", "sleeve": "SWING", "sleeve_source": "style_at_entry",
         "market_value_krw": 500_000.0},
        # A3 착지 전 스냅샷 행 = 슬리브 미상(어느 갭에도 합산되지 않는 격리 행).
        {"symbol": "035720", "market_value_krw": 500_000.0},
    ]
    return {"plan": plan, "sleeve_plan": _sleeve_plan(
        {"status": "OK", "plan": plan, "source_file": "regime_plan_2026-09-02.json"},
        buckets, rows,
    )}


def test_regime_plan_card_renders_sleeve_targets_gap_and_discipline_in_node_vm(tmp_path) -> None:
    """A6: 4버킷 스트립·갭 4행+미상 격리행·분해 근거 배지·규율 표·시장 범위·브리핑 문장.

    표에는 payload 값과 이름만 들어가고 해석 문장은 서버 narrative 만 실린다(§7-6-b) — 화면이
    임계·비율을 스스로 계산하면 그 순간 두 번째 SSOT 가 된다.
    """
    real = _real_sleeve_plan()
    case = (
        "const plan=" + json.dumps(real["plan"], ensure_ascii=False) + ";\n"
        "const pf={sleeve_plan:" + json.dumps(real["sleeve_plan"], ensure_ascii=False) + "};\n"
        "process.stdout.write(rpSleeveSection(plan, pf));\n"
    )
    rendered = _node_run(tmp_path, "desk_sleeve_section_case", _STUBS
        + _js_src("var RP_SLEEVE_KO=", "\nfunction rpRuleValue(")
        + _js_fn("rpRuleValue") + _js_fn("rpSleeveStrip") + _js_fn("rpSleeveGapTable")
        + _js_fn("rpSplitBadge") + _js_fn("rpSleeveNarrative") + _js_fn("rpSleeveCoverage")
        + _js_fn("rpDisciplineTable")
        + _js_fn("rpMarketScope") + _js_fn("rpSleeveSection") + case)

    by_sleeve = real["plan"]["targets"]["by_sleeve"]
    # ① 4버킷 + 갭 4행: 목표는 플랜 값 그대로 찍힌다(화면 재계산 0).
    for label in ("단타", "스윙", "장투(코어)", "현금"):
        assert label in rendered
    assert f"{by_sleeve['DAY']['pct']:.2f}%" in rendered
    assert f"{by_sleeve['SWING']['pct']:.2f}%" in rendered
    assert "갭(%p)" in rendered and "갭(원)" in rendered
    # ② 미상 격리 행 — 사유 코드와 건수가 보이고 어느 슬리브에도 합산되지 않는다.
    assert "슬리브 미상" in rendered and "SLEEVE_FIELD_ABSENT 1건" in rendered
    # ③ 분해 근거: 실측이 아니라 prior 이고 owner 결정 대기라는 사실이 값 옆에 남는다.
    assert "UNMEASURED_PRIOR" in rendered and "owner 결정 대기" in rendered
    # ④ 규율 표 — 값 + 출처 + 출처 종류(화면 하드코딩 0).
    # STR-3(2026-09-15): 단타 슬리브 규율 행과 "장마감 강제청산" 규율은 함께 삭제됐다 —
    # 규율 표는 SWING + CORE 다.
    swing_rules = real["plan"]["sleeve_discipline"]["SWING"]["rules"]
    assert "최대 손절폭(비율)" in rendered
    assert str(swing_rules["max_stop_pct"]["value"]) in rendered
    assert swing_rules["max_stop_pct"]["source"] in rendered
    assert "dataclass_default" in rendered
    assert "트리거 대기(거래일)" in rendered
    assert "장마감 강제청산" not in rendered
    # ⑤ 시장 범위 — 미장은 UNSUPPORTED + 부재 능력(중립 위장 금지).
    assert "UNSUPPORTED" in rendered and "us_regime_board" in rendered
    # ⑥ 구축 계획 브리핑 = 서버 문장 **그대로**(화면 재조립 0).
    for sentence in real["sleeve_plan"]["narrative"]["sentences"]:
        assert esc_like(sentence) in rendered
    # ⑦ 표는 국소 스크롤을 소유한다(문서 가로 overflow 금지 규율).
    assert rendered.count('class="tbl-wrap"') >= 2


def esc_like(text: str) -> str:
    """desk 의 ``esc`` 와 같은 치환(테스트 스텁과 동일 규칙)."""
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def test_a_missing_regime_plan_still_shows_holdings_and_the_reason(tmp_path) -> None:
    """§3-O⑤: 목표가 없다고 **실보유 배치와 사유를 지우지 않는다**(빈 칸 = 거짓 정상).

    플랜 부재는 카드 전체를 blankBlock 으로 접던 자리였다 — 이제 사유를 내면서 실보유 4행과
    미상 격리 행을 그대로 렌더한다. 규율·시장 범위는 플랜이 없으므로 "없다 + 왜"로 남는다.
    """
    from stockbot.surface.dashboard.portfolio_reader import _sleeve_plan

    sleeve_plan = _sleeve_plan(
        {
            "status": "MISSING", "plan": None,
            "blank_reason": "국면 플랜 미산출 — 분석 워커 desk-regime-plan 슬롯 미산출",
        },
        {
            "available": True, "equity_krw": 10_000_000.0,
            "satellite_value_krw": 4_000_000.0, "core_value_krw": 0.0,
            "cash_krw": 6_000_000.0, "blank_reason": None, "stale_row": False,
        },
        [{"symbol": "005930", "sleeve": "DAY", "sleeve_source": "style_at_entry",
          "market_value_krw": 4_000_000.0}],
    )
    case = (
        "const pf={sleeve_plan:" + json.dumps(sleeve_plan, ensure_ascii=False) + "};\n"
        "process.stdout.write(rpSleeveSection(null, pf));\n"
    )
    rendered = _node_run(tmp_path, "desk_sleeve_missing_plan_case", _STUBS
        + _js_src("var RP_SLEEVE_KO=", "\nfunction rpRuleValue(")
        + _js_fn("rpRuleValue") + _js_fn("rpSleeveStrip")
        + _js_fn("rpSleeveGapTable") + _js_fn("rpSplitBadge") + _js_fn("rpSleeveNarrative")
        + _js_fn("rpSleeveCoverage")
        + _js_fn("rpDisciplineTable") + _js_fn("rpMarketScope") + _js_fn("rpSleeveSection")
        + case)

    assert "MISSING" in rendered and "desk-regime-plan" in rendered
    assert "40.00%" in rendered            # 실보유(단타 400만 / 자본 1,000만)는 살아 있다
    assert "60.00%" in rendered            # 현금 600만
    assert "슬리브 규율" in rendered and "지평 분해(A2) 이전" in rendered
    # 카드의 플랜-부재 분기도 같은 섹션을 렌더한다(접어 숨기지 않는다).
    assert "rpSleeveSection(null, pf)" in _fn("pfRegimePlanCard")


def test_seed_advice_renders_the_sleeve_axis_even_when_the_symbol_axis_is_missing(
    tmp_path,
) -> None:
    """A6-②: 종목 목표 원장이 없어도(현 라이브 상태) 슬리브 충전 축은 독립으로 렌더된다."""
    from stockbot.surface.dashboard.portfolio_reader import SEED_DEPOSIT_AXIS, _seed_sleeve_axis

    sleeve_plan = _real_sleeve_plan()["sleeve_plan"]
    rows, allocation = _seed_sleeve_axis(sleeve_plan)
    seed = {
        "status": "MISSING",
        "blank_reason": "편입한 목표가 없어 부족분을 낼 수 없습니다 — 편입 후 산출됩니다.",
        "shortfall_krw": None,
        "by_sleeve": rows, "allocation_ratio": allocation,
        "deposit_axis": dict(SEED_DEPOSIT_AXIS),
    }
    case = (
        "const pf={seed_advice:" + json.dumps(seed, ensure_ascii=False) + "};\n"
        "process.stdout.write(pfSeedAdviceBlock(pf));\n"
    )
    rendered = _node_run(tmp_path, "desk_seed_sleeve_case", _STUBS
        + _js_src("var RP_SLEEVE_KO=", "\nfunction rpRuleValue(")
        + _js_fn("pfSeedAdviceBlock") + _js_fn("pfSeedSleeveBlock") + case)

    assert "편입한 목표가 없어" in rendered          # 종목 축 사유는 사라지지 않는다
    assert "충전 배분 — 지평 슬리브 축" in rendered   # 슬리브 축은 그래도 나온다
    assert "장투(코어)" in rendered and "채우는 경로" in rendered
    assert "SLEEVE_GAP_KRW" in rendered
    assert "UNSUPPORTED" in rendered and "deposit_ledger_event" in rendered
    assert '<div class="tbl-wrap">' in rendered


def test_position_narrative_drilldown_renders_six_sections_in_node_vm(tmp_path) -> None:
    """D4: 드릴다운이 D1 서술 6섹션·인용 근거·비교군 lane·미조인 사유를 그대로 보여준다."""
    from stockbot.surface.dashboard.position_narrative_reader import PositionNarrativeReader

    row = {
        "trade_id": "T-1001", "symbol": "005930", "name": "삼성전자",
        "entry_price": 71000.0, "actual_avg_entry": 71000.0, "current_price": 74500.0,
        "r_now": 1.75, "active_sl": 70500.0, "initial_stop": 69000.0,
        "position_state": "TP1_TAKEN", "strategy_id": "S04_swing_breakout",
        "situation": "TREND_CONTINUATION", "target_policy": "RUNNER_TRAIL",
        "originating_scenario_id": "SCN-9001", "originating_scenario_revision": "rev-3",
        "bar_revision": "bar-20260902", "qty_initial": 30, "qty_open": 15,
        "per_share_risk": 2000.0, "total_1r_frozen": 60000.0,
        "ownership": "BOT_SHADOW", "execution_authority": "SHADOW_ONLY",
        "style_at_entry": "SWING",
        "_position_detail": {
            "position_id": "T-1001", "symbol": "005930",
            "originating_scenario_status": "PINNED",
            "originating_scenario": {
                "scenario_id": "SCN-9001", "scenario_revision": "rev-3",
                "playbook": "SWING_BREAKOUT", "entry_band": [70500.0, 71500.0],
                "legs": [{"leg": 1, "entry_price": 71000.0, "source": "structure"}],
                "planned_stop": 69000.0, "planned_target": 78000.0,
                "valid_until": "2026-09-05T06:00:00+00:00",
                "invalidation_predicates": ["CLOSE_BELOW_SUPPORT"],
            },
        },
    }
    snapshot = {
        "schema_version": "surface_snapshot.v1", "data_status": "live",
        "generated_at_utc": "2026-09-02T06:00:00+00:00",
        "positions": {"rows": [row], "blank_reason": None, "error": None},
        # 같은 종목의 **오늘** 후보(시나리오 identity 불일치) — 붙이지 않고 사유만 남아야 한다.
        "candidates": {"items": [{
            "symbol": "005930", "candidate_id": "CAND-TODAY",
            "bar_revision": "bar-20260903", "thesis_text": "오늘 논지(붙이면 안 된다)",
            "scenario_match_set": {"outcomes": [
                {"scenario_id": "SCN-TODAY", "revision": "rev-1", "status": "SUPPORTED"}
            ]},
        }]},
    }
    payload = PositionNarrativeReader(lambda: snapshot).state()
    case = (
        "const d=" + json.dumps(payload, ensure_ascii=False) + ";\n"
        # 같은 식별자·다른 lane: 비교군 arm 을 지정하면 본장부 서술이 붙으면 안 된다.
        "process.stdout.write(pnarBodyHtml(d,'T-1001','KR','')+'\\n@@@\\n'"
        "+pnarBodyHtml(d,'없는ID','KR','')+'\\n@@@\\n'"
        "+pnarBodyHtml(d,'T-1001','KR','RULE_ELIGIBLE_ALL'));\n"
    )
    out = _node_run(tmp_path, "desk_position_narrative_case", _STUBS
        + _js_src("var RP_SLEEVE_KO=", "\nfunction rpRuleValue(")
        + _js_src("var PNAR_SECTION_KO=", "\nvar _PNAR=")
        + _js_fn("pnarSectionHtml") + _js_fn("pnarCoverageChip")
        + _js_fn("pnarCardHtml") + _js_fn("pnarBodyHtml") + case)
    rendered, missing, wrong_lane = out.split("\n@@@\n")

    for label in (
        "왜 들어갔나", "원 시나리오(진입 당시 계획)", "지금 상태",
        "무효화 조건", "계획상 다음 행동", "리스크 단위(R) 진행",
    ):
        assert label in rendered
    assert "SWING_BREAKOUT" in rendered and "SCN-9001" in rendered
    assert "슬리브 스윙" in rendered and "POSITION_STYLE_AT_ENTRY" in rendered
    # 인용 근거는 값과 **원장 출처 실명**을 함께 보인다.
    assert "인용 근거" in rendered and "shadow_book.positions" in rendered
    # 오늘 후보로 대체하지 않았다는 사실이 화면에 남는다(조용한 대체 금지).
    assert "NO_IDENTITY_MATCH" in rendered and "오늘 논지(붙이면 안 된다)" not in rendered
    assert "ADVISORY_ONLY" in rendered
    # S9-c: 커버리지 분자(실데이터로 채워진 섹션 수)는 **조립기가 세어** payload 로 오고 화면은
    # 그 값을 그대로 놓는다 — 키 이름이 바뀌면 여기서 깨진다(뮤테이션 락).
    coverage = payload["rows"][0]["coverage"]
    assert coverage["filled"] == 6 and coverage["total"] == 6
    assert coverage["basis"] == "VALID_SECTIONS" and coverage["unfilled_sections"] == []
    assert f"근거 채움 {coverage['filled']}/{coverage['total']}" in rendered
    # 없는 포지션은 빈 칸이 아니라 사유다.
    assert "찾지 못했" in missing or "없습니다" in missing
    # 같은 식별자라도 비교군 lane 을 요구하면 본장부 서술을 붙이지 않는다(오인 표시 차단).
    assert "SWING_BREAKOUT" not in wrong_lane
    assert "찾지 못했" in wrong_lane or "없습니다" in wrong_lane


def test_sleeve_performance_tables_render_for_both_markets_in_node_vm(tmp_path) -> None:
    """A6-④: 국장·미장 슬리브 성과가 4행(DAY/SWING/CORE/UNKNOWN)·판정·결손 사유로 렌더된다.

    W13 C3: 두 표의 **자리가 갈렸다** — 국장 표는 포트폴리오 성과 그룹(pfSleevePerfCard)이,
    미장 표는 자동매매 미장 탭(autoSleeveBody)이 소유한다(구 usSleevePerfBlock 은 포트폴리오
    안에서 자동매매와 같은 사실을 2벌로 그리던 자리라 폐기). 입력은 둘 다 **실판독기 산출**이고,
    미장 쪽은 자동매매 조립기(AutoDeskReader)의 공개 계약(state → sleeve_perf)을 그대로 쓴다."""
    from stockbot.surface.dashboard.auto_desk_reader import AutoDeskReader
    from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader
    from stockbot.surface.dashboard.us_shadow_perf_reader import UsShadowPerfReader

    kr = ShadowPerfReader(tmp_path / "kr", mode="counterfactual")._by_sleeve([], False)
    us_by_sleeve = UsShadowPerfReader(
        tmp_path / "usled", tmp_path / "usstate", mode="counterfactual",
    )._by_sleeve([], {})
    us_block = AutoDeskReader(
        snapshot_fn=lambda: {},
        control_fn=lambda: {},
        ledger_dir=tmp_path / "led",
        us_ledger_dir=tmp_path / "usled2",
        us_perf_fn=lambda: {"by_sleeve": us_by_sleeve},
    ).state("US", "2026-09-05")["sleeve_perf"]
    case = (
        "const kr={available:false, by_sleeve:" + json.dumps(kr, ensure_ascii=False) + "};\n"
        "const us=" + json.dumps(us_block, ensure_ascii=False) + ";\n"
        "process.stdout.write(pfSleevePerfCard(kr)+'\\n@@@\\n'+autoSleeveBody(us,'US'));\n"
    )
    out = _node_run(tmp_path, "desk_sleeve_perf_case", _STUBS
        + _js_src("var RP_SLEEVE_KO=", "\nfunction rpRuleValue(")
        # W7(2026-09-05): CORE 행의 기간수익률·보유·회전율 축(R 축이 없는 슬리브의 사전 등록 1차
        # 축)을 내는 두 헬퍼와 그 USD 포매터가 표의 일부가 됐다 — 빠지면 ReferenceError 다.
        + _js_fn("usdText") + _js_fn("sleeveAltAxisRow") + _js_fn("sleeveReasonText")
        + _js_fn("sleevePerfTable") + _js_fn("pfSleevePerfCard")
        + _js_fn("autoMoney") + _js_fn("autoSleeveBody") + _js_fn("autoSleeveRevisionNote") + case)
    kr_html, us_html = out.split("\n@@@\n")

    assert kr_html.count("<tr><td class=\"l\">") >= 4  # DAY·SWING·CORE·UNKNOWN 4행
    assert "단타" in kr_html and "스윙" in kr_html and "장투(코어)" in kr_html
    assert "평균 net R" in kr_html and "최대낙폭(R)" in kr_html
    assert "회전율 UNKNOWN" in kr_html      # 값 없음을 0 으로 채우지 않는다
    assert "크기 비교하지 말고" in kr_html or "순위표에 세우지 말고" in kr_html
    for html in (kr_html, us_html):
        assert "INSUFFICIENT" in html      # 사전 등록 판정(표본 0 → 평가 불가)
        assert '<div class="tbl-wrap">' in html
        assert "DAY" in html and "SWING" in html and "CORE" in html
    # CORE 행의 라벨은 시장마다 다르다 — **장부가 있느냐**가 갈랐다(W7 2026-09-05):
    #   KR = UNSUPPORTED(코어 회계의 소유자가 portfolio_reader 라 이 표에서 집계하지 않는다)
    #   US = 실집계(us_core_book 신설) → 표본 0 은 0 이 아니라 INSUFFICIENT_SAMPLE
    assert "UNSUPPORTED" in kr_html
    assert "INSUFFICIENT_SAMPLE" in us_html
    # 미장만: 슬리브 선언 계보 스탬프 관측 — 카드가 자리를 옮길 때 이 축도 함께 옮겨야 한다
    # (표만 옮기고 계보를 두고 오면 "스탬프 없는 성과"인지 알 수 없다).
    assert "슬리브 선언 계보" in us_html and "미스탬프" in us_html


def test_holdings_card_offers_the_narrative_drilldown_for_both_books() -> None:
    """D4 배선 락: 보유 표의 국장·미장 행이 모두 서술 드릴다운을 연다(한쪽만 배선되면 red)."""
    card = _fn("pfHoldingsCard")
    assert "pnarDrillRow(r.trade_id, 7, 'KR', '')" in card
    # 미장 표는 본장부와 비교군 arm 이 같은 렌더러를 쓰므로 arm 을 그대로 넘겨야 lane 이 갈린다.
    assert "pnarDrillRow(r.trade_id, 7, 'US', arm)" in card
    assert "usTbl(rows, arm)" in card and "function usTbl(rows, arm)" in card
    assert "/api/position_narrative" in card
    assert "pfRegimePlanCard(_RPL, pf)" in _HTML  # 슬리브 갭은 portfolio payload 를 받는다
    assert "pfSleevePerfCard(_PERF)" in _HTML


# ══ W5-a 데스크 시각 SSOT 회귀 잠금 ═════════════════════════════════════════
# owner 지적("삐쭉삐쭉하고 위치 안 맞는 것들")의 근본은 데스크가 간격·소제목·상태색을 **두 어휘로**
# 말한 것이다: CSS 토큰 층과 렌더러의 인라인 style 이 서로 다른 픽셀 격자를 쓰고, 카드 안 소제목은
# 각주 클래스(.note)에 인라인 font-weight 를 얹어 만들었으며, 상태 배지는 팔레트에 없는 키를
# 무채색으로 지웠다. 아래 네 개가 그 세 어휘를 각각 한 축으로 잠근다.

_SPACING_GRID = {0, 2, 4, 6, 8, 10, 12, 16, 20, 24, 28, 32, 36, 40, 48, 56, 64, 72, 80, 96}
_SPACING_DECL = re.compile(
    r"\b(?:margin|padding|gap|row-gap|column-gap)(?:-top|-bottom|-left|-right)?\s*:\s*[^;{}\"']*"
)


def _css_text() -> str:
    return _HTML[_HTML.index("<style>") : _HTML.index("</style>")]


def _offgrid(fragment: str) -> list[str]:
    out = []
    for decl in _SPACING_DECL.finditer(fragment):
        for raw in re.findall(r"(\d+(?:\.\d+)?)px", decl.group(0)):
            value = float(raw)
            if value != int(value) or int(value) not in _SPACING_GRID:
                out.append(decl.group(0).strip())
                break
    return out


def test_desk_css_spacing_uses_one_grid() -> None:
    """간격은 CSS 층과 인라인 style 층이 **같은 격자**를 쓴다(격자 밖 픽셀 0).

    홀수 간격이 섞이면 같은 역할의 카드끼리 줄 높이가 1~2px 어긋나 화면이 삐쭉해진다. CSS 만
    잠그면 렌더러의 인라인 style 이 두 번째 격자를 만들어 같은 병이 재발하므로 두 층을 함께 본다."""
    css_bad = _offgrid(_css_text())
    assert not css_bad, f"CSS 간격 격자 밖: {css_bad[:8]}"

    inline_bad: list[str] = []
    for attr in re.finditer(r'style="([^"]*)"', _HTML[_HTML.index("</style>") :]):
        inline_bad += _offgrid(attr.group(1))
    assert not inline_bad, f"인라인 간격 격자 밖: {inline_bad[:12]}"


def _cell_classes(tag: str, row: str) -> list[str]:
    out: list[str] = []
    for cell in re.finditer(rf"<{tag}([^>]*?)>", row):
        attrs = cell.group(1)
        found = re.search(r'class="([^"]*)"', attrs)
        span = re.search(r"colspan=.?(\d+)", attrs)
        out += [found.group(1) if found else ""] * (int(span.group(1)) if span else 1)
    return out


def test_desk_tables_align_header_and_cell_by_column() -> None:
    """표의 열 정렬은 헤더와 셀이 같아야 한다(.l 좌측 · 그 외 우측).

    헤더만 우측이고 셀은 좌측이면 열 축이 둘로 갈려 표가 어긋나 보인다. 렌더된 화면으로만 보면
    데이터가 없는 표(빈 원장)는 검사에서 빠지므로, 템플릿 문자열 자체에서 thead 와 바로 뒤따르는
    행 템플릿을 짝지어 본다."""
    mismatches: list[str] = []
    for head in re.finditer(r"<thead>(.*?)</thead>", _HTML, re.S):
        rows = re.findall(r"<tr[^>]*>(.*?)</tr>", head.group(1), re.S) or [head.group(1)]
        th = _cell_classes("th", rows[-1])
        rest = _HTML[head.end() :]
        stop = re.search(r"\n(function |</script>|<thead>)", rest)
        window = rest[: stop.start()] if stop else rest[:3000]
        body = re.search(r"<tr[^>]*>((?:(?!</tr>).)*?<td.*?)</tr>", window, re.S)
        if body is None or len(re.findall(r"<td", body.group(1))) < 2:
            continue  # 그룹 머리행(td 1개 + colspan 전열)은 열 정렬 대상이 아니다
        td = _cell_classes("td", body.group(1))
        if len(td) != len(th):
            continue
        labels = [
            re.sub(r"<[^>]+>", "", x).strip()[:14]
            for x in re.findall(r"<th[^>]*>(.*?)</th>", rows[-1], re.S)
        ]
        for i, (h, d) in enumerate(zip(th, td, strict=True)):
            if ("l" in h.split()) != ("l" in d.split()):
                line = _HTML[: head.start()].count("\n") + 1
                label = labels[i] if i < len(labels) else "?"
                mismatches.append(f"desk.html:{line} col{i}({label!r}) th={h!r} td={d!r}")
    assert not mismatches, "표 열 정렬 불일치: " + " · ".join(mismatches)


def test_desk_status_badges_stay_visible_even_for_unknown_states() -> None:
    """생산자가 새 상태 키를 내놔도 배지는 사라지지 않는다(무색 = 상태 소멸).

    실사고: MEASURED·WARN·WARNING·INSUFFICIENT_SAMPLE·소문자 offline 이 팔레트에 없어 배경도
    글자색도 못 받고 화면에서 지워졌다. 잠그는 것은 키 목록이 아니라 ①기본형이 보이는 칩이라는
    것과 ②소문자 어휘를 클래스에 그대로 넣지 않는다는 규칙이다."""
    css = _css_text()
    base = re.search(r"\n  \.hbadge\{([^}]*)\}", css)
    assert base is not None, ".hbadge 기본형 규칙이 사라졌다"
    for required in ("background:", "color:", "border:"):
        assert required in base.group(1), f".hbadge 기본형에 {required} 가 없다(미지 상태가 투명해진다)"

    # 팔레트 키는 대문자 한 축 — 소문자 키가 다시 생기면 렌더 지점 정규화와 어긋난다.
    lowercase = [k for k in re.findall(r"\.hbadge\.([A-Za-z_]+)", css) if k != k.upper()]
    assert not lowercase, f"소문자 hbadge 팔레트 키: {lowercase}"

    # 렌더 지점 정규화(생산자 어휘는 대소문자가 섞여 온다)
    assert ".toUpperCase()" in _fn("blankBlock")
    # 정규화 자리는 시장 탭 부품 하나다(구 scanTabsHtml 전용 구현 폐기).
    assert "String(m.status||'').toUpperCase()" in _fn("marketTabs")

    # 정의 없는 CSS 변수는 색을 못 주고 조용히 사라진다(폴백 없는 사용만 본다).
    # 실사고로 걷어낸 것: --text-1/--bg(선택 렌즈) · --muted(스크린 4번째 막대) · --bg-2(주차 머리행).
    # 남은 --danger 2건은 traderAdviceCard 안에 있고 그 함수는 다른 세션이 편집 중이라 손대지
    # 않았다 — 실패 문구가 빨강이 아니라 각주 회색으로 나온다(열린 결함, 소유 = 그 함수 작업자).
    # 새 미정의 변수가 생기거나 --danger 가 이 함수 밖으로 번지면 red 가 된다.
    defined = set(re.findall(r"(--[a-z0-9-]+)\s*:", _HTML))
    used = {m.group(1) for m in re.finditer(r"var\((--[a-z0-9-]+)\)", _HTML)}
    undefined = sorted(used - defined - {"--danger"})
    assert not undefined, f"새 미정의 CSS 변수: {undefined}"
    assert _HTML.count("var(--danger)") == _fn("traderAdviceCard").count("var(--danger)")


def test_desk_card_subheadings_use_one_class() -> None:
    """카드 안 소제목은 .sec-h 한 클래스가 소유한다(각주 클래스 + 인라인 굵기 승격 금지).

    구 방식은 각주(.note 11px/--text-3)나 .eyebrow(10px 대문자·자간 .11em — 한글에서는 자간만
    벌어진다)에 인라인 font-weight:700 과 제각각의 위 여백(0·8·9·10·12·13·14px)을 얹어 소제목을
    흉내냈다. 제목이 본문보다 흐리고 카드마다 줄이 어긋나던 원인이다."""
    css = _css_text()
    assert re.search(r"\n  \.sec-h\{[^}]*font-weight:700[^}]*\}", css)
    assert ".sec-h:first-child{margin-top:0;}" in css
    assert _HTML.count('class="sec-h"') + _HTML.count('class="sec-h tight"') >= 50

    # 블록 소제목을 인라인 굵기로 다시 만들면 red — 인라인 라벨(span)은 이 역할이 아니다.
    revived = [
        m.group(0)
        for m in re.finditer(r'<(?:div|p) class="(?:note|eyebrow)" style="[^"]*font-weight:7', _HTML)
    ]
    assert not revived, f"소제목을 인라인 굵기로 되살린 자리: {revived[:5]}"


# ══ W13 C1 셸·모바일·격자·IA 회귀 잠금 ═══════════════════════════════════════
# owner 관찰(2026-09-06): "모바일에서 사이드바 때문에 화면이 세로로 길어진다 · 빈 공간 많은 박스".
# 인벤토리 실측이 짚은 원인은 셋이다 ①레일이 모바일에서도 상시 좌측 컬럼(navitem 11개 × 44px =
# 세로 484px)이라 본문 폭이 300px 로 눌린다 ②같은 max-width:1100px 를 두 층이 상충 지정해 앞
# 선언이 사문 ③빈 카드가 최소높이 320px 사각형으로 남는다. 아래 잠금은 그 셋의 재발을 막는다.


def test_mobile_uses_a_bottom_tab_bar_instead_of_a_permanent_side_rail() -> None:
    css = _css_text()
    mobile = css[css.index("@media (max-width:820px){", css.index("셸 반응형 3단")) :]
    mobile = mobile[: mobile.index("\n  }")]
    # 하단 고정 가로 탭바(좌측 세로 컬럼 아님)
    assert "position:fixed" in mobile and "bottom:0" in mobile and "flex-direction:row" in mobile
    # 터치 타깃·안전영역·본문 하단 여백(마지막 행이 탭바에 가려지지 않는다)
    assert "min-height:56px" in mobile
    assert "env(safe-area-inset-bottom)" in mobile
    assert "calc(64px + env(safe-area-inset-bottom))" in mobile
    # 5칸 = 주요 4 + 더보기. 나머지 화면은 시트로 내려가고 사라지지 않는다.
    assert ".rail .navitem,.rail .rail-spacer{display:none}" in mobile
    assert ".rail .navitem[data-primary],.rail .navmore{display:flex" in mobile
    # 현재 화면 표시
    assert ".rail .navitem.active::after{" in mobile
    # 모바일에서 /atlas 도달 경로가 다시 죽지 않는다(구 규칙은 링크까지 숨겼다)
    assert ".titlebar button.theme-btn{display:none}" in mobile
    assert ".titlebar .theme-btn{display:none}" not in css
    # 820~1100px 은 아이콘 레일(라벨 숨김) — 44px 타깃 유지
    icon_rail = css[css.index("@media (max-width:1100px){", css.index("셸 반응형 3단")) :]
    icon_rail = icon_rail[: icon_rail.index("\n  }")]
    assert ".rail{flex-basis:60px;padding:12px 8px}" in icon_rail
    assert ".rail .navitem span:not(.glyph){display:none}" in icon_rail
    assert ".rail .navitem{justify-content:center;min-height:44px" in icon_rail


def test_rail_rules_live_in_one_place_so_breakpoints_cannot_contradict() -> None:
    """구 결함: 같은 max-width:1100px 를 기본 층(64px+라벨숨김)과 Atlas 층(144px+라벨표시)이
    서로 다르게 말해 앞 선언 3줄이 사문이었다(인벤토리 §4-2). 레일 선언 자리를 센다."""
    css = _css_text()
    blocks = re.findall(r"\.rail\{", css)
    # ①기본 층 1 + ②Atlas 층 1 + ③아이콘 레일 1 + ④하단 탭바 1
    assert len(blocks) == 4, f".rail 선언 {len(blocks)}곳 — 반응형 규칙이 다시 흩어졌다"
    assert ".rail{flex-basis:144px}" not in css and ".rail{flex-basis:58px" not in css


def test_empty_cards_keep_their_reason_and_cannot_become_blank_boxes() -> None:
    css = _css_text()
    assert ".card-empty{padding:0}" in css
    # 고정 높이 금지(격자·빈 카드 양쪽)
    assert "min-height:320px" not in css and "min-height:140px" not in css
    assert (
        ".grid-auto, .pf-row{display:grid; grid-template-columns:repeat(auto-fit,minmax(300px,1fr));"
        in css
    )
    body = _fn("emptyCard")
    assert "사유 미각인" in body, "사유 없는 빈칸이 정상처럼 렌더된다"
    assert "blankBlock(" in body, "빈 상태 렌더러가 두 벌이 됐다(이원화)"


_SHELL_VM_STUBS = """
var window={addEventListener:function(){}};
var SNAP={}, _surfaceScope='full', curView='brief', lastList='scan';
// 실제 RENDER_FNS 선언(추출 구간에 포함)이 참조하는 렌더 함수만 스텁으로 채운다 —
// 표를 여기서 다시 만들면 화면 목록이 두 벌이 되어 드리프트를 못 잡는다.
var renderCalls=[];
function renderBrief(){ renderCalls.push('brief'); }
function renderPortfolio(){ renderCalls.push('portfolio'); }
function renderSearch(){ renderCalls.push('search'); }
function renderScan(){ renderCalls.push('scan'); }
function renderWatch(){ renderCalls.push('watch'); }
function renderScreener(){ renderCalls.push('screener'); }
function renderAuto(){ renderCalls.push('auto'); }
function renderAccount(){ renderCalls.push('account'); }
function renderSystem(){ renderCalls.push('system'); }
function renderBrain(){ renderCalls.push('brain'); }
function renderLearn(){ renderCalls.push('learn'); }
function renderLibrary(){ renderCalls.push('library'); }
function toast(){} function startAccountQuoteWatch(){} function stopQuoteWatch(){}
// C2: nav 는 화면별 섹션만 받는다(전체 문서 요청은 계약이 없을 때만). 두 적재기를 다 스텁한다.
var surfaceCalls=[];
function loadFullSurface(){ surfaceCalls.push('full'); _surfaceScope='full'; _surfaceHave=null;
  return {then:function(f){ f(SNAP); return {catch:function(){}}; }}; }
function loadViewSurface(sections){ surfaceCalls.push(sections.join(','));
  _surfaceScope='sections'; _surfaceHave={};
  sections.forEach(function(k){ _surfaceHave[k]=1; });
  return {then:function(f){ f(SNAP); return {catch:function(){}}; }}; }
function renderStatus(){}
function esc(s){ return String(s==null?'':s); }
function fmtNum(v){ return String(v==null?'':v); }
function tabAttrs(g,k,sel,c){ return ' role="tab" id="tab-'+g+'-'+k+'" aria-selected="'+(sel?'true':'false')+'"'; }
function krRegularOpenNow(){ return false; }
function usRegularOpenNow(){ return false; }
var _store={};
var localStorage={getItem:function(k){ return Object.prototype.hasOwnProperty.call(_store,k)?_store[k]:null; },
                  setItem:function(k,v){ _store[k]=String(v); }};
var location={hash:''}, history={replaceState:function(a,b,url){ location.hash=String(url); }};
function _el(id, attrs){
  return {id:id, hidden:true, innerHTML:'', scrollTop:0, attrs:attrs||{},
    classList:{_s:{}, add:function(c){this._s[c]=1;}, remove:function(c){delete this._s[c];},
      toggle:function(c,on){ if(on) this._s[c]=1; else delete this._s[c]; },
      contains:function(c){ return !!this._s[c]; }},
    getAttribute:function(k){ return this.attrs[k]; },
    setAttribute:function(k,v){ this.attrs[k]=v; },
    addEventListener:function(){}, focus:function(){}, click:function(){}};
}
var _els={main:_el('main'), subnav:_el('subnav'), navSheet:_el('navSheet'),
          navSheetList:_el('navSheetList'), navMoreBtn:_el('navMoreBtn')};
var VIEWS=['brief','portfolio','search','scan','watch','screener','auto','account','system','brain','learn','library','analysis'];
VIEWS.forEach(function(v){ _els['v-'+v]=_el('v-'+v); });
var RAIL=['brief','auto','scan','portfolio','search','account','system','brain'].map(function(v){
  return _el('nav-'+v,{'data-nav':v}); });
function $(id){ return _els[id]||null; }
var document={
  getElementById:function(id){ return _els[id]||null; },
  querySelectorAll:function(sel){
    if(sel==='.view') return VIEWS.map(function(v){ return _els['v-'+v]; });
    if(sel==='.navitem') return RAIL;
    return [];
  },
  querySelector:function(sel){ return /data-nav=/.test(sel) ? {textContent:'!'} : null; }
};
function railActive(){
  var out=[];
  RAIL.forEach(function(e){ if(e.classList.contains('active')) out.push(e.attrs['data-nav']); });
  return out;
}
"""

_SHELL_VM_CASE = """
var out={};
// (1) 폐기 화면 us -> 자동매매 US 탭(기존 링크·해시가 죽지 않는다)
nav('us');
out.usRedirect={view:curView, market:viewMarket('auto'), rail:railActive(), hash:location.hash};
// (2) 흡수 완료 — 'us' 는 화면이 아니라 리다이렉트 토큰이다(direct 로도 그 화면이 열리지 않는다).
nav('us',{direct:true});
out.usDirect={view:curView, rail:railActive(), subnav:$('subnav').innerHTML,
              renderable:!!RENDER_FNS['us'], owned:!!SCREEN_OF['us']};
// (3) 관심종목·검색식 = 시장 후보 화면의 서브 화면
nav('watch');
out.watch={view:curView, rail:railActive(), subnav:$('subnav').innerHTML};
nav('screener');
out.screener={view:curView, rail:railActive(), subnav:$('subnav').innerHTML};
// (4) 학습·자료실 = 지도·자료실 화면의 서브 화면(구조도 포함 3개)
nav('learn');
out.learn={view:curView, rail:railActive(), subnav:$('subnav').innerHTML};
nav('library');
out.library={view:curView, rail:railActive(), subnav:$('subnav').innerHTML};
// (4-b) 계좌도 시장 탭 화면이다(국장·미장·합산) — 저장·해시가 다른 화면과 같은 규약을 쓴다.
nav('account');
marketTab('account','US');
out.account={market:viewMarket('account'), stored:_store['desk_market_account'],
             hash:location.hash, keys:marketKeysOf('account')};
// (5) 단일 화면에서는 서브 탭 자리 자체가 없다
nav('portfolio');
out.single={view:curView, subnavHidden:$('subnav').hidden};
// (6) 시장 선택은 저장되고 해시로 공유된다
nav('scan');
marketTab('scan','US');
out.market={stored:_store['desk_market_scan'], hash:location.hash, rendered:renderCalls.slice(-1)[0]};
// (6-b) 서브 화면에서 시장을 바꾸면 **보고 있는 화면**이 다시 그려진다(소속 칸 기본 화면 아님).
nav('watch');
marketTab('scan','KR');
out.subMarket={rendered:renderCalls.slice(-1)[0], hash:location.hash,
               shared:viewMarket('scan')};
// (6-c) 매크로는 KR|US 밖 키다 — 화면별 어휘 표가 없으면 조용히 KR 로 되돌아간다.
nav('brief');
marketTab('brief','MACRO');
out.macro={market:viewMarket('brief'), hash:location.hash};
// (6-d) 그 화면 어휘에 없는 키는 첫 항목으로 떨어진다(모르는 값을 그대로 저장하지 않는다).
setViewMarket('auto','MACRO');
out.unknownKey=viewMarket('auto');
// (7) 해시 복원(#auto/kr)
location.hash='#auto/kr';
applyHash();
out.fromHash={view:curView, market:viewMarket('auto')};
// (7-b) 섹션 계약이 있으면 화면 전환은 **그 화면 섹션만** 요청한다(전체 문서 0).
VIEW_SECTIONS={auto:['auto','positions'], scan:['candidates'], brief:['kr_index_live']};
SNAP={}; _surfaceScope='brief'; _surfaceHave=null; surfaceCalls=[];
nav('scan');
out.sectionRequest=surfaceCalls.slice();
// (8) 시장 탭 마크업 — 데이터 0 인 시장도 탭이 남고 사유를 말한다
out.tabs=marketTabs('scan', {KR:{count:0,status:'stale',reason:'국장 후보 0건'}, US:{count:25,status:'OK'}});
// (9) 더보기 시트 = 레일에서 밀린 화면 4개
navSheetOpen();
out.sheet={hidden:$('navSheet').hidden, html:$('navSheetList').innerHTML};
navSheetClose();
out.sheetClosed=$('navSheet').hidden;
process.stdout.write(JSON.stringify(out));
"""


def test_shell_navigation_redirects_and_market_tabs_run_in_node_vm(tmp_path) -> None:
    """셸(리다이렉트·서브 화면·시장 탭·해시·시트)을 문자열이 아니라 **실행**으로 검증한다.

    문자열 검사만으로는 "폐기 화면이 실제로 현행 자리로 가는지 · 서브 화면이 도달 가능한지 ·
    선택이 저장·공유되는지"를 알 수 없다. node 부재면 skip(없는 검증을 통과로 적지 않는다)."""
    source = (
        _js_src("// ══ 화면 SSOT (W13 §1", "function navKeyHint")
        + _js_fn("navKeyHint")
        + _js_fn("viewMarketKey")
        + _js_fn("marketKeysOf")
        + _js_fn("marketDefault")
        + _js_fn("viewMarket")
        + _js_fn("setViewMarket")
        + _js_fn("marketTabs")
        + _js_fn("marketTab")
        # C2: 화면 전환이 그 화면 섹션만 요청하는지 보려면 seam 도 실제 코드로 실행한다.
        + _js_src("var VIEW_SECTIONS = {};", "function loadScreenSections")
        + _js_fn("viewSections")
        + _js_fn("surfaceCovers")
        + _js_fn("navTo")
        + _js_fn("renderRailActive")
        + _js_fn("renderSubnav")
        + _js_src("// URL 해시 = 화면(+시장) 상태", "function applyHash")
        + _js_fn("applyHash")
        + _js_fn("navSheetOpen")
        + _js_fn("navSheetClose")
        + _js_fn("navSheetIsOpen")
        + _js_fn("nav")
        + _SHELL_VM_STUBS
        + _SHELL_VM_CASE
    )
    out = json.loads(_node_run(tmp_path, "desk_shell", source))

    # (1) nav('us') 는 자동매매 화면 US 탭으로 간다(레일은 자동매매 칸 하나만 켠다)
    assert out["usRedirect"] == {
        "view": "auto", "market": "US", "rail": ["auto"], "hash": "#auto/us",
    }
    # (2) 흡수 완료 — 'us' 는 렌더 함수도 소유 화면도 없는 **리다이렉트 토큰**이다.
    #     카드는 브리핑 US 탭·시장 후보 US 탭·포트폴리오 US 탭이 나눠 가졌다(도달 경로 0 아님).
    assert out["usDirect"]["renderable"] is False and out["usDirect"]["owned"] is False
    assert 'data-subnav="us"' not in out["usDirect"]["subnav"]
    # (3)(4) 관심종목·검색식·자료실은 소속 화면의 서브 화면
    assert out["watch"]["view"] == "watch" and out["watch"]["rail"] == ["scan"]
    assert 'data-subnav="watch"' in out["watch"]["subnav"] and "관심종목" in out["watch"]["subnav"]
    assert out["screener"]["view"] == "screener" and out["screener"]["rail"] == ["scan"]
    assert "검색식·태그" in out["screener"]["subnav"]
    assert out["library"]["view"] == "library" and out["library"]["rail"] == ["brain"]
    # 지도·자료실 칸은 서브 화면 3개다(지식 회로·학습·자료실). 이름은 타이틀바 '구조도'(/atlas)와
    # 겹치지 않는다 — 같은 이름이 두 자리에 있으면 같은 화면으로 읽힌다(인벤토리 §1-3).
    for view, label in (("brain", "지식 회로"), ("learn", "학습"), ("library", "자료실")):
        assert 'data-subnav="' + view + '"' in out["library"]["subnav"]
        assert label in out["library"]["subnav"]
    assert out["learn"]["view"] == "learn" and out["learn"]["rail"] == ["brain"]
    # (4-b) 계좌 = 국장·미장·합산 3키 시장 화면
    assert out["account"] == {"market": "US", "stored": "US", "hash": "#account/us",
                              "keys": ["KR", "US", "ALL"]}
    # (5) 서브 화면이 없는 레일 칸에서는 띠가 뜨지 않는다
    assert out["single"] == {"view": "portfolio", "subnavHidden": True}
    # (6) 선택 보존(localStorage) + 공유(해시) + 그 화면만 다시 그림
    assert out["market"] == {"stored": "US", "hash": "#scan/us", "rendered": "scan"}
    # (6-b) 시장 상태 키는 **레일 칸** 하나다 — 후보/관심종목/검색식이 같은 시장을 본다.
    assert out["subMarket"] == {"rendered": "watch", "hash": "#watch/kr", "shared": "KR"}
    # (6-c) 브리핑은 KR|US|MACRO 3키 화면이다(매크로 선택이 KR 로 되돌아가지 않는다).
    assert out["macro"] == {"market": "MACRO", "hash": "#brief/macro"}
    # (6-d) 그 화면 어휘에 없는 키는 첫 항목으로 정규화된다(모르는 값 저장 0).
    assert out["unknownKey"] == "KR"
    # (7) 해시로 들어오면 그 화면·그 시장으로 복원된다
    assert out["fromHash"] == {"view": "auto", "market": "KR"}
    # (7-b) 화면 전환은 그 화면 섹션만 요청한다 — 전체 문서(13.7MB) 요청이 다시 생기면 실패한다.
    assert out["sectionRequest"] == ["candidates"], "화면 전환이 전체 surface 를 끌어온다"
    assert "full" not in out["sectionRequest"]
    # (8) 값 0 인 시장 탭도 사라지지 않고 사유를 말한다(상태 어휘는 대문자 정규화)
    assert 'aria-label="시장 탭"' in out["tabs"]
    assert out["tabs"].count("<button") == 2
    assert 'class="hbadge STALE"' in out["tabs"] and "국장 후보 0건" in out["tabs"]
    # (9) 더보기 시트 = 하단 탭바 4칸 밖의 화면 전부(모바일에서 기능이 사라지지 않는다)
    assert out["sheet"]["hidden"] is False
    for view in ("search", "account", "system", "brain"):
        assert 'data-nav-sheet="' + view + '"' in out["sheet"]["html"]
    for view in ("brief", "auto", "scan", "portfolio"):
        assert 'data-nav-sheet="' + view + '"' not in out["sheet"]["html"]
    assert out["sheetClosed"] is True


def test_empty_card_renders_reason_first_in_node_vm(tmp_path) -> None:
    """빈 카드는 제목+사유 1줄로 접혀 있고, 사유가 없으면 정상인 척하지 않는다."""
    source = (
        _js_fn("blankBlock")
        + _js_fn("emptyCard")
        + "function esc(s){ return String(s==null?'':s); }\n"
        + "process.stdout.write(JSON.stringify({with:emptyCard('코호트','EOD 배치 미실행 - 다음 16:25 배치 후 생성','2026-09-05'),"
        + "without:emptyCard('코호트',''),"
        + "fromSection:emptyCard('미장 성과',{blank_reason:'', error:'reader 실패', health:'offline'})}));\n"
    )
    out = json.loads(_node_run(tmp_path, "desk_empty_card", source))
    assert 'class="card card-empty"' in out["with"] and out["with"].startswith("<details")
    assert "EOD 배치 미실행" in out["with"] and "2026-09-05" in out["with"]
    assert "사유 미각인" in out["without"], "사유 없는 빈 카드가 조용히 정상처럼 렌더된다"
    assert "reader 실패" in out["fromSection"] and "OFFLINE" in out["fromSection"]


# ══ W13 C3 — 포트폴리오·종목분석·계좌·시스템·지도 재배치 렌더 락 ══════════════════
# 이 절의 입력은 전부 **실 생산자 산출물**이다(손으로 쓴 dict 0). 화면이 키를 잘못 읽으면 그 자리서
# 깨지고, 생산자가 키를 바꿔도 여기서 red 가 된다.


def test_portfolio_groups_are_ordered_and_carry_no_duplicate_blocks() -> None:
    """블록 그룹 5개가 명세 순서대로 서고, 같은 사실을 두 번 그리는 카드가 없다(W13 §2-4).

    구 배치는 카드 20장 평면 나열이라 "지금 뭘 봐야 하나"가 사라졌고, 미장 탭은 자동매매 미장 탭과
    같은 사실(진입 보류·슬리브 성과)을 다른 집계 창으로 2벌 그렸다(인벤토리 §2)."""
    body = _fn("renderPortfolio")
    groups = ["목표 · 편입 제안", "성과", "CORE 스크린 — 장기 편입 후보", "복기", "학습 — 방향 등급"]
    kr = [body.index("pfGroupHead('" + g + "')") for g in groups]
    assert kr == sorted(kr), "국장 탭 그룹 순서가 명세와 다르다"
    # 미장 탭도 같은 순서다(시장이 달라도 읽는 순서는 같아야 화면이 한 도구로 읽힌다).
    us = body[body.index("if(market==='US')") : body.index("} else if(market==='ALL')")]
    us_marks = [us.index("pfGroupHead('" + g + "')")
                for g in ["목표 · 편입 제안", "성과", "CORE 스크린 — 장기 편입 후보", "학습 — 측정 판정"]]
    assert us_marks == sorted(us_marks), "미장 탭 그룹 순서가 국장과 어긋난다"
    # 중복 0 — 한 카드 호출은 탭당 한 번뿐이다.
    for call in ("pfSleevePerfCard(_PERF)", "csCard(_CS)", "pfCohortCard(_COH)",
                 "pfScannerMeasureCard(_SHM)", "usPerfCard()"):
        assert body.count(call) <= 1, f"{call} 가 포트폴리오에서 2벌로 그려진다"


def test_portfolio_review_group_folds_all_four_axes_into_one_card_when_offline(tmp_path) -> None:
    """복기 4축이 전부 미산출이면 빈 카드 4장이 아니라 **한 장에 사유 4줄**로 접힌다(W13 §2-4).

    조회 전(null)과 산출 없음은 다른 사실이라 접지 않는다 — 첫 렌더가 늘 '미산출'로 보이면 그게
    거짓 정보다."""
    source = (
        _STUBS
        + "function emptyCard(t,r){return '<empty>'+t+'</empty>';}\n"
        + "function w5bEodReviewCard(d){return '<card>회고</card>';}\n"
        + "function w5bImprovementCard(d){return '<card>개선</card>';}\n"
        + "function pfCohortCard(d){return '<card>코호트</card>';}\n"
        + "function pfScannerMeasureCard(d){return '<card>스캐너</card>';}\n"
        + "function w5bLoadMeasurement(){}\n"
        + "var _w5bBusy=true, _W5B=null, _COH=null, _SHM=null;\n"
        + _js_fn("pfFoldedReasons")
        + _js_fn("pfReviewGroup")
        + "var out={};\n"
        + "out.loading=pfReviewGroup();\n"
        + "_W5B={eodReview:{available:false, blank_reason:'회고 없음'},"
          "improvement:{latest:null}}; _COH={available:false, blank_reason:'코호트 없음'};"
          "_SHM={blank_reason:'판정 없음'};\n"
        + "out.offline=pfReviewGroup();\n"
        + "_W5B.eodReview={available:true};\n"
        + "out.partial=pfReviewGroup();\n"
        + "process.stdout.write(JSON.stringify(out));\n"
    )
    out = json.loads(_node_run(tmp_path, "desk_pf_review", source))
    # 조회 전 = 카드 4장 그대로(각 카드가 '조회 중'을 말한다)
    assert out["loading"].count("<card>") == 4 and "card-empty" not in out["loading"]
    # 전부 미산출 = 접힌 카드 1장 + 사유 4줄
    assert out["offline"].count("<card>") == 0
    assert out["offline"].count("<details") == 1
    assert out["offline"].count("<li>") == 4
    for reason in ("회고 없음", "코호트 없음", "판정 없음"):
        assert reason in out["offline"], "결손 사유가 접히면서 사라졌다"
    # 하나라도 산출되면 그 카드는 카드로 서고 나머지만 접힌다
    assert out["partial"].count("<card>") == 1 and out["partial"].count("<li>") == 3


def test_market_sentiment_card_reads_the_producer_section_in_node_vm(tmp_path) -> None:
    """브리핑 매크로 탭 심리 카드 — 값 있음/없음 두 경로를 **실 생산자 섹션**으로 검증한다.

    값이 없을 때 숫자를 지어내지 않고, 하위 축(설문·풋콜)의 사유를 각각 그대로 낸다."""
    from datetime import UTC, datetime

    from stockbot.surface.surface_export import (
        AAII_SENTIMENT_SCHEMA,
        build_market_sentiment_section,
    )

    now = datetime(2026, 9, 4, 12, 0, tzinfo=UTC)
    live = build_market_sentiment_section(
        {
            "schema": AAII_SENTIMENT_SCHEMA,
            "as_of": "2026-09-03",
            "fetched_at_utc": "2026-09-04T01:00:00+00:00",
            "latest": {"reported_date": "2026-09-03", "bullish_pct": 45.2,
                       "neutral_pct": 30.0, "bearish_pct": 24.8, "bull_bear_spread": 20.4},
        },
        {
            "schema": "alpha_vantage_put_call_ratio.v1",
            "generated_at_utc": "2026-09-04T02:00:00+00:00",
            "symbols": {"SPY": {"session_date": "2026-09-03",
                                "put_call_ratio_full_chain": 1.24,
                                "by_expiration": [{"date": "2026-09-05", "value": 1.02},
                                                  {"date": "2026-09-19", "value": 1.31}]}},
        },
        now=now,
    )
    blank = build_market_sentiment_section(None, None, now=now)
    assert live["aaii"]["status"] == "LIVE" and live["put_call"]["status"] == "LIVE"
    assert blank["aaii"]["bullish"] is None and blank["put_call"]["ratio_full_chain"] is None

    source = (
        _STUBS
        + "function prettyToken(t){return String(t||'').replace(/_/g,' ');}\n"
        + "function emptyCard(t,r){return '<empty>'+t+'|'+String((r&&r.blank_reason)||'')+'</empty>';}\n"
        + "var SNAP=null;\n"
        + _js_fn("sentPct") + _js_fn("sentWidth")
        + _js_fn("briefAaiiBlock") + _js_fn("briefPutCallBlock") + _js_fn("briefSentimentCard")
        + "var out={};\n"
        + "SNAP={market_sentiment:" + json.dumps(live, ensure_ascii=False) + "};\n"
        + "out.live=briefSentimentCard();\n"
        + "SNAP={market_sentiment:" + json.dumps(blank, ensure_ascii=False) + "};\n"
        + "out.blank=briefSentimentCard();\n"
        + "SNAP={};\n"
        + "out.missing=briefSentimentCard();\n"
        + "process.stdout.write(JSON.stringify(out));\n"
    )
    out = json.loads(_node_run(tmp_path, "desk_sentiment", source))
    # ① 값이 있으면 3분할 막대(합 100%)와 스프레드·풋콜 비율이 화면 문자열까지 도달한다
    assert 'class="mbar"' in out["live"]
    assert "width:45.2%" in out["live"] and "width:24.8%" in out["live"]
    assert "45.2%" in out["live"] and "+20.4%" in out["live"]
    assert "1.24" in out["live"] and "2026-09-19" in out["live"]
    assert "2026-09-03" in out["live"]
    # ② 값이 없으면 **숫자를 만들지 않고** 두 축의 사유를 각각 그대로 낸다
    assert "0.00%" not in out["blank"] and 'class="mbar"' not in out["blank"]
    assert blank["aaii"]["blank_reason"] in out["blank"]
    assert blank["put_call"]["blank_reason"] in out["blank"]
    # ③ 섹션 자체가 없으면 카드가 사라지지 않고 접힌 사유 1줄로 남는다
    assert out["missing"].startswith("<empty>") and "심리·포지셔닝" in out["missing"]


def test_account_screen_splits_cash_and_holdings_by_market_in_node_vm(tmp_path) -> None:
    """계좌 = 시장별 3칸(가용·예약·평가) + 합산 1행. 시장 판정의 SSOT 는 서버 버킷이다(W13 §2-6).

    구 화면은 원화와 달러가 한 스트립 7칸에 섞여 서서 두 통화가 같은 자로 읽혔다."""
    from stockbot.surface.dashboard.account_reader import build_account_by_market

    lane = {
        "items": [
            {"symbol": "005930", "market": "KR",
             "market_value": {"amount": "1200000", "purchase_amount": "1000000"},
             "profit_loss": {"amount": "200000"}},
            {"symbol": "AAPL", "market": "US",
             "market_value": {"amount": "3000.50", "purchase_amount": "2800"},
             "profit_loss": {"amount": "200.50"}},
        ],
        "cash": {"krw": "500000", "usd": "120.25"},
        "usdkrw": "1350",
        "fx_source": "kr_night_live",
    }
    by_market = build_account_by_market(lane)
    assert by_market["KR"]["holdings_count"] == 1 and by_market["US"]["holdings_count"] == 1
    assert by_market["total"]["status"] == "MEASURED"

    source = (
        _STUBS
        + "var MARKET_TAB_LABEL={KR:'국장', US:'미장', ALL:'합산', MACRO:'매크로'};\n"
        + _js_fn("acctBucketOf") + _js_fn("acctMoney") + _js_fn("acctCashCells")
        + _js_fn("acctTotalRow")
        + "var bm=" + json.dumps(by_market, ensure_ascii=False) + ";\n"
        + "process.stdout.write(JSON.stringify({kr:acctCashCells(bm.KR), us:acctCashCells(bm.US),"
          "total:acctTotalRow(bm.total), bucket:acctBucketOf(bm)}));\n"
    )
    out = json.loads(_node_run(tmp_path, "desk_account_market", source))
    # 시장별 3칸 — 라벨은 통화가 아니라 시장이고, 각 칸이 자기 통화로 찍힌다.
    assert out["kr"].count("<div>") == 3 and out["us"].count("<div>") == 3
    assert "국장 가용 현금" in out["kr"] and "500000" in out["kr"]
    assert "미장 가용 현금" in out["us"] and "$120.25" in out["us"]
    # 예약(주문 대기 증거금)은 0 이 아니라 **브로커 미제공**이다.
    assert "브로커 미제공" in out["kr"] and "브로커 미제공" in out["us"]
    # 합산 1행은 환율이 있을 때만 나오고 환산 근거를 함께 적는다.
    assert "합산 평가(원화 환산)" in out["total"] and "1350" in out["total"]
    # 보유 행의 시장 판정은 서버 버킷 그대로다(화면이 티커 모양으로 추측하지 않는다).
    assert out["bucket"] == {"005930": "KR", "AAPL": "US"}


def test_account_total_row_refuses_to_add_two_currencies_without_fx(tmp_path) -> None:
    """환율이 없으면 합계를 만들지 않고 사유를 낸다(두 통화를 더한 숫자는 근거가 없다)."""
    from stockbot.surface.dashboard.account_reader import build_account_by_market

    by_market = build_account_by_market({
        "items": [{"symbol": "AAPL", "market": "US",
                   "market_value": {"amount": "3000"}, "profit_loss": {"amount": "10"}}],
        "cash": {"usd": "10"},
    })
    assert by_market["total"]["status"] == "UNSUPPORTED"
    source = (
        _STUBS
        + "var MARKET_TAB_LABEL={KR:'국장', US:'미장', ALL:'합산'};\n"
        + _js_fn("acctMoney") + _js_fn("acctTotalRow")
        + "process.stdout.write(acctTotalRow("
        + json.dumps(by_market["total"], ensure_ascii=False) + "));\n"
    )
    html = _node_run(tmp_path, "desk_account_nofx", source)
    assert "합산 평가" not in html
    assert by_market["total"]["blank_reason"] in html


def test_system_screen_orders_owner_requests_first() -> None:
    """시스템 = ①요청사항 ②알림 ③프로세스·워치독 ④신선도·소스헬스 ⑤접힘(W13 §2-7).

    맨 위는 **사람만 할 수 있는 일**이다 — 봇이 사람을 기다리는 동안 그 축은 멈춰 있다."""
    body = _fn("renderSystem")
    order = ["ownerRequestCard(_OWNREQ)", "alertsCard()", "opsProcessCard()",
             "runnerWatchdogDetail()", "freshnessCard(s)", "sourceHealthCard(s)",
             "섹션 health 전수"]
    marks = [body.index(token) for token in order]
    assert marks == sorted(marks), f"시스템 화면 순서가 명세와 다르다: {marks}"
    # 요청 채널은 이 화면이 적재한다(다른 화면을 열어야만 채워지면 배지와 목록이 어긋난다).
    assert "loadOwnerRequests()" in body
    # 헤더 배지도 같은 자리로 간다(요청 목록의 자리는 하나다).
    badge = _fn("ownerRequestBadgeHtml")
    assert "nav(\\'system\\')" in badge and "시스템 화면 요청사항" in badge


def test_search_screen_entry_cards_read_the_stored_ledgers_in_node_vm(tmp_path) -> None:
    """종목분석 입구 4장(최근 분석·관심종목·검색식·대기열)이 표면 섹션에서 실제로 채워진다.

    구 화면은 본문이 검색창 1줄뿐이라(인벤토리 §1-9) 분석을 이어서 하기 어려웠다. 입구는 새 요청을
    만들지 않고 **이미 있는 원장**만 읽는다."""
    snapshot = {
        "company_analysis": {"status": "VALID", "count": 2, "items": [
            {"symbol": "005930", "market": "KR", "revision": "r7",
             "quick": {"pit_cutoff": "2026-09-04T06:00:00+00:00",
                       "identity": {"name": "삼성전자", "market": "KR"}}},
            {"symbol": "AAPL", "market": "US", "revision": "r7",
             "quick": {"pit_cutoff": "2026-09-05T06:00:00+00:00",
                       "identity": {"name": "Apple", "market": "US"}}},
        ]},
        "watchlist": {"rows": [{"symbol": "000660", "name": "SK하이닉스", "market": "KR",
                                "active": True}]},
        "candidates": {"count": 12, "items": [], "trading_date": "2026-09-04"},
        "analysis_jobs": {"status": "OBSERVED", "items": [
            {"request_id": "q1", "symbol": "035720", "fallback_name": "카카오",
             "status": "PENDING", "requested_at": "2026-09-05T07:00:00+00:00"},
            {"request_id": "q0", "symbol": "005380", "fallback_name": "현대차",
             "status": "SUCCEEDED", "requested_at": "2026-09-05T06:00:00+00:00"},
        ]},
    }
    source = (
        _STUBS
        + "function emptyCard(t,r){return '<empty>'+t+'</empty>';}\n"
        + "var _US_SCAN=null;\n"
        + _js_fn("searchAnalysisStamp") + _js_fn("searchAnalysisName")
        + _js_fn("searchRecentCard") + _js_fn("searchWatchlistCard")
        + _js_fn("searchScreenerCard") + _js_fn("searchJobsCard") + _js_fn("searchEntryHtml")
        + "process.stdout.write(searchEntryHtml("
        + json.dumps(snapshot, ensure_ascii=False) + "));\n"
    )
    html = _node_run(tmp_path, "desk_search_entry", source)
    # 최근 분석 = 기준 시각 내림차순(가장 최근이 위) + 시장 배지 + 분석 판
    assert html.index("Apple") < html.index("삼성전자"), "최근 분석이 최신순이 아니다"
    assert "r7" in html and "2026-09-05 06:00" in html
    # 관심종목 바로가기 · 검색식 진입로 · 대기열(PENDING/RUNNING 만)
    assert "SK하이닉스" in html
    assert "국장 후보 12건" in html and "검색식·태그 영수증" in html
    assert "카카오" in html and "현대차" not in html, "완료된 요청이 대기열에 남아 있다"
    # 입구는 요청을 만들지 않는다(클릭은 기존 분석 열기 하나).
    assert "method:'POST'" not in html and "openMarketSymbol(" in html


def test_search_entry_cards_state_their_reason_when_the_ledgers_are_empty(tmp_path) -> None:
    """빈 원장은 카드를 지우지 않고 사유를 남긴다(§W13 §4)."""
    source = (
        _STUBS
        + "function emptyCard(t,r){return '<empty>'+t+'|'+String((r&&r.blank_reason)||'')+'</empty>';}\n"
        + "var _US_SCAN=null;\n"
        + _js_fn("searchAnalysisStamp") + _js_fn("searchAnalysisName")
        + _js_fn("searchRecentCard") + _js_fn("searchWatchlistCard")
        + _js_fn("searchScreenerCard") + _js_fn("searchJobsCard") + _js_fn("searchEntryHtml")
        + "process.stdout.write(searchEntryHtml({}));\n"
    )
    html = _node_run(tmp_path, "desk_search_entry_blank", source)
    assert html.count("<empty>") == 3        # 최근 분석·관심종목·대기열
    for title in ("최근 분석", "관심종목 바로가기", "분석 실행 대기열"):
        assert title in html
    assert "검색식 통과 종목" in html          # 진입로는 데이터 0 이어도 항상 열려 있다


def test_user_facing_strings_carry_no_operator_commands_or_paths() -> None:
    """사용자 화면 문자열에 운영 명령·원장 경로·역사 잔재가 없다(W13 §4).

    검사 대상은 **화면에 보이는 글자**다 — HTML 태그·속성(스타일·클래스·onclick)은 지우고 남은
    텍스트만 본다(안 지우면 CSS 변수 ``--text-3`` 이 커맨드 플래그로 잡힌다). 주석은 사용자 글이
    아니므로 제외하고, 시스템 화면 접힘 절만 예외로 둔다는 규약은 현재 위반이 0 이라 별도 면제를
    두지 않는다."""
    js = "\n".join(re.findall(r"<script(?![^>]*\bsrc=)[^>]*>(.*?)</script>", _HTML, re.S))
    src = "\n".join(
        line for line in js.splitlines() if not line.lstrip().startswith("//")
    )
    banned = {
        "운영 명령": r"\.venv|\bpython\b|scripts/|\.py\b|\s--[a-z][a-z-]{2,}",
        "원장 경로": r"data/(state|observe|ledger|learning)/",
        "역사 잔재": r"이관 예정|\(구\)|TEST_ONLY|deprecated",
        "AI 티 문구": r"스마트|인사이트|혁신적|놀라운",
    }
    hits: dict[str, list[str]] = {}
    for raw in re.findall(r"'((?:[^'\\]|\\.)*)'", src):
        # 문자열 리터럴 추출이 코드 줄을 가로지른 조각(함수 본문)은 화면 글자가 아니다.
        if "function(" in raw or "return " in raw:
            continue
        text = re.sub(r"<[^<>]*>", " ", raw)
        text = re.sub(r"<[^<>]*$", " ", text)
        text = re.sub(r"^[^<>]*>", " ", text)
        if len(text.strip()) < 4:
            continue
        for label, pattern in banned.items():
            if re.search(pattern, text):
                hits.setdefault(label, []).append(text.strip()[:120])
    assert not hits, f"사용자 화면에 노출된 운영 문자열: {hits}"
