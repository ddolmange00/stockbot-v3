"""DK-19 W10 — 이번 세션에 생산자가 완성됐지만 데스크까지 안 닿던 값 9종의 배선 회귀 락.

`tests/unit/test_desk_measurement_widgets.py` 와 같은 2층 규율을 따른다(둘 중 하나만 있으면
거짓 통과다):

1. **페이로드 계약** — 위젯이 읽는 키가 *실제 생산자/판독기 산출물*에 있는가. 손으로 쓴 JSON 이
   아니라 생산자를 직접 돌려 payload 를 만들고 키를 대조한다.
2. **런타임 렌더** — 그 payload 로 desk.html 의 위젯 함수를 node 위에서 실제 실행해 값이 화면
   문자열까지 도달하는가. 키를 rename 한 뮤테이션으로 같은 함수를 다시 돌려 **값이 사라지는
   것**을 확인한다(다른 키에서 조용히 주워 오는 폴백이 없다는 증거 · §3-O② 조용한 폴백 금지).

축 ↔ 생산자 대응:
  ① KR 시장 내부지표     surface_export.build_candidates_section().market_context.breadth_internals
  ② US 시장 내부지표     /api/us/scan → provenance.market_context (UsBreadthProvider.market_context)
  ③ VIX 기간구조         /api/market/vix_term → vix_term_structure.project_for_facts
  ④ 봉 무결성 배지       /api/stock/chart(+latest).bar_integrity (BarIntegrity.to_dict)
  ⑤ 스코어카드 기준선    signal_scorecard.summary.baseline (SignalScorecardStore.summarize)
  ⑥ CORE 슬리브 축       /api/us/shadow_perf.by_sleeve CORE 행(period_return·holdings·turnover)
  ⑦ 미장 두 날짜         /api/us/scan trading_date(대상 세션) vs observed_trading_date(관측일)
  ⑧ KR 지표 캘린더       surface kr_macro_calendar (kr_macro_calendar.load_kr_macro_upcoming)
  ⑨ 러너 워치독          /api/ops.runner_watchdog (OpsReader)
"""
from __future__ import annotations

import copy
import json
import re
import shutil
import subprocess
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

_HTML = (
    Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
).read_text(encoding="utf-8")


# --------------------------------------------------------------------------- #
# node 하네스 — desk.html 인라인 JS 의 최상위 선언만 떼어내 실제로 실행한다.
# --------------------------------------------------------------------------- #
def _fn(name: str) -> str:
    """``function <name>(`` 한 개의 본문(다음 최상위 선언 직전까지).

    함수가 사라지면(이름 변경·삭제) 그 자체가 회귀이므로 ValueError 로 실패시킨다.
    """
    start = _HTML.index(f"\nfunction {name}(")
    return _HTML[start : _next_decl(start + 1)]


def _var(name: str) -> str:
    """``var <name>=...`` 선언 한 덩어리(여러 줄 리터럴 포함). 스텁으로 베끼면 desk 원본이 바뀌어도
    테스트가 옛 어휘로 통과하므로 **원본 선언을 그대로** 실행한다."""
    start = _HTML.index(f"\nvar {name}=")
    return _HTML[start : _next_decl(start + 1)]


def _next_decl(pos: int) -> int:
    nxt = [i for i in (_HTML.find("\nfunction ", pos), _HTML.find("\nvar ", pos)) if i >= 0]
    return min(nxt)


#: 위젯이 쓰는 공용 포매터의 최소 스텁. 값 가공 규칙(dash·자릿수)은 desk 원본과 같은 뜻으로 두되
#: 여기서 검사하는 것은 **키가 값까지 도달하는가**이므로 표기는 단순화한다.
_STUBS = r"""
function esc(v){return String(v==null?'':v).replace(/[&<>"']/g,function(c){
  return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
function fmtNum(v){if(v==null||v==='')return '—';var n=Number(v);
  return isFinite(n)?String(n):'—';}
function fmtDec(v,d,o){o=o||{};if(v==null||v===''||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  var n=Number(v);return (o.signed&&n>0?'+':'')+n.toFixed(d==null?2:d);}
function fmtPct(v,o){o=o||{};if(v==null||!isFinite(Number(v)))return '—';
  return fmtDec(v,o.digits==null?2:o.digits,o)+'%';}
function fmtFracPct(v,o){o=o||{};if(v==null||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  return fmtPct(Number(v)*100,o);}
function fmtRate(v){return fmtFracPct(v,{digits:1});}
function fmtR(v,o){return fmtDec(v,2,o);}
function fmtRatio(v,d){return fmtDec(v,d==null?2:d);}
function fmtAgo(v){return v==null||v===''?'—':String(v);}
function clsOf(v){return v==null?'':(Number(v)<0?'down':'up');}
function noteOnce(seen,text,style){if(!text||seen.indexOf(text)>=0)return '';
  seen.push(text);return '<p class="note">'+esc(text)+'</p>';}
function blankBlock(sec,title){
  var reason=(sec&&sec.blank_reason)||(sec&&sec.error)||'해당 데이터가 스냅샷에 없습니다.';
  return '<div class="blank"><div class="bh">'+esc(title||'데이터 없음')+'</div><div class="br">'+
    esc(reason)+'</div></div>';}
function cardT(tier,title,asof,body){return '<div class="card">'+esc(title)+'|'+esc(asof)+'|'+body+'</div>';}
"""


def _render(tmp_path: Path, decls: list[str], case: str, *, prelude: str = "") -> str:
    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — 데스크 위젯 런타임 검증 미실행")
    source = tmp_path / "w10_case.js"
    source.write_text(_STUBS + prelude + "".join(decls) + "\n" + case, encoding="utf-8")
    proc = subprocess.run([node, str(source)], capture_output=True, text=True, encoding="utf-8")
    assert proc.returncode == 0, f"위젯 런타임 실패:\n{proc.stderr}"
    return proc.stdout


def _renamed(payload: dict, path: tuple, old: str, new: str) -> dict:
    """payload 사본에서 한 키만 이름을 바꾼다(값은 그대로) — 위젯이 그 키를 읽는지의 뮤테이션."""
    clone = copy.deepcopy(payload)
    node: Any = clone
    for step in path:
        node = node[step]
    assert old in node, f"뮤테이션 대상 키가 payload 에 없다: {old}"
    node[new] = node.pop(old)
    return clone


# --------------------------------------------------------------------------- #
# 0. 인라인 스크립트 전 블록 구문 검사
# --------------------------------------------------------------------------- #
def test_every_inline_script_block_parses(tmp_path) -> None:
    """desk.html 은 직독(재기동 없이 반영)이라 구문 오류 하나가 화면 전체를 죽인다."""
    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — desk.html 구문 검증 미실행")
    blocks = re.findall(r"<script(?![^>]*src=)[^>]*>(.*?)</script>", _HTML, re.S)
    assert len(blocks) >= 5, "인라인 스크립트 블록을 찾지 못했다(추출 규칙 드리프트)"
    for index, block in enumerate(blocks):
        path = tmp_path / f"block{index}.js"
        path.write_text(block, encoding="utf-8")
        proc = subprocess.run(
            [node, "--check", str(path)], capture_output=True, text=True, encoding="utf-8"
        )
        assert proc.returncode == 0, f"script block {index} 구문 오류:\n{proc.stderr}"


# --------------------------------------------------------------------------- #
# ① KR 시장 내부지표 (surface_export → krBreadthInternalsBlock)
# --------------------------------------------------------------------------- #
_KR_BOARD_INTERNALS = {
    "session": "20260903", "member_count": 900, "advances": 400, "declines": 460,
    "unchanged": 40, "advance_decline_ratio": 0.87, "net_advance_pct": -6.98,
    "net_advance_pct_ma": -2.5, "smoothing_sessions": 10, "smoothing_sessions_used": 10,
    "above_ma20_pct": 41.2, "above_ma20_counted": 890,
    "above_ma50_pct": 35.0, "above_ma50_counted": 888,
    "above_ma200_pct": 27.006, "above_ma200_counted": 870,
    "high_low_window": 252, "new_high_count": 5, "new_low_count": 31,
    "new_high_low_counted": 860, "new_high_pct": 0.581, "new_low_pct": 3.605,
    "net_new_high_pct": -3.023, "nh_nl_ratio": 0.161,
    "symbols_seen": 960, "absent_at_session": 60, "ad_missing_prior": 4,
    "ad_corporate_action_suspect": 1, "corporate_action_suspect": 3,
    "concentration_hhi": 0.129512, "blank_reasons": [],
}


def _kr_market_context() -> dict:
    """생산자(surface_export)를 실제로 돌려 만든 market_context 투영."""
    from stockbot.surface import surface_export

    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"market_context": {
            "asof_session": "20260903",
            "kospi": {
                "trend_state": "bull", "volatility_state": "normal", "composite_regime": "bull",
                "above_ma200_pct": 27.006, "concentration_hhi": 0.129512,
                "index_up_breadth_down": True, "advance_decline_ratio": 0.87,
            },
            "kosdaq": None,
            "breadth_internals": {
                "requested_anchor": "20260904", "effective_anchor": "20260903",
                "window_sessions": 253, "symbols_scanned": 2716,
                "symbols_with_anchor_bar": 900, "source": "market_ohlcv_cache",
                "stale": True, "blank_reason": None,
                "measurement_contract": {
                    "metric": "rank_ic_spearman", "horizon_days": 21,
                    "basis": "NEXT_OPEN_TO_CLOSE", "observation_unit": "MONTH",
                    "min_observations": 12, "min_abs_t": 2.0,
                },
                "boards": {"KOSPI": dict(_KR_BOARD_INTERNALS)},
            },
            "unsupported_axes": {"vkospi": "KIS 변동성지수 TR 미배선 — 산출 불가"},
        }},
    }
    section = surface_export.build_candidates_section(
        doc, "f.json", now=datetime(2026, 6, 15, 1, 0, tzinfo=UTC)
    )
    return section["market_context"]


_KR_BREADTH_FNS = [
    "krBreadthPctChip", "krBreadthBoardRow", "krBreadthEffectiveLeaders",
    "krBreadthInternalsBlock",
]


def test_kr_breadth_payload_carries_the_keys_the_desk_reads() -> None:
    mc = _kr_market_context()
    assert mc["kospi"]["above_ma200_pct"] == 27.006
    assert mc["kospi"]["concentration_hhi"] == 0.129512
    assert mc["kospi"]["index_up_breadth_down"] is True
    board = mc["breadth_internals"]["boards"]["KOSPI"]
    assert {"above_ma20_counted", "above_ma200_counted", "new_high_low_counted"} <= set(board)
    assert mc["unsupported_axes"]["vkospi"]


def test_kr_breadth_block_renders_ratios_with_denominators_in_node_vm(tmp_path) -> None:
    mc = _kr_market_context()
    html = _render(
        tmp_path,
        [_var("KR_BREADTH_BOARD_KO")] + [_fn(name) for name in _KR_BREADTH_FNS],
        f"process.stdout.write(krBreadthInternalsBlock({json.dumps(mc, ensure_ascii=False)}));",
    )

    assert "코스피" in html
    assert "200일선 상회 27.0%" in html and "분모 870" in html      # 비율은 분모와 함께
    assert "20일선 상회 41.2%" in html and "분모 890" in html
    assert "52주 신고 5 / 신저 31" in html and "분모 860" in html
    assert "시총 HHI 0.1295" in html and "유효 종목수(1/HHI) 7.7" in html
    assert "지수↑ · 종목 과반↓" in html
    assert "기준 세션 20260903" in html and "요청 20260904" in html  # anchor 불일치 가시화
    assert "앵커 불일치" in html
    assert "KIS 변동성지수 TR 미배선" in html                        # UNSUPPORTED 각인 노출
    assert "가중 0" in html


def test_kr_breadth_block_reads_the_denominator_key_not_a_fallback(tmp_path) -> None:
    """뮤테이션: 분모 키 이름을 바꾸면 그 수가 화면에서 사라진다(다른 키에서 줍지 않는다)."""
    mc = _renamed(
        _kr_market_context(), ("breadth_internals", "boards", "KOSPI"),
        "above_ma200_counted", "above_ma200_counted_v2",
    )
    html = _render(
        tmp_path,
        [_var("KR_BREADTH_BOARD_KO")] + [_fn(name) for name in _KR_BREADTH_FNS],
        f"process.stdout.write(krBreadthInternalsBlock({json.dumps(mc, ensure_ascii=False)}));",
    )

    assert "분모 870" not in html


def test_kr_breadth_block_says_why_when_the_producer_axis_is_absent(tmp_path) -> None:
    """구 스냅샷(축 부재)을 접거나 숨기지 않고 사유를 낸다(§3-O⑤)."""
    html = _render(
        tmp_path,
        [_var("KR_BREADTH_BOARD_KO")] + [_fn(name) for name in _KR_BREADTH_FNS],
        'process.stdout.write(krBreadthInternalsBlock({"breadth_internals":null,'
        '"blank_reason":"오늘 daily 스캔 산출분 없음"}));',
    )

    assert "오늘 daily 스캔 산출분 없음" in html


# --------------------------------------------------------------------------- #
# ② US 시장 내부지표 (/api/us/scan provenance.market_context → usBreadthCard)
# --------------------------------------------------------------------------- #
_US_MARKET_CONTEXT = {
    "market": "US", "asof_session": "2026-09-04",
    "computed_at_utc": "2026-09-05T00:10:00+00:00",
    "data_sources": {"breadth_internals": "us_market_ohlcv_history"},
    "breadth": {
        "session": "20260904", "member_count": 5203, "advances": 2576, "declines": 2481,
        "unchanged": 152, "advance_decline_ratio": 1.038, "net_advance_pct": 1.88,
        "net_advance_pct_ma": -6.92, "smoothing_sessions_used": 10,
        "above_ma20_pct": 43.25, "above_ma20_counted": 5114,
        "above_ma50_pct": 49.18, "above_ma50_counted": 5112,
        "above_ma200_pct": 58.76, "above_ma200_counted": 4420,
        "new_high_count": 81, "new_low_count": 52, "new_high_low_counted": 4234,
        "nh_nl_ratio": 0.609, "symbols_seen": 5547, "absent_at_session": 344,
        "ad_missing_prior": 338, "corporate_action_suspect": 1010, "blank_reasons": [],
    },
    "measurement_contract": {
        "metric": "spearman_ic_vs_forward_market_return", "min_observations": 250,
        "min_abs_t": 2.0,
    },
    "blank_reason": None,
}


def _us_scan_state(tmp_path: Path, *, market_context: dict | None) -> dict:
    """생산자(us_candidate_writer) → 판독기(UsObserveReader) 실경로."""
    from stockbot.shared.contracts.candidate_schema import DataQuality
    from stockbot.strategies.us_candidate_writer import write_us_candidate_file
    from stockbot.surface.dashboard.us_observe_reader import UsObserveReader

    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-09-04", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
        market_context=market_context,
    )
    return UsObserveReader(tmp_path).state(now=datetime(2026, 9, 4, 21, 0, tzinfo=UTC))


def test_us_breadth_payload_reaches_the_scan_route_shape(tmp_path) -> None:
    state = _us_scan_state(tmp_path, market_context=_US_MARKET_CONTEXT)
    assert state["market_context"]["breadth"]["above_ma200_counted"] == 4420
    assert state["market_context"]["measurement_contract"]["min_observations"] == 250


def test_us_breadth_card_renders_counts_with_denominators_in_node_vm(tmp_path) -> None:
    state = _us_scan_state(tmp_path, market_context=_US_MARKET_CONTEXT)
    html = _render(
        tmp_path,
        [_fn("krBreadthPctChip"), _fn("usBreadthCard")],
        "process.stdout.write(usBreadthCard());",
        prelude=f"var _US_SCAN={json.dumps(state, ensure_ascii=False)};\n",
    )

    assert "A/D 1.038" in html and "상승 2576" in html and "하락 2481" in html
    assert "200일선 상회 58.8%" in html and "분모 4420" in html
    assert "52주 신고 81 / 신저 52" in html and "분모 4234" in html
    assert "조정기준 점프 제외 1010" in html          # 분모가 왜 줄었는지도 화면에 남는다
    assert "가중 0" in html


def test_us_breadth_card_distinguishes_missing_axis_from_empty_snapshot(tmp_path) -> None:
    """"생산자 미배선(구 파일)"과 "산출했는데 비었다"는 다른 사건이라 다른 문장을 낸다."""
    absent = _us_scan_state(tmp_path, market_context=None)
    html_absent = _render(
        tmp_path, [_fn("krBreadthPctChip"), _fn("usBreadthCard")],
        "process.stdout.write(usBreadthCard());",
        prelude=f"var _US_SCAN={json.dumps(absent, ensure_ascii=False)};\n",
    )
    assert "market_context 각인이 없습니다" in html_absent

    empty = dict(_US_MARKET_CONTEXT, breadth=None, blank_reason="US_BREADTH_SUB_MIN_MEMBERS:12")
    html_empty = _render(
        tmp_path, [_fn("krBreadthPctChip"), _fn("usBreadthCard")],
        "process.stdout.write(usBreadthCard());",
        prelude="var _US_SCAN=" + json.dumps({"market_context": empty}, ensure_ascii=False) + ";\n",
    )
    assert "US_BREADTH_SUB_MIN_MEMBERS:12" in html_empty


# --------------------------------------------------------------------------- #
# ③ VIX 기간구조 (/api/market/vix_term → usVixTermCard)
# --------------------------------------------------------------------------- #
def _vix_facts(payload: dict | None) -> dict:
    from stockbot.markets.us.sources.vix_term_structure import project_for_facts

    return project_for_facts(payload, now=datetime(2026, 9, 5, 0, 0, tzinfo=UTC))


_VIX_OBSERVATION = {
    "schema": "vix_term_structure.v1", "status": "OK",
    "levels": [{"key": "vix", "value": 18.4}, {"key": "vix3m", "value": 21.2},
               {"key": "skew", "value": 141.0}],
    "ratios": {"vix_vix3m": {"value": 0.8679}, "vvix_vix": {"value": 5.1}},
    "term_state": "CONTANGO", "as_of": "2026-09-04T20:15:00+00:00", "blank_reason": None,
}


def test_vix_term_payload_is_the_producers_projection_not_a_reimplementation() -> None:
    facts = _vix_facts(_VIX_OBSERVATION)
    assert facts["term_state"] == "CONTANGO" and facts["vix_vix3m"] == 0.8679
    assert facts["status"] == "OK" and facts["decision_weight"] == 0.0


def test_vix_term_card_renders_state_ratio_and_asof_in_node_vm(tmp_path) -> None:
    facts = _vix_facts(_VIX_OBSERVATION)
    html = _render(
        tmp_path, [_var("VIX_TERM_STATE_KO"), _fn("usVixTermCard")],
        "process.stdout.write(usVixTermCard());",
        prelude=f"var _VIX_TERM={json.dumps(facts, ensure_ascii=False)};\n",
    )

    assert "콘탱고" in html
    assert "VIX/VIX3M 0.868" in html and "VIX 18.40" in html and "VIX3M 21.20" in html
    assert "2026-09-04T20:15:00+00:00" in html
    assert "가중 0.0" in html


def test_vix_term_card_shows_the_stale_reason_instead_of_a_current_reading(tmp_path) -> None:
    """36h 초과 관측은 현재 상태로 읽히면 안 된다 — 생산자 사유 문장을 그대로 낸다."""
    stale = dict(_VIX_OBSERVATION, as_of="2026-09-01T20:15:00+00:00")
    facts = _vix_facts(stale)
    assert facts["status"] == "STALE"
    html = _render(
        tmp_path, [_var("VIX_TERM_STATE_KO"), _fn("usVixTermCard")],
        "process.stdout.write(usVixTermCard());",
        prelude=f"var _VIX_TERM={json.dumps(facts, ensure_ascii=False)};\n",
    )

    assert "현재 상태로 읽지 말 것" in html and "STALE" in html


def test_vix_term_card_says_the_slot_never_ran(tmp_path) -> None:
    facts = _vix_facts(None)
    html = _render(
        tmp_path, [_var("VIX_TERM_STATE_KO"), _fn("usVixTermCard")],
        "process.stdout.write(usVixTermCard());",
        prelude=f"var _VIX_TERM={json.dumps(facts, ensure_ascii=False)};\n",
    )

    assert "수집 슬롯 미가동" in html


# --------------------------------------------------------------------------- #
# ④ 봉 무결성 배지 (BarIntegrity.to_dict → barIntegrityText)
# --------------------------------------------------------------------------- #
def test_bar_integrity_badge_renders_the_verdict_gaps_and_sample_in_node_vm(tmp_path) -> None:
    from stockbot.shared.contracts.bar_integrity import BarIntegrity, BarIntegrityVerdict

    payload = BarIntegrity(
        verdict=BarIntegrityVerdict.GAPPED, codes=("INTERIOR_SESSION_GAP",),
        expected_bars=60, observed_bars=58, gap_count=2, coverage=0.9667,
        missing_sample=("20260603", "20260717"), price_basis="raw",
    ).to_dict()
    out = _render(
        tmp_path, [_var("BAR_INTEGRITY_KO"), _fn("barIntegrityText")],
        f"process.stdout.write(barIntegrityText({json.dumps(payload, ensure_ascii=False)}));",
    )

    assert "봉 결번 2봉 누락" in out
    assert "기대 60 / 관측 58" in out
    assert "20260603, 20260717" in out
    assert "INTERIOR_SESSION_GAP" in out


def test_bar_integrity_badge_stays_silent_on_complete_and_loud_on_missing(tmp_path) -> None:
    """정상에 배지를 달면 배지가 무의미해진다. 반대로 **미상**은 조용히 넘기지 않는다."""
    from stockbot.shared.contracts.bar_integrity import BarIntegrity, BarIntegrityVerdict

    complete = BarIntegrity(
        verdict=BarIntegrityVerdict.COMPLETE, expected_bars=60, observed_bars=60, gap_count=0,
    ).to_dict()
    decls = [_var("BAR_INTEGRITY_KO"), _fn("barIntegrityText")]
    assert _render(
        tmp_path, decls,
        f"process.stdout.write(barIntegrityText({json.dumps(complete)}));",
    ) == ""
    assert "미상" in _render(tmp_path, decls, "process.stdout.write(barIntegrityText(null));")


def test_chart_route_payload_carries_bar_integrity(tmp_path) -> None:
    """배지가 읽는 키가 차트 응답에 실제로 실린다(판독기 계약층)."""
    from stockbot.surface.dashboard import stock_chart_reader

    source = Path(stock_chart_reader.__file__).read_text(encoding="utf-8")
    assert '"bar_integrity": integrity.to_dict()' in source


# --------------------------------------------------------------------------- #
# ⑤ 스코어카드 기준선 (SignalScorecardStore.summarize → scorecardSkill)
# --------------------------------------------------------------------------- #
def test_scorecard_summary_carries_the_baseline_arm(tmp_path) -> None:
    from stockbot.learning.signal_scorecard_store import SignalScorecardStore

    store = SignalScorecardStore(tmp_path / "signal_scorecard.sqlite3")
    summary = store.summarize("external-context-policy.v1", 5)
    baseline = summary["baseline"]

    assert summary["hit_rate_basis"] == "PER_SIGNAL_CLUSTERED_BY_SESSION"
    assert baseline["status"] == "NOT_COMPUTED"          # 표본 0 = 기준선 없음(0.0 아님)
    assert baseline["observation_unit"] == "SESSION_PAIR"
    assert {"expected_hit_rate", "skill_pp", "skill_pp_mean_cohort",
            "independent_sessions", "min_independent_sessions", "skill_sign_mixed"} <= set(baseline)


def test_scorecard_lane_renders_skill_and_independent_sessions_in_node_vm(tmp_path) -> None:
    lane = {
        "n": 590, "decided_n": 570, "flat_n": 20, "hit_rate": 0.413,
        "wilson95_low": 0.373, "wilson95_high": 0.454,
        "mean_signed_return_gross": 0.004, "pending_n": 12,
        "baseline": {
            "status": "INSUFFICIENT_SAMPLE", "expected_hit_rate": 0.389, "skill_pp": 2.42,
            "skill_pp_mean_cohort": -5.43, "independent_sessions": 6,
            "min_independent_sessions": 12, "skill_sign_mixed": True,
        },
    }
    html = _render(
        tmp_path, [_fn("scorecardLane"), _fn("scorecardSkill")],
        f"process.stdout.write(scorecardLane('정책 레인',{json.dumps(lane, ensure_ascii=False)}));",
    )

    assert "같은 세션 신호는 독립이 아니라 실제보다 좁습니다" in html
    assert "같은 세션쌍 시장 기대치 38.9%" in html
    assert "스킬 +2.42pp" in html and "코호트 평균 -5.43pp" in html
    assert "독립 관측 6/12 세션쌍" in html
    assert "표본 부족" in html and "부호 혼재" in html


def test_scorecard_lane_warns_when_the_baseline_was_never_computed(tmp_path) -> None:
    lane = {"n": 10, "decided_n": 10, "flat_n": 0, "hit_rate": 0.5,
            "baseline": {"status": "NOT_COMPUTED"}}
    html = _render(
        tmp_path, [_fn("scorecardLane"), _fn("scorecardSkill")],
        f"process.stdout.write(scorecardLane('정책 레인',{json.dumps(lane, ensure_ascii=False)}));",
    )

    assert "그 날 시장 상승비율과 구분되지 않습니다" in html


# --------------------------------------------------------------------------- #
# ⑥ CORE 슬리브 축 (UsShadowPerfReader → sleevePerfTable)
# --------------------------------------------------------------------------- #
def _us_core_row(tmp_path: Path) -> dict:
    from stockbot.surface.dashboard.us_shadow_perf_reader import UsShadowPerfReader

    by_sleeve = UsShadowPerfReader(tmp_path / "ledger", tmp_path / "state").state()["by_sleeve"]
    return next(row for row in by_sleeve["rows"] if row["sleeve"] == "CORE")


def test_core_sleeve_row_carries_the_axes_the_desk_now_reads(tmp_path) -> None:
    row = _us_core_row(tmp_path)
    assert {"on_cost_pct", "on_equity_pct", "equity_usd"} <= set(row["period_return"])
    assert {"market_value_usd", "price_basis"} <= set(row["holdings"])
    assert {"bought_frac", "sold_frac"} <= set(row["turnover"])
    assert row["blank_reason"]                     # 레인 미가동 사유가 행 자체에 실린다


_SLEEVE_FNS = ["usdText", "sleeveAltAxisRow", "sleeveReasonText", "sleevePerfTable"]


def test_sleeve_table_renders_the_core_period_return_and_holdings_in_node_vm(tmp_path) -> None:
    row = dict(
        _us_core_row(tmp_path),
        period_return={
            "basis": "REALIZED_PLUS_UNREALIZED", "realized_net_usd": 120.5,
            "unrealized_net_usd": -40.25, "total_net_usd": 80.25, "cost_basis_usd": 9900.0,
            "on_cost_pct": 0.8106, "equity_usd": 100000.0, "on_equity_pct": 0.0803,
            "unmarked_n": 0, "blank_reason": None,
        },
        holdings={"n": 10, "symbols": [], "market_value_usd": 9859.75, "cost_basis_usd": 9900.0,
                  "unmarked_n": 1, "marks_asof_utc": None, "price_basis": "MIXED"},
        turnover={"status": "MEASURED", "bought_frac": 0.0994, "sold_frac": 0.0121,
                  "year_month": "2026-09", "equity_usd": 100000.0, "blank_reason": None},
    )
    payload = {"rows": [row], "coverage": {}, "decision_contract": {}}
    html = _render(
        tmp_path, [_var("RP_SLEEVE_KO")] + [_fn(name) for name in _SLEEVE_FNS],
        f"process.stdout.write(sleevePerfTable({json.dumps(payload, ensure_ascii=False)}));",
    )

    assert "기간수익 취득원가 대비 +0.81%" in html and "자본 대비 +0.08%" in html
    assert "보유 10종목 평가액 $9,859.75" in html and "가격 기준 MIXED" in html
    assert "미마크 1종목" in html
    assert "회전율 2026-09 매수 9.94%" in html and "매도 1.21%" in html
    # 구 조건(`r_blank_reason||unsupported_reason`)에서 빠져 있던 **행 자체의** 사유.
    # esc() 가 따옴표를 엔티티로 바꾸므로 인용부호 없는 앞부분으로 대조한다.
    assert row["blank_reason"][:20] in html


def test_sleeve_table_reads_on_cost_pct_and_not_a_neighbouring_key(tmp_path) -> None:
    row = dict(
        _us_core_row(tmp_path),
        period_return={"basis": "B", "realized_net_usd": 1.0, "unrealized_net_usd": 0.0,
                       "total_net_usd": 1.0, "cost_basis_usd": 100.0, "on_cost_pct": 1.0,
                       "equity_usd": 1000.0, "on_equity_pct": 0.1, "blank_reason": None},
    )
    payload = {"rows": [_renamed({"r": row}, ("r", "period_return"), "on_cost_pct", "on_cost_pct_v2")["r"]],
               "coverage": {}, "decision_contract": {}}
    html = _render(
        tmp_path, [_var("RP_SLEEVE_KO")] + [_fn(name) for name in _SLEEVE_FNS],
        f"process.stdout.write(sleevePerfTable({json.dumps(payload, ensure_ascii=False)}));",
    )

    assert "취득원가 대비 +1.00%" not in html


def test_kr_sleeve_rows_stay_krw_free_of_the_usd_axis(tmp_path) -> None:
    """국장 행에는 period_return/holdings 가 없다 — USD 문구가 국장 표에 새면 통화 오독이다."""
    payload = {"rows": [{"sleeve": "DAY", "status": "MEASURED", "n_closed": 3,
                         "turnover": {"status": "UNSUPPORTED", "blank_reason": "x"}}],
               "coverage": {}, "decision_contract": {}}
    html = _render(
        tmp_path, [_var("RP_SLEEVE_KO")] + [_fn(name) for name in _SLEEVE_FNS],
        f"process.stdout.write(sleevePerfTable({json.dumps(payload, ensure_ascii=False)}));",
    )

    assert "$" not in html and "기간수익" not in html


# --------------------------------------------------------------------------- #
# ⑦ 미장 두 날짜 (대상 세션 vs 관측일)
# --------------------------------------------------------------------------- #
def test_us_scan_label_separates_the_target_session_from_the_observation(tmp_path) -> None:
    state = _us_scan_state(tmp_path, market_context=None)
    # CLOSE 관측(9/4)의 대상 세션은 다음 NYSE 거래일이라 두 날짜가 다르다.
    assert state["observed_trading_date"] == "2026-09-04"
    assert state["trading_date"] != state["observed_trading_date"]

    label = _render(
        tmp_path, [_fn("usScanSessionLabel")],
        f"process.stdout.write(usScanSessionLabel({json.dumps(state, ensure_ascii=False)}));",
    )
    assert label == f"{state['trading_date']} 세션 · 스캔 2026-09-04"


def test_us_scan_label_does_not_repeat_the_date_when_they_match(tmp_path) -> None:
    label = _render(
        tmp_path, [_fn("usScanSessionLabel")],
        'process.stdout.write(usScanSessionLabel('
        '{"trading_date":"2026-09-04","observed_trading_date":"2026-09-04"}));',
    )
    assert label == "2026-09-04 세션"


# --------------------------------------------------------------------------- #
# ⑧ KR 지표 캘린더 (kr_macro_calendar → krMacroCalendarCard)
# --------------------------------------------------------------------------- #
def test_kr_macro_calendar_card_renders_rows_with_attribution(tmp_path) -> None:
    from stockbot.markets.kr.sources.kr_macro_calendar import SOURCE_ATTRIBUTION

    section = {
        "status": "OK",
        "rows": [{
            "event_id": "e1", "kind": "cpi", "label": "소비자물가지수",
            "title": "2026년 8월 소비자물가동향", "scheduled_at_utc": "2026-09-01T23:00:00+00:00",
            "scheduled_at_kst": "2026-09-02T08:00:00+09:00", "data_period": "2026-08",
            "source_url": "https://kostat.go.kr/x", "quality": "SCHEDULED",
        }],
        "attribution": SOURCE_ATTRIBUTION, "blank_reason": None,
    }
    html = _render(
        tmp_path, [_fn("httpsHref"), _fn("krMacroCalendarCard")],
        "process.stdout.write(krMacroCalendarCard("
        + json.dumps({"kr_macro_calendar": section}, ensure_ascii=False) + "));",
    )

    assert "2026-09-02 08:00" in html and "소비자물가지수" in html
    assert "2026-08" in html and "SCHEDULED" in html
    assert "출처" in html and SOURCE_ATTRIBUTION[:12] in html   # 출처표시 의무


def test_kr_macro_calendar_card_keeps_the_producers_blank_reason(tmp_path) -> None:
    """캐시 부재는 "예정 발표 없음"이 아니다 — 생산자 사유(수집 OFF/첫 배치 전)를 그대로 낸다."""
    from stockbot.markets.kr.sources.kr_macro_calendar import load_kr_macro_upcoming

    section = load_kr_macro_upcoming(tmp_path / "state")
    assert section["status"] == "EMPTY" and section["blank_reason"]
    html = _render(
        tmp_path, [_fn("httpsHref"), _fn("krMacroCalendarCard")],
        "process.stdout.write(krMacroCalendarCard("
        + json.dumps({"kr_macro_calendar": section}, ensure_ascii=False) + "));",
    )

    assert section["blank_reason"] in html
    assert section["attribution"] in html


# --------------------------------------------------------------------------- #
# ⑨ 러너 워치독 (/api/ops.runner_watchdog → 시스템 카드 1줄)
# --------------------------------------------------------------------------- #
_WATCHDOG_FNS = ["runnerWatchdogHealth", "runnerWatchdogDetail"]
_WATCHDOG_VARS = ["RUNNER_WATCHDOG_KO", "RUNNER_WATCHDOG_ALERT"]


def test_runner_watchdog_badge_renders_verdict_breaker_and_check_time(tmp_path) -> None:
    payload = {
        "available": True, "source": "refresh_stamp",
        "last_check_at": "2026-09-05T02:00:00+00:00", "verdict": "alive_heartbeat_stale",
        "reason": "heartbeat stale for 1200s", "window": "KR", "runner_alive": True,
        "heartbeat_age_sec": 1200.0, "check_interval_sec": 300.0,
        "last_event_at": "2026-09-05T01:55:00+00:00",
        "breaker": {"halted": False, "attempts_in_window": 1, "last_result": "restarted",
                    "updated_at_utc": "2026-09-05T01:55:00+00:00", "blank_reason": None},
        "errors": [], "blank_reason": None,
    }
    out = _render(
        tmp_path, [_var(name) for name in _WATCHDOG_VARS] + [_fn(n) for n in _WATCHDOG_FNS],
        "process.stdout.write(runnerWatchdogHealth()+'|'+runnerWatchdogDetail());",
        prelude=f"var _OPS={json.dumps({'runner_watchdog': payload}, ensure_ascii=False)};\n",
    )
    health, detail = out.split("|", 1)

    assert health == "BROKEN"                    # 경보 판정은 정상으로 강등되지 않는다
    assert "프로세스 생존·heartbeat 정지" in detail
    assert "heartbeat stale for 1200s" in detail
    assert "2026-09-05T02:00:00+00:00" in detail
    assert "breaker 열림 아님 시도 1회(restarted)" in detail


def test_runner_watchdog_badge_reports_a_missing_slot_as_unknown(tmp_path) -> None:
    from stockbot.surface.dashboard.ops_reader import OpsReader

    state, observe = tmp_path / "state", tmp_path / "observe"
    state.mkdir()
    observe.mkdir()
    payload = OpsReader(tmp_path, state_dir=state, observe_dir=observe)._runner_watchdog()
    assert payload["available"] is False

    out = _render(
        tmp_path, [_var(name) for name in _WATCHDOG_VARS] + [_fn(n) for n in _WATCHDOG_FNS],
        "process.stdout.write(runnerWatchdogHealth()+'|'+runnerWatchdogDetail());",
        prelude=f"var _OPS={json.dumps({'runner_watchdog': payload}, ensure_ascii=False)};\n",
    )
    health, detail = out.split("|", 1)

    assert health == "UNKNOWN"
    assert "워커 watchdog 슬롯 미가동 또는 첫 검사 전" in detail


def test_runner_watchdog_badge_says_the_server_is_old_when_the_section_is_absent(tmp_path) -> None:
    """구 서버(구획 자체 부재)를 "정상"으로 강등하지 않는다 — 재기동 필요를 화면이 말한다.

    "아직 조회 전(_OPS===null)"과도 구분한다 — 둘을 한 문장으로 뭉개면 낡은 서버가 영원히
    "불러오는 중"으로 보인다.
    """
    decls = [_var(name) for name in _WATCHDOG_VARS] + [_fn(n) for n in _WATCHDOG_FNS]
    case = "process.stdout.write(runnerWatchdogHealth()+'|'+runnerWatchdogDetail());"

    stale_server = _render(tmp_path, decls, case, prelude="var _OPS={};\n")
    health, detail = stale_server.split("|", 1)
    assert health == "UNKNOWN" and "서버 재기동이 필요합니다" in detail

    loading = _render(tmp_path, decls, case, prelude="var _OPS=null;\n")
    assert loading.split("|", 1)[1] == "운영 상태를 불러오는 중입니다."


# --------------------------------------------------------------------------- #
# ⑩ 미장 8-K 사건유형 축 (W11-A · /api/us/scan → provenance.sec_8k_event)
#    생산자 = us_scan._build_sec_8k_event_axis(us_edgar_fts 판독기 투영)
# --------------------------------------------------------------------------- #
_US_8K_INDEX_ROW = {
    "adsh": "0000320193-26-000041", "cik": 320193, "file_date": "2026-09-03",
    "ticker": "AAPL", "items": ["2.02"],
}


def _us_8k_axis(tmp_path: Path) -> dict:
    """색인 생산자(EDGAR FTS) → 판독기 → 스캔 투영까지 **실제 코드**로 만든 축."""
    from stockbot.markets.us.sources.us_edgar_fts import (
        EdgarFtsConfig,
        load_us_8k_event_index,
        refresh_us_8k_event_index,
    )
    from stockbot.strategies.us_scan import _build_sec_8k_event_axis

    now = datetime(2026, 9, 4, 21, 0, tzinfo=UTC)

    def fetch(url: str):
        rows = [_US_8K_INDEX_ROW] if "startdt=2026-09-03" in url else []
        return {"hits": {"total": {"value": len(rows), "relation": "eq"}, "hits": [
            {"_source": {
                "adsh": row["adsh"], "ciks": [row["cik"]], "file_date": row["file_date"],
                "form": "8-K", "root_forms": ["8-K"], "items": row["items"],
                "display_names": [f"Apple Inc. ({row['ticker']}) (CIK {row['cik']})"],
            }} for row in rows
        ]}}

    refresh_us_8k_event_index(
        tmp_path / "us_state", now=now, lookback_days=2,
        config=EdgarFtsConfig(fetch_json=fetch),
    )
    selected = [type("_R", (), {"symbol": "AAPL"})(), type("_R", (), {"symbol": "MSFT"})()]
    return _build_sec_8k_event_axis(
        selected, load_us_8k_event_index(tmp_path / "us_state"), now=now
    )


def _us_scan_state_with_8k(tmp_path: Path, axis: dict | None) -> dict:
    from stockbot.shared.contracts.candidate_schema import DataQuality
    from stockbot.strategies.us_candidate_writer import write_us_candidate_file
    from stockbot.surface.dashboard.us_observe_reader import UsObserveReader

    out = tmp_path / "candidates"
    out.mkdir(parents=True, exist_ok=True)
    write_us_candidate_file(
        [], output_dir=out, trading_date="2026-09-04", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="yfinance", stale_symbols=()),
        sec_8k_event=axis,
    )
    return UsObserveReader(out).state(now=datetime(2026, 9, 4, 21, 0, tzinfo=UTC))


def test_us_8k_axis_payload_reaches_the_scan_route_shape(tmp_path) -> None:
    """위젯이 읽는 키(rows[].event_types·filed_at_utc·filed_at_basis)를 생산자가 실제로 쓴다."""
    axis = _us_8k_axis(tmp_path)
    state = _us_scan_state_with_8k(tmp_path, axis)

    row = state["sec_8k_event"]["rows"][0]
    assert row["symbol"] == "AAPL" and row["event_types"] == ["2.02"]
    assert row["filed_at_basis"] == "FILE_DATE_DISSEMINATION_CLOSE_BOUND"
    assert row["filed_at_utc"] == "2026-09-04T02:00:00Z"
    assert state["sec_8k_event"]["decision_weight"] == 0.0
    assert state["sec_8k_event"]["candidates_checked"] == 2


def test_us_8k_cell_renders_items_and_stamp_in_node_vm(tmp_path) -> None:
    state = _us_scan_state_with_8k(tmp_path, _us_8k_axis(tmp_path))
    html = _render(
        tmp_path,
        [_fn("us8kBySymbol"), _var("US_8K_BASIS_KO"), _fn("us8kCellHtml"),
         _fn("us8kAxisNoteHtml")],
        "var m=us8kBySymbol(_US_SCAN);"
        "process.stdout.write(us8kCellHtml(m['AAPL'])+us8kCellHtml(m['MSFT'])+"
        "us8kAxisNoteHtml(_US_SCAN));",
        prelude=f"var _US_SCAN={json.dumps(state, ensure_ascii=False)};\n",
    )

    assert "2.02" in html and "2026-09-04 02:00" in html
    assert "제출일 22:00 ET 상한" in html          # basis 성질을 화면이 말한다
    assert "8-K 사건 1건 / 후보 2" in html
    assert "가중 0" in html
    # W13 C2: 모바일 표 카드화(data-label)로 칸 이름이 붙었다 — 사건 없는 후보는 여전히 빈 칸이다.
    assert html.count('<td class="l" data-label="8-K">—</td>') == 1


def test_us_8k_cell_reads_the_producer_keys_not_a_fallback(tmp_path) -> None:
    """뮤테이션 — 생산자 키 이름을 바꾸면 값이 화면에서 **사라진다**(다른 키 주워오기 0)."""
    state = _us_scan_state_with_8k(tmp_path, _us_8k_axis(tmp_path))
    mutated = _renamed(state, ("sec_8k_event", "rows", 0), "event_types", "event_codes")
    html = _render(
        tmp_path,
        [_fn("us8kBySymbol"), _var("US_8K_BASIS_KO"), _fn("us8kCellHtml")],
        "process.stdout.write(us8kCellHtml(us8kBySymbol(_US_SCAN)['AAPL']));",
        prelude=f"var _US_SCAN={json.dumps(mutated, ensure_ascii=False)};\n",
    )

    assert "2.02" not in html and "항목 미각인" in html


def test_us_8k_note_distinguishes_a_missing_slot_from_zero_events(tmp_path) -> None:
    """"수집 슬롯 미가동"과 "사건 0건"은 다른 문장이다(빈 배열로 위장 금지)."""
    absent = _us_scan_state_with_8k(tmp_path, None)
    html_absent = _render(
        tmp_path, [_fn("us8kAxisNoteHtml")],
        "process.stdout.write(us8kAxisNoteHtml(_US_SCAN));",
        prelude=f"var _US_SCAN={json.dumps(absent, ensure_ascii=False)};\n",
    )
    assert "수집 슬롯(us_8k_event_index) 미가동" in html_absent

    empty = {"sec_8k_event": {
        "rows": [], "candidates_checked": 21, "index_generated_at_utc": "2026-09-04T13:00:00Z",
        "index_health": "OK", "decision_weight": 0.0,
        "blank_reason": "선별 후보 중 관측가능한 8-K 제출이 없다(색인 창 밖이거나 발행 자체가 없음).",
        "note": "가중 0",
    }}
    html_empty = _render(
        tmp_path, [_fn("us8kAxisNoteHtml")],
        "process.stdout.write(us8kAxisNoteHtml(_US_SCAN));",
        prelude=f"var _US_SCAN={json.dumps(empty, ensure_ascii=False)};\n",
    )
    assert "관측가능한 8-K 제출이 없다" in html_empty and "8-K 사건 0건 / 후보 21" in html_empty


# --------------------------------------------------------------------------- #
# ⑪ 해외(비-US) 발표 일정 (W11-A · surface macro_release_analysis.foreign_upcoming)
# --------------------------------------------------------------------------- #
def test_foreign_macro_schedule_renders_country_rows_and_the_no_number_note(tmp_path) -> None:
    analysis = {
        "foreign_upcoming": [
            {"country": "EUR", "title_raw": "German Prelim CPI m/m",
             "scheduled_at_utc": "2026-09-11T06:00:00+00:00", "importance_raw": "High",
             "previous_raw": "0.1%"},
            {"country": "JPY", "title_raw": "BOJ Policy Rate",
             "scheduled_at_utc": "2026-09-12T03:00:00+00:00", "importance_raw": "High"},
        ],
        "foreign_countries": {"EUR": 1, "JPY": 1},
        "foreign_note": "비-US 일정은 제목 원문·중요도만 보존합니다(추적 kind·예상 숫자 없음).",
    }
    html = _render(
        tmp_path, [_fn("macroForeignScheduleHtml")],
        f"process.stdout.write(macroForeignScheduleHtml({json.dumps(analysis, ensure_ascii=False)}));",
    )

    assert "German Prelim CPI m/m" in html and "BOJ Policy Rate" in html
    assert "EUR 1" in html and "JPY 1" in html
    assert "2026-09-11 06:00" in html
    assert "예상 숫자 없음" in html

    # 축이 비면 아무 것도 그리지 않는다(빈 표 껍데기로 "해외 일정 없음"을 위장하지 않는다).
    empty = _render(
        tmp_path, [_fn("macroForeignScheduleHtml")],
        "process.stdout.write(macroForeignScheduleHtml({foreign_upcoming:[]}));",
    )
    assert empty == ""


# --------------------------------------------------------------------------- #
# ⑫ 섹터 소속 2차 관측 (W11-A · /api/us/sector_etf_holdings → usSectorEtfCard)
# --------------------------------------------------------------------------- #
def _sector_etf_route_state(tmp_path: Path, payload: dict | None) -> dict:
    """생산자(SPDR provider 계약 payload) → 라우트 투영 실경로."""
    from fastapi.testclient import TestClient

    from stockbot.shared.utils.atomic_json import write_json
    from stockbot.surface.dashboard.app import create_app

    us_state = tmp_path / "us_state"
    us_state.mkdir(parents=True, exist_ok=True)
    if payload is not None:
        write_json(us_state / "us_sector_etf_holdings.json", payload)
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    for path in (state_dir, log_dir):
        path.mkdir(parents=True, exist_ok=True)
    client = TestClient(create_app(
        state_dir, log_dir,
        surface_snapshot_path=tmp_path / "observe" / "surface_snapshot.json",
        us_state_dir=us_state,
    ))
    return client.get("/api/us/sector_etf_holdings").json()


def _spdr_payload() -> dict:
    """provider ``refresh_us_sector_etf_holdings`` 가 쓰는 형상 그대로(키 이름이 계약)."""
    return {
        "schema": "us_sector_etf_holdings.v1",
        "utc_date": "2026-09-05",
        "generated_at_utc": "2026-09-05T13:00:00Z",
        "license": {"status": "PUBLISHER_TERMS_UNVERIFIED", "note": "발행처 약관 미확인"},
        "analysis_unit": "DAY_LEVEL",
        "decision_weight": 0.0,
        "role": "OBSERVATION_ONLY_NOT_SECTOR_SSOT",
        "funds": [{"fund_ticker": "XLK", "fund_name": "Technology Select Sector SPDR",
                   "as_of": "2026-09-04", "holding_count": 73, "holdings": []}],
        "comparison": {
            "per_fund": [{
                "fund_ticker": "XLK", "fund_name": "Technology Select Sector SPDR",
                "as_of": "2026-09-04", "holdings": 73, "labeled": 73, "unlabeled": 0,
                "modal_sector": "Technology", "modal_count": 56, "disagree": 17,
                "label_counts": {"Technology": 56, "Consumer Discretionary": 17},
            }],
            "fund_count": 1, "symbol_count": 73, "labeled_total": 73, "unlabeled_total": 0,
            "disagree_total": 17, "multi_fund_symbols": [],
            "basis": "NASDAQ 라벨의 펀드별 최빈값 대비 이탈 수. 손수 만든 분류 대응표를 쓰지 않는다.",
        },
        "health": {"status": "OK", "source_errors": [], "empty_sources": [], "fund_count": 1},
    }


def test_sector_etf_card_renders_the_disagreement_count_in_node_vm(tmp_path) -> None:
    state = _sector_etf_route_state(tmp_path, _spdr_payload())
    html = _render(
        tmp_path, [_fn("usSectorEtfCard")],
        "process.stdout.write(usSectorEtfCard());",
        prelude=f"var _US_SECTOR_ETF={json.dumps(state, ensure_ascii=False)};\n",
    )

    assert "XLK" in html and "Technology" in html
    assert "불일치 합계 17" in html and "라벨 73" in html
    assert "OBSERVATION_ONLY_NOT_SECTOR_SSOT" in html   # 소속 SSOT 가 아니라는 사실을 화면이 말한다
    assert "가중 0.0" in html
    assert "약관 미확인" in html


def test_sector_etf_card_reads_the_producer_key_not_a_fallback(tmp_path) -> None:
    state = _sector_etf_route_state(tmp_path, _spdr_payload())
    mutated = _renamed(state, ("disagreements", 0), "disagree", "mismatch_count")
    html = _render(
        tmp_path, [_fn("usSectorEtfCard")],
        "process.stdout.write(usSectorEtfCard());",
        prelude=f"var _US_SECTOR_ETF={json.dumps(mutated, ensure_ascii=False)};\n",
    )

    # 표의 불일치 칸이 '—' 로 비어야 한다(다른 키에서 조용히 주워 오지 않는다).
    assert "<td class=\"num\">—</td>" in html


def test_sector_etf_card_says_why_when_the_comparison_is_absent(tmp_path) -> None:
    payload = _spdr_payload()
    payload["comparison"] = {
        "status": "NOT_COMPUTED",
        "blank_reason": "비교 대상 섹터 맵이 주어지지 않았다(호출자 미주입).",
    }
    state = _sector_etf_route_state(tmp_path, payload)
    html = _render(
        tmp_path, [_fn("usSectorEtfCard")],
        "process.stdout.write(usSectorEtfCard());",
        prelude=f"var _US_SECTOR_ETF={json.dumps(state, ensure_ascii=False)};\n",
    )
    assert "비교 대상 섹터 맵" in html

    missing = _sector_etf_route_state(tmp_path / "empty", None)
    html_missing = _render(
        tmp_path, [_fn("usSectorEtfCard")],
        "process.stdout.write(usSectorEtfCard());",
        prelude=f"var _US_SECTOR_ETF={json.dumps(missing, ensure_ascii=False)};\n",
    )
    assert "us_sector_etf_holdings" in html_missing


# --------------------------------------------------------------------------- #
# ⑩ W13 잔여 — 생산자는 싣는데 데스크가 안 그리던 축 4종 + 표시 어휘 2종
#     ⑩-1 연구 계보 경고(instrument_workspaces.warnings · trading_scenario_views.expired_lineage)
#     ⑩-2 수량 상한 스탬프(entry_meta/deny features 의 ``liquidity`` 구획)
#     ⑩-3 계좌 시장 미상 버킷(account_reader.build_account_by_market UNKNOWN)
#     ⑩-4 신선도 배지 어휘(손상 / 낡음 / 둘 다)
#     ⑩-5 폴링 재렌더 가드(같은 HTML 이면 DOM 을 건드리지 않는다)
# --------------------------------------------------------------------------- #
_LINEAGE_DECLS = [
    _var("LINEAGE_WARN_KO"), _var("LINEAGE_EXPIRED_KO"), _var("LINEAGE_TAIL"),
    _fn("lineageCounts"), _fn("lineageLinesHtml"), _fn("lineageCellHtml"),
    _fn("lineageSymbolNote"),
]


def _workspace_section_with_warnings() -> dict:
    """생산자를 그대로 돌려 만든 경고 실물(손으로 쓴 JSON 이 아니다).

    같은 종목의 **더 이른** 스캔·분석을 가리키는 것은 손상이 아니라 시간 공존이라
    ``build_instrument_workspace_section`` 이 errors 가 아닌 warnings 로 싣는다.
    """
    from stockbot.analysis.build_instrument_workspace import (
        build_instrument_workspace_section,
    )

    analysis = {
        "symbol": "005930", "market": "KR", "analysis_id": "analysis-1",
        "revision": "analysis.rev1", "evidence_set_id": "evidence-1",
        "quick": {
            "pit_cutoff": "2026-07-30T01:00:00+00:00",
            "market_snapshot": {"bar_revision": "bars_111111111111111111111111"},
        },
    }
    older_candidate = {
        "symbol": "005930", "candidate_id": "scan-1:005930", "scan_run_id": "scan-1",
        "scan_price_as_of": "2026-07-30T00:59:00+00:00",
        "bar_revision": "bars_222222222222222222222222",
    }
    return build_instrument_workspace_section(
        analysis_items=[analysis],
        chart_items=[{"symbol": "005930", "market": "KR",
                      "bar_set_id": "bars_111111111111111111111111"}],
        candidate_rows=[older_candidate],
        watchlist_rows=[], scenario_rows=[], position_rows=[],
    )


def test_lineage_vocabulary_is_the_producers_codes_not_an_invented_set() -> None:
    """화면 어휘가 생산자 코드와 어긋나면 경고가 원문 토큰으로 새어 나온다(사용자 문장 실패)."""
    workspace_src = (
        Path(__file__).resolve().parents[2]
        / "stockbot" / "analysis" / "build_instrument_workspace.py"
    ).read_text(encoding="utf-8")
    view_src = (
        Path(__file__).resolve().parents[2]
        / "stockbot" / "analysis" / "build_trading_scenario_view.py"
    ).read_text(encoding="utf-8")

    produced = set(re.findall(r'_warning\(\s*warnings, symbol, "([A-Z_]+)"', workspace_src))
    assert produced, "생산자에서 warning 코드를 못 찾았다(정규식 드리프트)"
    shown = set(re.findall(r"^  ([A-Z_]+):", _var("LINEAGE_WARN_KO"), re.M))
    assert produced == shown, f"경고 코드 어휘 드리프트: 생산자 {produced} vs 화면 {shown}"

    lineage_block = view_src[view_src.index("expired_lineage: list"):
                             view_src.index("expired_lineage.append")]
    reasons = set(re.findall(r'"([A-Z_]+)"', lineage_block))
    shown_reasons = set(re.findall(r"^  ([A-Z_]+):", _var("LINEAGE_EXPIRED_KO"), re.M))
    assert reasons == shown_reasons, f"만료 사유 어휘 드리프트: {reasons} vs {shown_reasons}"


def test_lineage_card_counts_the_producers_warnings_in_node_vm(tmp_path) -> None:
    """생산자 warnings → 시스템 화면 '데이터 신선도' 카드의 사용자 문장 + 건수."""
    section = _workspace_section_with_warnings()
    assert section["status"] == "VALID" and section["errors"] == []
    assert section["warnings"][0]["code"] == "CANDIDATE_NOT_PINNED"

    html = _render(
        tmp_path, _LINEAGE_DECLS, "process.stdout.write(lineageCellHtml('warnings'));",
        prelude=(
            "var _LINEAGE={workspaces:"
            + json.dumps(section, ensure_ascii=False)
            + ", views:null, error:null};\n"
        ),
    )
    assert "저장된 분석과 다른 봉을 가리키는 스캔 후보" in html
    assert "CANDIDATE_NOT_PINNED" not in html, "원문 토큰이 사용자에게 그대로 나갔다"
    assert "손상이 아니라 시간 공존" in html


def test_lineage_card_counts_expired_rows_with_their_reason(tmp_path) -> None:
    """만료·종결 계보는 '지난 기록'으로 따로 센다(errors 로 섞지 않는다).

    행 형상은 생산자 ``expired_lineage.append({request_id, symbol, reason})`` 그대로다.
    """
    views = {
        "status": "VALID", "count": 11, "items": [], "errors": [],
        "expired_lineage": [
            {"request_id": f"auto-evaluation-{i}", "symbol": "005930",
             "reason": "ANALYSIS_ID_SUPERSEDED"} for i in range(3)
        ],
    }
    html = _render(
        tmp_path, _LINEAGE_DECLS, "process.stdout.write(lineageCellHtml('expired'));",
        prelude=("var _LINEAGE={workspaces:null, views:"
                 + json.dumps(views, ensure_ascii=False) + ", error:null};\n"),
    )
    assert "재분석으로 교체된 분석을 가리키는 종결·만료 평가" in html
    assert ">3</b>건" in html
    assert "지난 기록" in html


def test_lineage_card_separates_never_loaded_missing_axis_and_a_failed_fetch(tmp_path) -> None:
    """빈칸 3종을 한 낱말로 뭉개지 않는다: 조회 전 / 축 부재 / 조회 실패(조용한 폴백 금지)."""
    cases = {
        "null": ("var _LINEAGE=null;\n", "확인 중"),
        "error": ("var _LINEAGE={workspaces:null, views:null, error:'HTTP 500'};\n", "조회 실패"),
        "no_section": ("var _LINEAGE={workspaces:null, views:null, error:null};\n", "구획 없음"),
        "no_axis": ("var _LINEAGE={workspaces:{status:'VALID', items:[]}, views:null,"
                    " error:null};\n", "축 없음"),
    }
    for name, (prelude, expected) in cases.items():
        html = _render(
            tmp_path, _LINEAGE_DECLS, "process.stdout.write(lineageCellHtml('warnings'));",
            prelude=prelude,
        )
        assert expected in html, f"{name}: {html}"
    # 경고 0건은 '없음'이지 '축 없음'이 아니다(둘은 다른 사실이다).
    zero = _render(
        tmp_path, _LINEAGE_DECLS, "process.stdout.write(lineageCellHtml('warnings'));",
        prelude="var _LINEAGE={workspaces:{warnings:[]}, views:null, error:null};\n",
    )
    assert zero.strip() == "없음"


def test_analysis_screen_explains_the_empty_scenario_link_with_the_same_sentence(
    tmp_path,
) -> None:
    """종목분석 화면의 시나리오 카드가 '왜 비었나'를 같은 문장으로 말한다(양쪽 분기 모두)."""
    section = _workspace_section_with_warnings()
    html = _render(
        tmp_path, [_fn("lineageSymbolNote"), _var("LINEAGE_WARN_KO"), _var("LINEAGE_TAIL")],
        "process.stdout.write(lineageSymbolNote('005930')+'|'+lineageSymbolNote('000660'));",
        prelude=("var SNAP={instrument_workspaces:"
                 + json.dumps(section, ensure_ascii=False) + "};\n"),
    )
    mine, other = html.split("|")
    assert "저장된 분석과 다른 봉을 가리키는 스캔 후보" in mine
    assert other == "", "다른 종목의 경고를 가져다 붙였다"

    cards = _fn("scenarioCards")
    assert cards.count("lineageWhy") >= 3, "시나리오 0건·N건 두 분기 모두에서 사유를 말해야 한다"


def test_system_screen_loads_the_lineage_sections_outside_its_snapshot_contract() -> None:
    """이 두 구획은 시스템 화면의 섹션 계약 밖이라 **따로** 받는다(스냅샷 세대당 1회).

    계약에 넣어 15초마다 받으면 workspace 목록(실측 292KB)이 매 폴링 전송된다.
    """
    from stockbot.surface.dashboard.app import SCREEN_SECTIONS

    for key in ("instrument_workspaces", "trading_scenario_views"):
        assert key not in SCREEN_SECTIONS["system"]
    loader = _fn("loadResearchLineage")
    assert "sections=instrument_workspaces,trading_scenario_views" in loader
    assert "_lineageKey===key" in loader, "세대 캐시가 없으면 폴링마다 다시 받는다"
    assert "renderSystem(SNAP)" in loader, "받아 놓고 다시 그리지 않으면 화면은 '확인 중' 그대로다"
    assert "loadResearchLineage(s.snapshot_id)" in _fn("renderSystem")
    card = _fn("freshnessCard")
    assert "lineageCellHtml('warnings')" in card and "lineageCellHtml('expired')" in card


# ── ⑩-2 수량 상한 스탬프 ──────────────────────────────────────────────────────
_CAP_DECLS = [
    _var("SIZE_CAP_KO"), _var("ADV_BASIS_KO"), _fn("euroRo"), _fn("sizeCapKo"),
    _fn("sizeCapMetaOf"), _fn("sizeCapText"),
]


def _real_liquidity_stamp() -> dict:
    """실 사이저 결과 + order_loop 이 각인하는 구획 키(``entry_meta['liquidity']``) 그대로."""
    from stockbot.shared.quant.risk_sizer import RiskSizer

    sizer = RiskSizer()
    adv = 1_000_000_000.0
    result = sizer.size_long(
        entry_price=70_000.0, atr=1_000.0, account_equity=100_000_000.0,
        avg_daily_turnover_krw=adv,
    )
    return {
        "avg_daily_turnover_krw": adv,
        "adv_basis": "official",
        "participation_pct": result.participation_pct,
        "capped_by": result.capped_by,
        "max_participation_pct": sizer.params.max_participation_pct,
    }


def test_adv_basis_labels_match_the_session_audit_vocabulary() -> None:
    """분모 출처 어휘는 세션 감사와 같은 말을 쓴다(같은 사실을 두 이름으로 부르지 않는다)."""
    from stockbot.learning.measurement.live_session_audit import _ADV_BASIS_LABELS

    shown = dict(re.findall(r"(\w+):'([^']+)'", _var("ADV_BASIS_KO")))
    assert shown == _ADV_BASIS_LABELS


def test_size_cap_stamp_renders_the_real_sizer_values_in_node_vm(tmp_path) -> None:
    """참여율 clip 은 '왜 못 샀나'·보유 행에서 사용자 문장으로 읽힌다."""
    stamp = _real_liquidity_stamp()
    assert stamp["capped_by"] is not None and stamp["participation_pct"] == stamp[
        "participation_pct"
    ]

    html = _render(
        tmp_path, _CAP_DECLS,
        "process.stdout.write(sizeCapText({entry_meta:{liquidity:"
        + json.dumps(stamp, ensure_ascii=False) + "}}));",
    )
    assert "수량 축소" in html and "하루 거래대금의" in html
    assert "분모 출처 공식 체결대금" in html
    assert "capped_by" not in html and "participation" not in html

    # 뮤테이션 — 생산자 키 이름을 바꾸면 문장이 사라진다(다른 키에서 주워 오지 않는다).
    renamed = dict(stamp)
    renamed["clip_pct"] = renamed.pop("participation_pct")
    renamed["capped"] = renamed.pop("capped_by")
    del renamed["adv_basis"]
    gone = _render(
        tmp_path, _CAP_DECLS,
        "process.stdout.write(JSON.stringify(sizeCapText({entry_meta:{liquidity:"
        + json.dumps(renamed, ensure_ascii=False) + "}})));",
    )
    assert gone == '""'


def test_size_cap_says_unmeasured_instead_of_zero_when_adv_is_absent(tmp_path) -> None:
    """ADV 결손(NaN → JSON null)은 '0%'가 아니라 '미측정'이다(조용한 강등 금지)."""
    row = {"features": {"liquidity": {"adv_basis": "unavailable", "participation_pct": None,
                                      "capped_by": "risk_budget"}}}
    html = _render(
        tmp_path, _CAP_DECLS,
        "process.stdout.write(sizeCapText(" + json.dumps(row, ensure_ascii=False) + "));",
    )
    assert "미측정" in html and "0.00%" not in html
    assert "리스크 예산으로 수량 축소" in html


def test_size_cap_is_silent_when_no_producer_stamped_the_row(tmp_path) -> None:
    """스탬프가 없으면 아무 문장도 만들지 않는다(없는 사실 표기 금지)."""
    html = _render(
        tmp_path, _CAP_DECLS,
        "process.stdout.write(JSON.stringify([sizeCapText({detail:{plan_id:'p'}}),"
        "sizeCapText({}), sizeCapText(null)]));",
    )
    assert json.loads(html) == ["", "", ""]


def test_size_cap_sentence_is_wired_into_both_consumer_rows() -> None:
    """'왜 못 샀나' 행과 보유·관리 행 두 자리 모두에서 읽힌다(한 자리만 고치면 미완료)."""
    assert "sizeCapText(r)" in _fn("autoWhyNotBody")
    assert "sizeCap:sizeCapText(r)" in _fn("autoPosRow")
    assert "x.sizeCap" in _fn("autoPositionsBody")


# ── ⑩-3 계좌 시장 미상 버킷 ───────────────────────────────────────────────────
def _unknown_bucket_payload() -> dict:
    """실 판독기(build_account_by_market)가 만든 UNKNOWN 버킷."""
    from stockbot.surface.dashboard.account_reader import build_account_by_market

    lane = {
        "items": [
            {"symbol": "005930", "company_name": "삼성전자", "market": "KR",
             "currency": "KRW", "market_value": {"amount": "100"}},
            {"symbol": "999999", "company_name": "라벨없는종목",
             "market_value": {"amount": "50"}},
        ],
        "cash": {"krw": "1000"},
    }
    return build_account_by_market(lane)


def test_account_unknown_bucket_is_listed_with_symbol_and_reason_in_node_vm(tmp_path) -> None:
    """시장을 못 정한 보유는 숨기지 않고 합산 탭에서 종목·사유를 드러낸다."""
    by_market = _unknown_bucket_payload()
    assert by_market["UNKNOWN"]["holdings_count"] == 1
    assert by_market["KR"]["holdings_count"] == 1

    html = _render(
        tmp_path, [_fn("acctUnknownBlockHtml")],
        "process.stdout.write(acctUnknownBlockHtml("
        + json.dumps(by_market, ensure_ascii=False) + "));",
    )
    assert "시장 미상 1건" in html
    assert "999999" in html and "라벨없는종목" in html
    assert "시장 라벨 없음" in html
    assert by_market["UNKNOWN"]["blank_reason"] in html
    assert "005930" not in html, "시장이 정해진 행까지 미상 목록에 넣었다"

    empty = _render(
        tmp_path, [_fn("acctUnknownBlockHtml")],
        "process.stdout.write(JSON.stringify(acctUnknownBlockHtml({UNKNOWN:"
        "{holdings_count:0, holdings:[]}})));",
    )
    assert empty == '""', "미상 0건인데 빈 표를 그린다"


def test_account_all_tab_shows_the_unknown_bucket_and_marks_the_row() -> None:
    """합산 탭이 그 블록을 실제로 부르고, 표의 시장 칸도 빈칸 대신 '미상'을 말한다."""
    render = _fn("renderAccount")
    assert "market==='ALL'? acctUnknownBlockHtml(bm) : ''" in render
    assert '<span class="hbadge UNKNOWN">미상</span>' in render


# ── ⑩-4 신선도 배지 어휘 ──────────────────────────────────────────────────────
def test_freshness_badge_separates_stale_only_from_broken(tmp_path) -> None:
    """DEGRADED 의 두 원인을 한 낱말로 뭉개지 않는다(낡음만 = '일부 낡음')."""
    decls = [_var("FRESH_TONE"), _var("FRESH_KO"), _fn("freshOf"), _fn("freshKo"), _fn("freshBadgeHtml")]
    cases = {
        "stale_only": ({"broken_sections": [], "stale_sections": ["sector_rs"]}, "일부 낡음"),
        "broken_only": ({"broken_sections": ["candidates"], "stale_sections": []}, "일부 손상"),
        "both": ({"broken_sections": ["candidates"], "stale_sections": ["sector_rs"]},
                 "일부 손상"),
    }
    for name, (sections, expected) in cases.items():
        payload = {"data_freshness": {"level": "DEGRADED", "reason": "r", **sections}}
        html = _render(
            tmp_path, decls,
            "process.stdout.write(freshBadgeHtml("
            + json.dumps(payload, ensure_ascii=False) + "));",
        )
        assert expected in html, f"{name}: {html}"
        if expected == "일부 낡음":
            assert "일부 손상" not in html


# ── ⑩-5 폴링 재렌더 가드 ──────────────────────────────────────────────────────
def test_polling_repaint_is_skipped_only_when_the_html_is_identical(tmp_path) -> None:
    """같은 내용이면 DOM 을 건드리지 않는다(입력 포커스·스크롤 보존) — 다르면 반드시 그린다."""
    stub = (
        "var _els={};\n"
        "function $(id){ return _els[id]; }\n"
        "function mk(id){ return {id:id, innerHTML:''}; }\n"
    )
    case = (
        "_els.box=mk('box');\n"
        "var a=paint('box','<b>1</b>'), b=paint('box','<b>1</b>'), c=paint('box','<b>2</b>');\n"
        "_els.box=mk('box');\n"                     # 컨테이너가 새로 만들어진 경우
        "var d=paint('box','<b>2</b>');\n"
        "process.stdout.write(JSON.stringify([a,b,c,d,_els.box.innerHTML]));\n"
    )
    out = _render(tmp_path, [_var("_paintSig"), _fn("paint")], case, prelude=stub)
    assert json.loads(out) == [True, False, True, True, "<b>2</b>"]


def test_every_polled_screen_paints_through_the_guard() -> None:
    """폴링이 다시 그리는 화면 컨테이너는 전부 가드를 지난다(한 자리만 고치면 미완료 · §3-K)."""
    for view in ("brief", "portfolio", "scan", "watch", "screener", "auto", "account",
                 "system", "brain", "learn", "library"):
        assert f"$('v-{view}').innerHTML=" not in _HTML, f"{view} 가 가드를 우회한다"
        assert f"paint('v-{view}', " in _HTML
    assert "paint('searchEntry', searchEntryHtml(" in _fn("renderSearch")
