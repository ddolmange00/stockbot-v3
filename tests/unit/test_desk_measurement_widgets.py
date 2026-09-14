"""DK-18 W5-b(+W6-b/g ⑥) — 생산자만 있고 화면 소비자가 0 이던 측정·학습 축의 데스크 위젯 회귀 락.

두 층을 함께 잠근다(둘 중 하나만 있으면 거짓 통과다):

1. **페이로드 계약** — 위젯이 읽는 키가 *실제 판독기 산출물*에 있는가. 판독기를 직접 돌려
   payload 를 만들고(손으로 쓴 JSON 이 아니다) 키를 대조한다.
2. **런타임 렌더** — 그 payload 로 desk.html 의 위젯 함수를 node 위에서 실제 실행해 값이
   화면 문자열까지 도달하는가. 키를 rename 한 뮤테이션 payload 로 같은 함수를 다시 돌려
   **값이 사라지는 것**을 확인한다 — 위젯이 그 키를 정말 읽는다는 증거이자, 다른 키에서
   조용히 주워 오는 폴백이 없다는 증거다(§3-O② 조용한 폴백 금지).

축 ↔ API 대응:
  ① 미장 후보 태그·등급  /api/us/scan items[].tags · items[].candidate_grade
  ② 태그 edge            /api/tag_edge
  ③ 장마감 회고          /api/eod_review
  ④ 개선 루프            /api/improvement (+ /api/cohort 는 기존 소비자 pfCohortCard 의 live 형상)
  ⑤ 미장 등급 정산·시드축 /api/us/candidate_grade_forward · /api/us/shadow_perf.by_strategy
  ⑥ 종목 방향 등급 2팔 정산 /api/direction_grade (KR·US 한 카드 — 판정별 표시 계약을 잠근다:
     UNDETECTABLE = 진행도만 · PASS/FAIL = 두 팔 실측치·꼬리·규모별 IC·비용 모델 · 확률 어휘 0)
"""
from __future__ import annotations

import copy
import json
import shutil
import subprocess
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

from stockbot.learning import direction_grade as dg
from stockbot.learning import us_stock_direction_grade as us_grade
from stockbot.learning.measurement import stock_direction_grade as kr_grade
from stockbot.learning.measurement.candidate_grade_forward import (
    CONTROL_SAME_SCAN_PEERS,
    VERDICT_MEASURED,
    GradeCohort,
    GradeForwardReport,
    GradeHorizon,
    GradeVerdict,
    ScanEvaluation,
    TagContrast,
    save_grade_forward_report,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateGrade,
    DataQuality,
    GradeMeasurementContract,
)
from stockbot.shared.paths import (
    stock_direction_grade_report_path,
    us_stock_direction_grade_report_path,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.strategies.us_candidate_writer import UsCandidateInput, write_us_candidate_file
from stockbot.strategies.us_scout import UsScoutResult
from stockbot.surface.dashboard.candidate_grade_forward_reader import CandidateGradeForwardReader
from stockbot.surface.dashboard.cohort_reader import CohortReader
from stockbot.surface.dashboard.direction_grade_reader import DirectionGradeReader
from stockbot.surface.dashboard.eod_review_reader import EodReviewReader
from stockbot.surface.dashboard.improvement_reader import ImprovementReader
from stockbot.surface.dashboard.shadow_reader import ShadowReader
from stockbot.surface.dashboard.us_observe_reader import UsObserveReader
from stockbot.surface.dashboard.us_shadow_perf_reader import UsShadowPerfReader

_HTML = (
    Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
).read_text(encoding="utf-8")

_OK = DataQuality(status="OK", provider="test", stale_symbols=())
_BASIS = "NEXT_OPEN_TO_CLOSE"


# --------------------------------------------------------------------------- #
# node 하네스 — desk.html 인라인 JS 의 최상위 함수만 떼어내 실제로 실행한다.
# --------------------------------------------------------------------------- #
def _fn(name: str) -> str:
    """``function <name>(`` 한 개의 본문(다음 최상위 함수 직전까지).

    파일 전체 grep 은 다른 카드의 문자열에 걸려 통과·실패가 둘 다 거짓이 된다. 함수가
    사라지면(이름 변경·삭제) 그 자체가 회귀이므로 IndexError 로 실패시킨다.
    """
    start = _HTML.index(f"\nfunction {name}(")
    return _HTML[start : _HTML.index("\nfunction ", start + 1)]


def _var(name: str) -> str:
    """``var <name>=...;`` 한 줄(모듈 스코프 어휘 상수). 스텁으로 베끼면 desk 원본이 바뀌어도
    테스트가 옛 어휘로 통과하므로 **원본 줄을 그대로** 실행한다."""
    start = _HTML.index(f"\nvar {name}=")
    return _HTML[start + 1 : _HTML.index("\n", start + 1)] + "\n"


#: 위젯이 쓰는 공용 포매터·소품의 최소 스텁. 값 가공 규칙(dash·자릿수)은 desk 원본과 같은 뜻으로
#: 두되 여기서 검사하는 것은 **키가 값까지 도달하는가**이므로 표기는 단순화한다.
_STUBS = r"""
function esc(v){return String(v==null?'':v).replace(/[&<>"']/g,function(c){
  return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
function fmtNum(v){if(v==null||v==='')return '—';var n=Number(v);
  return isFinite(n)?String(n):'—';}
function fmtDec(v,d,o){o=o||{};if(v==null||v===''||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  var n=Number(v);return (o.signed&&n>0?'+':'')+n.toFixed(d==null?2:d);}
function fmtR(v,o){return fmtDec(v,2,o);}
function fmtRatio(v,d){return fmtDec(v,d==null?2:d);}
function fmtScore(v){return fmtDec(v,1);}
function fmtPct(v,o){o=o||{};if(v==null||!isFinite(Number(v)))return '—';
  return fmtDec(v,o.digits==null?2:o.digits,o)+'%';}
function fmtFracPct(v,o){o=o||{};if(v==null||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  return fmtPct(Number(v)*100,o);}
function fmtRate(v){return fmtFracPct(v,{digits:1});}
function fmtPrice(v){return v==null?'—':String(v);}
function fmtAgo(v){return v==null||v===''?'—':String(v);}
function nm(v){return v;}
function findWatch(){return null;}
function prettyToken(t){return String(t==null?'':t);}
function noteOnce(seen,text,style){if(!text||seen.indexOf(text)>=0)return '';
  seen.push(text);return '<p class="note"'+(style?' style="'+style+'"':'')+'>'+esc(text)+'</p>';}
function blankBlock(sec,title){
  var reason=(sec&&sec.blank_reason)||(sec&&sec.error)||'해당 데이터가 스냅샷에 없습니다.';
  return '<div class="blank"><div class="bh">'+esc(title||'데이터 없음')+
    (sec&&sec.health?' <span class="hbadge '+esc(sec.health)+'">'+esc(sec.health)+'</span>':'')+
    '</div><div class="br">'+esc(reason)+'</div></div>';}
function cardT(tier,title,asof,body){return '<div class="card">'+esc(title)+'|'+esc(asof)+'|'+body+'</div>';}
var RP_SLEEVE_KO={DAY:'단타',SWING:'스윙',CORE:'장투(코어)',CASH:'현금',UNKNOWN:'슬리브 미상'};
var _mkts={};
"""


def _render(tmp_path: Path, fns: list[str], case: str, *, extra: str = "") -> str:
    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — 데스크 위젯 런타임 검증 미실행")
    source = tmp_path / "w5b_case.js"
    source.write_text(
        _STUBS + extra + "".join(_fn(name) for name in fns) + "\n" + case,
        encoding="utf-8",
    )
    proc = subprocess.run(
        [node, str(source)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"위젯 런타임 실패:\n{proc.stderr}"
    return proc.stdout


def _case(call: str, payload: Any) -> str:
    return f"process.stdout.write({call}({json.dumps(payload, ensure_ascii=False)}));"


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
# ① 미장 후보 태그·등급 (/api/us/scan)
# --------------------------------------------------------------------------- #
def _us_scan_item(tmp_path: Path, *, votes: tuple, grade: CandidateGrade | None) -> dict:
    write_us_candidate_file(
        [UsCandidateInput(
            result=UsScoutResult(
                symbol="AAPL", context_score=89.0, intraday_score=50.0, swing_score=93.0,
                event_score=40.0, candidate_types=("SWING_TREND",),
                family_pctiles={"trend": 90.0}, votes=votes,
            ),
            capture_price=100.0, capture_volume=1000, bar_revision="rev",
            candidate_grade=grade,
        )],
        output_dir=tmp_path, trading_date="2026-09-04", scan_mode="CLOSE", data_quality=_OK,
    )
    return UsObserveReader(tmp_path).state(
        now=datetime(2026, 9, 5, 12, 0, tzinfo=UTC)
    )["items"][0]


def test_us_scan_payload_carries_the_tag_and_grade_keys_the_desk_reads(tmp_path) -> None:
    item = _us_scan_item(
        tmp_path,
        votes=({"engine": "US_MOMENTUM_12_1", "pctile": 93.4}, "COUNTER_TREND_LEADER"),
        grade=CandidateGrade(
            grade="B", axes_hit=("CANDIDATE_TYPES", "LEADERSHIP"),
            axes_missing=("SCREENER_HIT", "SUPPORT_CONFLUENCE"),
        ),
    )
    assert item["tags"] == ["COUNTER_TREND_LEADER"]
    grade = item["candidate_grade"]
    # US 는 KR(surface_export._candidate_grade_view)과 달리 status/blank_reason 이 없는 **원본**
    # CandidateGrade.to_dict 다. 위젯의 형상 어댑터(usGradeView)가 필요한 이유가 이 사실이다.
    assert set(grade) == {"grade", "axes_hit", "axes_missing", "basis", "measurement_contract"}
    assert "status" not in grade
    assert grade["basis"] == "UNMEASURED_PRIOR"


def test_us_scan_row_renders_tag_chips_and_grade_cell_in_node_vm(tmp_path) -> None:
    item = _us_scan_item(
        tmp_path,
        votes=({"engine": "US_MOMENTUM_12_1", "pctile": 93.4}, "COUNTER_TREND_LEADER"),
        grade=CandidateGrade(
            grade="B", axes_hit=("CANDIDATE_TYPES", "LEADERSHIP"),
            axes_missing=("SCREENER_HIT", "SUPPORT_CONFLUENCE"),
        ),
    )
    fns = ["w5bStrList", "usGradeView", "usScanTagCell", "usScanTagGradeCells",
           "candGradeSource", "candGradeTitle", "candGradeCell", "candGrade", "candGradeReason"]
    extra = (_var("W5B_GRADE_VOCAB") + _var("W5B_GRADE_BASES")
             + "var _CAND_GRADE_NO_JOIN={bySymbol:{}, ambiguous:{}};\n")
    html = _render(tmp_path, fns, _case("usScanTagGradeCells", item), extra=extra)
    assert "COUNTER_TREND_LEADER" in html
    assert ">B<" in html
    assert "적중 축 CANDIDATE_TYPES, LEADERSHIP" in html
    assert "못 잰 축 SCREENER_HIT, SUPPORT_CONFLUENCE" in html
    assert "UNMEASURED_PRIOR" in html and "가중 0" in html

    # 뮤테이션 — 등급 키를 갈아 끼우면 등급이 사라지고 **사유**가 남아야 한다(C 로 강등 금지).
    mutated = _renamed(item, (), "candidate_grade", "candidate_grade_v2")
    html2 = _render(tmp_path, fns, _case("usScanTagGradeCells", mutated), extra=extra)
    assert ">B<" not in html2 and "등급 없음" in html2
    # 태그 키도 마찬가지 — 발화 0 과 "축이 없다"를 구분해 말한다.
    mutated_tags = _renamed(item, (), "tags", "tag_list")
    html3 = _render(tmp_path, fns, _case("usScanTagGradeCells", mutated_tags), extra=extra)
    assert "COUNTER_TREND_LEADER" not in html3 and "태그 축 없음" in html3


def test_us_grade_view_refuses_out_of_vocabulary_values_instead_of_downgrading(tmp_path) -> None:
    """어휘 밖 등급·기준은 C 로 밀지 않고 BROKEN 사유로 남긴다(원칙 D — 못 잰 것 ≠ 나쁜 것)."""
    case = (
        "process.stdout.write(JSON.stringify(["
        "usGradeView({candidate_grade:{grade:'D', basis:'UNMEASURED_PRIOR'}}),"
        "usGradeView({candidate_grade:{grade:'A', basis:'BACKTESTED'}}),"
        "usGradeView({candidate_grade:null}),"
        "usGradeView({candidate_grade:{grade:'A', basis:'UNMEASURED_PRIOR',"
        " axes_hit:['LEADERSHIP', 7], axes_missing:['SCREENER_HIT']}})]));"
    )
    out = json.loads(_render(
        tmp_path, ["w5bStrList", "usGradeView"], case,
        extra=_var("W5B_GRADE_VOCAB") + _var("W5B_GRADE_BASES")))
    assert [v["status"] for v in out] == ["BROKEN", "BROKEN", "ABSENT", "PRESENT"]
    assert all(v["grade"] is None for v in out[:3])
    assert "계약 어휘 밖" in out[0]["blank_reason"] and "D" in out[0]["blank_reason"]
    assert "판정 기준이 계약 어휘 밖" in out[1]["blank_reason"]
    assert out[3]["axes_hit"] == ["LEADERSHIP"]  # 비문자열 축은 버린다(값 날조 0)


def test_us_scan_tables_carry_the_tag_and_grade_columns() -> None:
    """미장 스캔 표는 **하나**이고(시장 후보 화면 US 탭) 태그·등급 열 계약을 그대로 쓴다.

    W13 C2 이전에는 같은 표가 미장 전용 화면 카드(usScanCard)에 25행 사본으로 또 있었다 —
    두 자리가 각자 열을 바꾸면 같은 후보가 화면마다 다른 등급 설명을 달았다(인벤토리 §2)."""
    # W13 C3(clarify): 열 라벨은 계약 어휘(UNMEASURED_PRIOR)가 아니라 사람 문장이다 —
    # 화면에서 내부 식별자를 라벨로 쓰지 않는다(계약 검증은 w5bDirectionGradeMarket 이 소유).
    assert _HTML.count('<th class="l">태그</th><th class="l">등급 '
                       '<span class="note" style="margin:0">미측정 사전등급 · 가중 0</span></th>') == 1
    assert 'UNMEASURED_PRIOR · 가중 0</span></th>' not in _HTML
    rows = _fn("usScanRowsHtml")
    assert "usScanTagGradeCells(it)" in rows


# --------------------------------------------------------------------------- #
# ② 태그 edge (/api/tag_edge)
# --------------------------------------------------------------------------- #
def _tag_edge_payload(tmp_path: Path, **row_overrides: Any) -> dict:
    vdir = tmp_path / "verdict"
    vdir.mkdir(exist_ok=True)
    row = {
        "tag": "VOLUME_MONEY_SURGE_DETECTED", "family": "volume", "n_days": 8,
        "n_informative": 8, "treat_n": 53, "treat_hits": 28, "control_n": 425,
        "control_hits": 113, "edge": 0.2594, "odds_ratio_mh": 2.6,
        "p_value": 0.00012, "q_value": 0.0317, "significant": True,
        "all_days_zero_treatment": False,
    }
    row.update(row_overrides)
    write_json(vdir / "KR_edge_2026-09-04.json", {
        "label": "KR_tag_verdict_edge_suite",
        "generated_from": {"pairs": 478, "days": 8},
        "bars_provenance": {"source": "kr_daily_archive"},
        "tag_edges": {
            "label": "per-stock tag edge", "fdr_method": "bhy", "fdr_level": 0.1,
            "n_tags": 89, "n_tags_in_fdr_family": 57, "n_significant": 1,
            "git_shas": ["2dc05263"],
            "caveats": ["screening only — 유의는 검증된 edge 가 아니다"],
            "rows": [row],
        },
    })
    return ShadowReader(tmp_path / "log", vdir).tag_edge()


def test_tag_edge_payload_and_card_expose_edge_q_and_sample_days(tmp_path) -> None:
    payload = _tag_edge_payload(tmp_path)
    assert payload["data_status"] == "live"
    edges = payload["report"]["tag_edges"]
    assert {"fdr_method", "fdr_level", "n_tags", "n_tags_in_fdr_family", "n_significant",
            "caveats", "rows"} <= set(edges)
    assert {"tag", "family", "n_days", "n_informative", "treat_n", "treat_hits", "control_n",
            "control_hits", "edge", "odds_ratio_mh", "p_value", "q_value", "significant",
            "all_days_zero_treatment"} == set(edges["rows"][0])

    fns = ["w5bBadge", "w5bStrList", "w5bTagEdgeCard"]
    html = _render(tmp_path, fns, _case("w5bTagEdgeCard", payload))
    assert "VOLUME_MONEY_SURGE_DETECTED" in html
    assert "+25.94%" in html          # edge = 비율 차이(분수 → %)
    assert "2.60" in html             # 오즈비(MH)
    assert "0.0317" in html           # q
    assert ">8<" in html              # 관측일 / 발화일
    assert "28 / 53" in html and "113 / 425" in html
    assert "스크리닝 플래그" in html
    assert "screening only — 유의는 검증된 edge 가 아니다" in html
    assert "family 57" in html

    # 뮤테이션 — q 키를 갈아 끼우면 화면에서 q 값이 사라진다(다른 키로 주워 오지 않는다).
    mutated = _renamed(payload, ("report", "tag_edges", "rows", 0), "q_value", "qvalue")
    mutated_html = _render(tmp_path, fns, _case("w5bTagEdgeCard", mutated))
    assert "0.0317" not in mutated_html
    assert "VOLUME_MONEY_SURGE_DETECTED" in mutated_html  # 카드가 죽은 것이 아니라 q 만 사라진다


def test_tag_edge_card_flags_a_tag_that_never_fired_instead_of_calling_it_no_edge(tmp_path) -> None:
    payload = _tag_edge_payload(
        tmp_path, all_days_zero_treatment=True, significant=False, treat_n=0, treat_hits=0,
    )
    html = _render(tmp_path, ["w5bBadge", "w5bStrList", "w5bTagEdgeCard"],
                   _case("w5bTagEdgeCard", payload))
    assert "발화가 0" in html and "생산자를 점검" in html
    assert "스크리닝 플래그" not in html


def test_tag_edge_card_is_honestly_blank_on_the_live_offline_shape(tmp_path) -> None:
    """지금 실가동 형상 — EOD verdict 슬롯 산출 전(빈 표가 아니라 사유)."""
    payload = ShadowReader(tmp_path / "log", tmp_path / "verdict").tag_edge()
    assert payload["data_status"] == "offline" and payload["report"] is None
    html = _render(tmp_path, ["w5bBadge", "w5bStrList", "w5bTagEdgeCard"],
                   _case("w5bTagEdgeCard", payload))
    assert "태그 edge 없음" in html and "OFFLINE" in html
    assert payload["blank_reason"] in html or "EOD verdict" in html
    assert "<table" not in html


# --------------------------------------------------------------------------- #
# ③ 장마감 회고 (/api/eod_review)
# --------------------------------------------------------------------------- #
def _eod_review_payload(tmp_path: Path, **overrides: Any) -> dict:
    d = tmp_path / "eod_review"
    d.mkdir(exist_ok=True)
    doc = {
        "kst_date": "2026-09-04", "generated_at_utc": "2026-09-04T09:10:00+00:00",
        "model": "qwen2.5:14b", "trade_count": 3,
        "today_review": "오늘 3건 청산.\n돌파 셋업이 두 번 밀렸다.",
        "self_critique": "같은 레벨에서 두 번 진입한 것은 계획 위반이다.",
        "owner_asks": [{"area": "데이터", "what": "공매도 잔고 대체 소스",
                        "evidence": "9/4 KRX UNSUPPORTED", "severity": 0.7}],
        "caveats": "표본 3건 — 방향을 말하지 않는다.",
    }
    doc.update(overrides)
    write_json(d / "KR_eod_review_2026-09-04.json", doc)
    return EodReviewReader(d).state()


def test_eod_review_payload_and_card_carry_review_critique_and_owner_asks(tmp_path) -> None:
    payload = _eod_review_payload(tmp_path)
    assert payload["available"] is True and payload["data_status"] == "live"
    assert {"kst_date", "generated_at_utc", "model", "trade_count", "today_review",
            "self_critique", "owner_asks", "caveats", "blank_reason", "error",
            "source_file"} <= set(payload)
    assert set(payload["owner_asks"][0]) == {"area", "what", "evidence", "severity"}

    fns = ["w5bBadge", "w5bProse", "w5bEodReviewCard"]
    html = _render(tmp_path, fns, _case("w5bEodReviewCard", payload))
    assert "오늘 3건 청산." in html and "돌파 셋업이 두 번 밀렸다." in html
    assert "같은 레벨에서 두 번 진입한 것은 계획 위반이다." in html
    assert "공매도 잔고 대체 소스" in html and "0.70" in html
    assert "qwen2.5:14b" in html and "2026-09-04" in html
    assert "표본 3건 — 방향을 말하지 않는다." in html
    # 서술이 어떤 판정 축도 아니라는 사실을 카드가 직접 말한다.
    assert "표시·보고 전용" in html

    mutated = _renamed(payload, (), "self_critique", "critique")
    mutated_html = _render(tmp_path, fns, _case("w5bEodReviewCard", mutated))
    assert "계획 위반" not in mutated_html
    assert "오늘 3건 청산." in mutated_html  # 복기 축은 그대로 — 자가비판 키만 잃었다


def test_eod_review_card_keeps_the_producer_blank_reason_when_the_sample_is_short(tmp_path) -> None:
    payload = _eod_review_payload(tmp_path, today_review="", trade_count=0)
    assert payload["blank_reason"] and payload["available"] is True
    html = _render(tmp_path, ["w5bBadge", "w5bProse", "w5bEodReviewCard"],
                   _case("w5bEodReviewCard", payload))
    assert "청산 표본 부족" in html
    assert "회고 없음" not in html  # 표본 부족은 손상·부재가 아니다


def test_eod_review_card_is_honestly_blank_on_the_live_offline_shape(tmp_path) -> None:
    payload = EodReviewReader(tmp_path / "none").state()
    assert payload["available"] is False and payload["data_status"] == "offline"
    html = _render(tmp_path, ["w5bBadge", "w5bProse", "w5bEodReviewCard"],
                   _case("w5bEodReviewCard", payload))
    assert "회고 없음" in html and "OFFLINE" in html
    assert "EOD 배치 미실행" in html


# --------------------------------------------------------------------------- #
# ④ 개선 루프 (/api/improvement) + 코호트 (/api/cohort) live 형상
# --------------------------------------------------------------------------- #
def _improvement_payload(tmp_path: Path) -> dict:
    d = tmp_path / "improvement"
    d.mkdir(exist_ok=True)
    write_json(d / "KR_improvement_2026-09-04.json", {
        "label": "KR_improvement_2026-09-04", "generated_at_utc": "2026-09-04T10:00:00+00:00",
        "git_sha": "2dc05263", "forward_days": 21, "n_cohorts": 3,
        "cohort_dates": ["2026-08-05", "2026-08-19", "2026-09-02"],
        "n_configs_tested": 12, "significant_tags": ["VOLUME_MONEY_SURGE_DETECTED"],
        "promoted": [{"config_name": "rvol_gate_v2", "n_cohorts_cleared": 3,
                      "n_cohorts_evaluated": 3, "summary": "DSR 통과 · purged-PBO 0.08"}],
        "not_promoted": [{"config_name": "gap_follow_v1", "n_cohorts_cleared": 1,
                          "n_cohorts_evaluated": 3, "summary": "cohort 2 에서 무너짐"}],
        "insufficient_evidence": False, "selection_mode": "held_out",
        "f2_caveat_applies": False, "note": "가중은 켜지 않았다.",
    })
    return ImprovementReader(d).state()


def test_improvement_payload_and_card_say_promotion_is_evidence_not_weight(tmp_path) -> None:
    payload = _improvement_payload(tmp_path)
    assert payload["data_status"] == "live"
    latest = payload["latest"]
    assert {"label", "generated_at_utc", "git_sha", "forward_days", "n_cohorts",
            "n_configs_tested", "significant_tags", "promoted", "not_promoted",
            "insufficient_evidence", "selection_mode", "f2_caveat_applies",
            "note"} <= set(latest)
    assert set(latest["promoted"][0]) == {
        "config_name", "promoted", "n_cohorts_cleared", "n_cohorts_evaluated", "summary"}

    fns = ["w5bBadge", "w5bStrList", "w5bImprovementVerdictTable", "w5bImprovementCard"]
    html = _render(tmp_path, fns, _case("w5bImprovementCard", payload))
    assert "rvol_gate_v2" in html and "DSR 통과 · purged-PBO 0.08" in html
    assert "gap_follow_v1" in html and "cohort 2 에서 무너짐" in html
    assert "held_out" in html and "2dc05263" in html
    assert "가중이 켜졌다" in html and "가중 후보 증거" in html
    assert "판정 0건" in html  # 조회 전용 — 이 화면은 판정을 만들지 않는다

    mutated = _renamed(payload, ("latest", "promoted", 0), "config_name", "config")
    mutated_html = _render(tmp_path, fns, _case("w5bImprovementCard", mutated))
    assert "rvol_gate_v2" not in mutated_html
    assert "gap_follow_v1" in mutated_html  # 미통과 표는 그대로


def test_improvement_card_is_honestly_blank_on_the_live_offline_shape(tmp_path) -> None:
    payload = ImprovementReader(tmp_path / "none").state()
    assert payload["latest"] is None and payload["data_status"] == "offline"
    fns = ["w5bBadge", "w5bStrList", "w5bImprovementVerdictTable", "w5bImprovementCard"]
    html = _render(tmp_path, fns, _case("w5bImprovementCard", payload))
    assert "promotion 기록 없음" in html and "OFFLINE" in html
    # 사유는 "무엇이 없고 언제 생기는가"를 사용자 말로 한다(원장 경로·슬롯 이름 노출 0 — W13 §4).
    assert "장 마감 뒤 개선 산출이 아직 돌지 않았습니다" in html
    assert "data/learning" not in html
    assert "<table" not in html


def test_cohort_live_offline_shape_still_reaches_the_existing_card_as_a_reason(tmp_path) -> None:
    """/api/cohort 는 이미 소비자(pfCohortCard)가 있다 — live(offline) 형상이 빈 표가 아니라
    사유로 렌더되는지를 잠근다. 축 6개가 모두 비어도 카드가 사라지지 않아야 한다."""
    payload = CohortReader(tmp_path / "none").state()
    assert payload["available"] is False and payload["data_status"] == "offline"
    assert set(payload["axes"]) == {
        "setup", "grade", "situation", "regime_side", "llm_arm", "llm_lineage"}
    html = _render(tmp_path, ["pfCohortCard"], _case("pfCohortCard", payload),
                   extra="var PF_AXIS_KO={setup:'셋업'};\n")
    assert "코호트 데이터 없음" in html
    assert payload["blank_reason"] in html
    assert "<table" not in html


# --------------------------------------------------------------------------- #
# ⑤ 미장 등급 forward 정산 · 시드축 성과
# --------------------------------------------------------------------------- #
def _grade_forward_payload(tmp_path: Path) -> dict:
    learning = tmp_path / "us_learning"
    learning.mkdir(exist_ok=True)
    contract = GradeMeasurementContract()
    horizon = GradeHorizon(
        horizon_days=21, is_primary=True, status=VERDICT_MEASURED, exit_date="20260903",
        rank_ic={_BASIS: 0.1123},
        cohorts=(
            GradeCohort(grade="A", basis=_BASIS, n=9, listed=9, mean_return=0.0412,
                        median_return=0.031, hit_rate=0.66, dropped={}),
            GradeCohort(grade="C", basis=_BASIS, n=40, listed=40, mean_return=-0.0088,
                        median_return=-0.004, hit_rate=0.45, dropped={}),
        ),
        tag_contrasts=(
            TagContrast(tag="COUNTER_TREND_LEADER", basis=_BASIS,
                        control=CONTROL_SAME_SCAN_PEERS, tagged_n=6, tagged_listed=6,
                        tagged_mean=0.0521, tagged_median=0.04, peer_n=43, peer_mean=0.0033,
                        peer_median=0.001, relative_mean=0.0488, relative_median=0.039),
        ),
    )
    report = GradeForwardReport(
        market="US", generated_at_utc="2026-09-04T21:43:01+00:00",
        price_source="us_daily_bulk", price_basis_counts={"raw": 49},
        calendar_last_date="20260903", contract=contract,
        verdict=GradeVerdict(
            status=VERDICT_MEASURED, conclusion="POSITIVE",
            reason="월 독립관측 12/12 · |t| 2.4", metric=contract.metric, basis=_BASIS,
            horizon_days=21, required_observations=12, min_abs_t=2.0,
            observed_months=("2026-08", "2026-09"),
            monthly_rank_ic=(("2026-08", 0.09), ("2026-09", 0.13)),
            mean_rank_ic=0.11, t_stat=2.4,
        ),
        evaluations=(ScanEvaluation(
            market="US", scan_mode="CLOSE", trading_date="2026-08-05",
            decision_at_utc="2026-08-05T20:30:00+00:00", source_file="US_CLOSE_2026-08-05.json",
            contract=contract, entry_date="20260806", entry_open_date="20260806",
            candidate_count=52, graded_count=49, grade_counts={"A": 9, "B": 0, "C": 40},
            tag_counts={"COUNTER_TREND_LEADER": 6}, horizons=(horizon,),
        ),),
    )
    save_grade_forward_report(report, learning_dir=learning)
    return CandidateGradeForwardReader(learning).state()


def test_us_grade_forward_payload_and_card_show_the_frozen_contract_and_verdict(tmp_path) -> None:
    payload = _grade_forward_payload(tmp_path)
    assert payload["available"] is True
    assert {"contract", "verdict", "aggregate", "scans", "caveats", "control",
            "price_source", "calendar_last_date", "market"} <= set(payload)
    assert payload["aggregate"]["grades"][0]["grade"] == "A"

    fns = ["w5bBadge", "w5bStrList", "w5bCaveatNotes", "w5bUsGradeForwardCard"]
    html = _render(tmp_path, fns, _case("w5bUsGradeForwardCard", payload))
    assert "rank_ic_spearman" in html and "NEXT_OPEN_TO_CLOSE" in html
    assert "MEASURED" in html and "POSITIVE" in html
    assert "2 / 12" in html          # 월 독립관측 / 계약 요구
    assert "0.1100" in html and "2.40" in html
    assert "+4.12%" in html and "-0.88%" in html      # 등급 A / C pooled 평균
    assert "COUNTER_TREND_LEADER" in html and "+4.88%" in html  # 역행 리더 상대수익
    assert "US_CLOSE_2026-08-05" not in html  # 최근 스캔 표는 거래일 축으로만 읽는다
    assert "9 / 0 / 40" in html
    assert "SAME_SCAN_NON_TAGGED_PEERS" in html
    assert "미측정 사전등급" in html and "가중은 0" in html

    mutated = _renamed(payload, ("verdict",), "t_stat", "tstat")
    mutated_html = _render(tmp_path, fns, _case("w5bUsGradeForwardCard", mutated))
    assert "2.40" not in mutated_html
    assert "0.1100" in mutated_html  # 평균 rank-IC 는 그대로 — t 키만 잃었다


def test_us_grade_forward_card_is_honestly_blank_and_keeps_caveats(tmp_path) -> None:
    """실가동 형상 — US 원장이 아직 없다. 사유 + 생산자 caveats 를 함께 남긴다."""
    payload = CandidateGradeForwardReader(tmp_path / "none").state()
    assert payload["available"] is False and payload["caveats"]
    html = _render(tmp_path, ["w5bBadge", "w5bStrList", "w5bCaveatNotes", "w5bUsGradeForwardCard"],
                   _case("w5bUsGradeForwardCard", payload))
    assert "등급 정산 없음" in html
    assert "분석 워커의 정산 슬롯" in html
    assert "독립 표본 수가 아니며" in html   # pooling caveat 를 접지 않는다
    assert "<table" not in html


def _us_perf_payload(tmp_path: Path) -> dict:
    return UsShadowPerfReader(tmp_path / "ledger", tmp_path / "state").state()


def test_us_strategy_axis_payload_and_card_are_honest_about_zero_sample(tmp_path) -> None:
    payload = _us_perf_payload(tmp_path)
    bs = payload["by_strategy"]
    assert {"market", "attribution_basis", "attribution_note", "coverage",
            "decision_contract", "rows"} <= set(bs)
    assert bs["rows"], "등록 시드 행은 표본 0 이어도 자리를 지켜야 한다"
    assert {"strategy_id", "sleeve", "registered", "status", "n_closed", "win_rate",
            "avg_net_r", "profit_factor", "max_drawdown_r",
            "observation_months"} <= set(bs["rows"][0])

    fns = ["w5bBadge", "w5bUsStrategyPerfCard"]
    html = _render(tmp_path, fns, _case("w5bUsStrategyPerfCard", payload))
    assert "INSUFFICIENT_SAMPLE" in html
    assert bs["rows"][0]["strategy_id"] in html
    assert "ENTRY_FROZEN_STRATEGY_ID" in html
    assert "min_closed_per_strategy" not in html  # 값만 싣고 키 이름을 화면에 뱉지 않는다
    assert "30" in html and "3" in html           # 사전 등록 계약 임계(값 그대로)
    assert bs["decision_contract"]["cross_axis_note"] in html

    # 뮤테이션 — 행 하나의 status 키를 갈아 끼우면 그 행의 배지만 사라진다(다른 키로 주워 오지
    # 않는다). 나머지 행은 그대로라 배지 수가 정확히 1 줄어드는 것이 증거다.
    mutated = _renamed(payload, ("by_strategy", "rows", 0), "status", "state")
    mutated_html = _render(tmp_path, fns, _case("w5bUsStrategyPerfCard", mutated))
    assert mutated_html.count("INSUFFICIENT_SAMPLE") == html.count("INSUFFICIENT_SAMPLE") - 2
    assert "UNKNOWN" in mutated_html


def test_us_strategy_axis_card_renders_measured_numbers_right_aligned(tmp_path) -> None:
    """같은 계약 형상에 값만 채워 수치 경로를 태운다(키는 판독기 산출 그대로)."""
    payload = _us_perf_payload(tmp_path)
    row = payload["by_strategy"]["rows"][0]
    row.update({"status": "MEASURED", "n_closed": 41, "win_rate": 0.5366,
                "avg_net_r": 0.28, "profit_factor": 1.412, "max_drawdown_r": -3.7,
                "observation_months": 4})
    html = _render(tmp_path, ["w5bBadge", "w5bUsStrategyPerfCard"],
                   _case("w5bUsStrategyPerfCard", payload))
    assert '<td class="num">41</td>' in html
    assert '<td class="num">53.7%</td>' in html
    assert '<td class="num">0.28</td>' in html
    assert '<td class="num">1.412</td>' in html
    assert '<td class="num">-3.70</td>' in html


def test_us_strategy_axis_card_is_honestly_blank_without_the_axis(tmp_path) -> None:
    html = _render(tmp_path, ["w5bBadge", "w5bUsStrategyPerfCard"],
                   _case("w5bUsStrategyPerfCard",
                         {"available": False, "status": "offline",
                          "blank_reason": "미장 shadow 원장 없음"}))
    assert "시드축 집계 없음" in html and "OFFLINE" in html
    assert "<table" not in html


# --------------------------------------------------------------------------- #
# ⑥ 종목 방향 등급 2팔 정산 (/api/direction_grade · KR+US)
#     판정별 표시 계약을 잠근다: UNDETECTABLE = 진행도만(수치 0) · PASS/FAIL = 두 팔 실측치 +
#     꼬리 + 규모별 IC + 비용 모델. 확률 어휘는 어느 경우에도 나오지 않는다(산출 자체가 없다).
# --------------------------------------------------------------------------- #
_DG_FNS = ["w5bBadge", "w5bKeyVals", "w5bDirectionGradePending", "w5bDirectionGradeMarket",
           "w5bDirectionGradeCard"]


def _dg_settlement(index: int, date: str, ic: float, net: float) -> dg.ObservationSettlement:
    """정산 1행(커널 dataclass 그대로 — 손으로 쓴 JSON 이 아니다)."""
    return dg.ObservationSettlement(
        observation_date=date,
        status=dg.STATUS_MEASURED,
        membership_basis=dg.MEMBERSHIP_BACKFILLED,
        entry_open_date=date, exit_date=date,
        measured_n=800, listed_n=820,
        rank_ic=ic,
        rank_ic_by_size={label: ic + 0.001 * position
                         for position, label in enumerate(dg.SIZE_LABELS)},
        grade_mean_return={label: 0.001 * position
                           for position, label in enumerate(dg.GRADE_LABELS)},
        top_bucket_gross=net + 0.012,
        top_bucket_net=net + 0.006,
        universe_equal_weight=0.010,
        net_excess=net,
        turnover_fraction=0.65 + 0.001 * index,
    )


def _dg_kr_report(learning_dir: Path, *, months: int) -> None:
    """KR 리포트를 **생산자 커널**(팔 축적·종합 판정)로 만들어 실제 경로에 쓴다."""
    # 앞 3개월을 연속 손실로 두어 **최대 낙폭 ≠ 최악 관측**이 되게 한다(두 꼬리 값이 같은 숫자면
    # 뮤테이션 테스트가 어느 키를 읽는지 구분하지 못한다).
    settlements = [
        _dg_settlement(i, f"2026{(i % 12) + 1:02d}{28 - (i % 3)}",
                       0.012 * (-1 if i % 2 else 1) + 0.004,
                       -0.050 if i < 3 else -0.030 * (-1 if i % 2 else 1) - 0.004)
        for i in range(months)
    ]
    pending = dg.ObservationSettlement(
        observation_date="20260831", status=dg.STATUS_PENDING,
        membership_basis=dg.MEMBERSHIP_BACKFILLED,
        pending_reason="horizon_not_arrived: +21거래일 미도래",
    )
    arms = (
        dg.rank_ic_arm(settlements, contract=kr_grade.CONTRACT),
        dg.net_excess_arm(settlements, contract=kr_grade.CONTRACT,
                       cost_detail={"round_trip_cost_pct": kr_grade.CONTRACT.round_trip_cost_pct}),
    )
    report = kr_grade.StockDirectionGradeReport(
        generated_at_utc="2026-09-06T00:00:00+00:00", market="KR",
        contract=kr_grade.CONTRACT, settlements=(*settlements, pending), arms=arms,
        verdict=dg.grade_verdict(arms, settlements=(*settlements, pending),
                              contract=kr_grade.CONTRACT),
        ledger_rows=months + 1,
    )
    write_json(stock_direction_grade_report_path(learning_dir), report.to_dict())


def _dg_us_report(us_learning_dir: Path, *, months: int) -> None:
    """US 리포트(같은 커널·같은 계약 뼈대, 비용만 요율 모델)."""
    settlements = [
        _dg_settlement(i, f"2025{(i % 12) + 1:02d}{27 - (i % 2)}",
                       0.008 * (-1 if i % 2 else 1) + 0.002,
                       -0.020 * (-1 if i % 2 else 1) - 0.003)
        for i in range(months)
    ]
    cost_detail = dict(us_grade.CONTRACT.cost_terms())
    cost_detail["mean_realized_round_trip_cost_pct"] = 0.602648
    arms = (
        dg.rank_ic_arm(settlements, contract=us_grade.CONTRACT),
        dg.net_excess_arm(settlements, contract=us_grade.CONTRACT, cost_detail=cost_detail),
    )
    report = us_grade.UsStockDirectionGradeReport(
        generated_at_utc="2026-09-06T00:00:00+00:00", market="US",
        contract=us_grade.CONTRACT, settlements=tuple(settlements), arms=arms,
        verdict=dg.grade_verdict(arms, settlements=settlements, contract=us_grade.CONTRACT),
        ledger_rows=months,
    )
    write_json(us_stock_direction_grade_report_path(us_learning_dir), report.to_dict())


def _dg_payload(tmp_path: Path, *, kr_months: int, us_months: int) -> dict:
    learning = tmp_path / "learning"
    us_learning = tmp_path / "us_learning"
    _dg_kr_report(learning, months=kr_months)
    _dg_us_report(us_learning, months=us_months)
    return DirectionGradeReader(learning, us_learning).state()


def test_direction_grade_payload_and_card_show_the_verdict_arms_tail_and_size_ic(tmp_path) -> None:
    """PASS/FAIL 구간 — 두 팔 실측치·꼬리·규모별 IC·비용 모델이 화면 문자열까지 간다."""
    payload = _dg_payload(tmp_path, kr_months=24, us_months=30)
    kr = payload["markets"][0]
    us = payload["markets"][1]
    assert kr["market"] == "KR" and us["market"] == "US"
    assert kr["verdict"]["status"] == "FAIL" and kr["undetectable"] is False
    assert {"rank_ic", "net_excess", "tail", "rank_ic_by_size", "cost_model",
            "net_excess_basis", "backfilled_observations"} <= set(kr)
    assert [row["bucket"] for row in kr["rank_ic_by_size"]] == list(dg.SIZE_LABELS)
    assert kr["cost_model"] == {"round_trip_cost_pct": kr_grade.CONTRACT.round_trip_cost_pct}
    assert "commission_rate_pct" in us["cost_model"]     # 시장별 비용 축이 그대로 실린다
    assert kr["weight"] == 0.0 and us["weight"] == 0.0

    html = _render(tmp_path, _DG_FNS, _case("w5bDirectionGradeCard", payload))
    assert "FAIL" in html and "24 / 24" in html
    assert f"{kr['rank_ic']['mean']:+.4f}" in html                    # 팔 ① 평균 IC
    assert f"{kr['rank_ic']['t_newey_west']:+.2f}" in html            # 팔 ① NW t
    assert f"{kr['net_excess']['mean'] * 100:+.2f}%" in html          # 팔 ② 월 평균 초과
    assert f"{kr['tail']['net_max_drawdown_pct']:.1f}%" in html       # 꼬리 MDD
    assert f"{kr['tail']['net_worst_observation_pct']:.1f}%" in html  # 최악 관측
    assert f"{kr['tail']['net_skew']:+.2f}" in html                   # 왜도
    assert "최대 연속 손실" in html
    assert "S5" in html and f"{kr['rank_ic_by_size'][4]['mean']:+.4f}" in html
    assert "round_trip_cost_pct" in html and "commission_rate_pct" in html
    assert "BACKFILLED_SNAPSHOT" in html and "생존편향" in html
    assert "가중은 0" in html
    assert "확률" in html and "상승 확률을 내지 않습니다" in html
    assert "미도래 20260831" in html
    # 확률 어휘·0~1 예보는 카드 어디에도 없다(있으면 이 축의 계약이 깨진 것이다).
    assert "오를 확률" not in html and "상승확률" not in html


def test_direction_grade_card_reads_the_tail_keys_not_a_fallback(tmp_path) -> None:
    """뮤테이션: 꼬리 키 이름을 바꾸면 그 수가 화면에서 사라진다(다른 키에서 줍지 않는다)."""
    payload = _dg_payload(tmp_path, kr_months=24, us_months=30)
    mdd = payload["markets"][0]["tail"]["net_max_drawdown_pct"]
    mutated = _renamed(payload["markets"][0], ("tail",),
                       "net_max_drawdown_pct", "net_max_drawdown_pct_v2")
    payload["markets"][0] = mutated
    html = _render(tmp_path, _DG_FNS, _case("w5bDirectionGradeCard", payload))
    assert f"{mdd:.1f}%" not in html
    assert "최대 낙폭" in html                       # 행은 남고 값만 사라진다(조용한 폴백 0)


def test_direction_grade_card_shows_progress_only_when_undetectable(tmp_path) -> None:
    """표본 미달 — 진행도·계약·소급 표본만. 부분 표본의 IC·수익 수치는 payload 에도 없다."""
    payload = _dg_payload(tmp_path, kr_months=6, us_months=30)
    kr = payload["markets"][0]
    assert kr["verdict"]["status"] == "UNDETECTABLE_AT_THIS_N" and kr["undetectable"] is True
    assert not {"rank_ic", "net_excess", "tail", "rank_ic_by_size", "cost_model"} & set(kr)
    assert kr["measured_observations"] == 6 and kr["backfilled_observations"] == 6

    html = _render(tmp_path, _DG_FNS,
                   _case("w5bDirectionGradeCard", {**payload, "markets": [kr]}))
    assert "UNDETECTABLE_AT_THIS_N" in html and "6 / 24" in html
    assert "어느 방향도 판정하지 않는다" in html
    assert "팔 ①" not in html and "규모 버킷별" not in html
    assert "<table" not in html                     # 수치 표를 만들지 않는다
    assert "BACKFILLED_SNAPSHOT" in html            # 생존편향은 판정과 무관하게 남는다


def test_direction_grade_card_is_honestly_blank_before_the_first_worker_run(tmp_path) -> None:
    payload = DirectionGradeReader(tmp_path / "none", tmp_path / "us_none").state()
    assert [m["available"] for m in payload["markets"]] == [False, False]
    html = _render(tmp_path, _DG_FNS, _case("w5bDirectionGradeCard", payload))
    assert "KR 정산 없음" in html and "US 정산 없음" in html
    assert "워커 슬롯 첫 실행 전" in html
    assert "<table" not in html


def test_direction_grade_card_separates_corrupt_from_missing(tmp_path) -> None:
    """손상 파일을 '아직 안 만들어졌다'로 강등하지 않는다(다른 사실 = 다른 사유)."""
    learning = tmp_path / "learning"
    learning.mkdir()
    stock_direction_grade_report_path(learning).write_text("{oops", encoding="utf-8")
    payload = DirectionGradeReader(learning, tmp_path / "us_none").state("KR")
    assert payload["markets"][0]["available"] is False
    html = _render(tmp_path, _DG_FNS, _case("w5bDirectionGradeCard", payload))
    assert "손상 또는 다른 schema" in html
    assert "워커 슬롯 첫 실행 전" not in html


# --------------------------------------------------------------------------- #
# 배선 — 위젯이 실제 화면 조립에 걸려 있는가(§3-O①: 소비자까지가 완결)
# --------------------------------------------------------------------------- #
def test_widgets_are_wired_into_the_screens_that_own_them() -> None:
    """W13 C2 정정: 구 'us' 전용 화면이 폐기되면서 소유 화면이 바뀌었다.

    W13 C3 재배치: 포트폴리오 안에서도 **그룹이 소유자**다.

    · 복기 3장(회고·개선 + 코호트·스캐너 판정) = 포트폴리오 '복기' 그룹(pfReviewGroup)
    · 방향 등급 **카드 1장 = 지도>학습(renderLearn) 한 곳**이고, 포트폴리오 '학습' 그룹은 한 줄
      요약 + 링크만 갖는다(w5bDirectionGradeSummary — 구 코드는 같은 카드가 두 화면에 2벌이었다)
    · 미장 측정 2장(등급 forward·시드 성과) = 포트폴리오 **미장 탭**
    · 태그 edge 1장 = 시장 후보 화면의 **검색식·태그** 서브 화면(태그 발화의 원인과 사후 edge 를
      한 화면에서 나란히 읽는 자리). 카드가 두 화면에 동시에 있으면 같은 판정이 2벌이 된다.
    """
    portfolio = _fn("renderPortfolio")
    assert "w5bDirectionGradeSummary()" in portfolio
    assert "w5bUsMeasurementCards()" in portfolio
    assert "w5bTagEdgeCards()" in _fn("renderScreener")
    summary = _fn("w5bDirectionGradeSummary")
    review = _fn("pfReviewGroup")
    for call in ("w5bEodReviewCard(", "w5bImprovementCard("):
        assert call in review and call not in summary, "복기 축이 두 그룹에 2벌로 남았다"
    assert "w5bTagEdgeCard(" not in summary, "태그 edge 가 두 화면에 2벌로 남았다"
    assert "w5bTagEdgeCard(" in _fn("w5bTagEdgeCards")


def test_direction_grade_card_has_exactly_one_call_site() -> None:
    """뮤테이션 락: 카드 함수가 두 자리에서 불리면 red.

    측정 축의 소유자는 지도>학습 한 곳이다. 같은 판정이 두 화면에 서면 사용자는 두 번 읽고,
    한쪽만 갱신되는 순간 어느 쪽이 최신인지도 갈린다(W13 잔여로 등재됐던 실제 결함).
    """
    calls = [line for line in _HTML.splitlines()
             if "w5bDirectionGradeCard(" in line and "function w5bDirectionGradeCard(" not in line]
    assert len(calls) == 1, f"방향 등급 카드 호출부가 {len(calls)} 곳이다: {calls}"
    assert "w5bDirectionGradeCard(_W5B?_W5B.directionGrade:null)" in _fn("renderLearn")


def test_portfolio_learn_group_summarises_the_grade_and_links_to_the_owner(tmp_path) -> None:
    """요약 한 줄 = 등급 계약(revision)·판정 상태·관측 n + 소유 화면 링크. 카드 본문은 없다."""
    payload = _dg_payload(tmp_path, kr_months=24, us_months=30)
    html = _render(
        tmp_path, ["w5bBadge", "w5bDirectionGradeSummary"],
        "process.stdout.write(w5bDirectionGradeSummary());",
        extra="var _W5B={directionGrade:" + json.dumps(payload, ensure_ascii=False)
              + "};\nvar _w5bBusy=false;\nfunction w5bLoadMeasurement(){}\n",
    )
    market = payload["markets"][0]
    assert market["revision"] in html
    assert str(market["verdict"]["status"]) in html
    assert str(market["verdict"]["observed_observations"]) in html
    assert "nav('learn')" in html
    # 카드 본문(동결 계약 표·두 팔 실측치)은 여기 없다 — 요약은 요약이다.
    assert "동결 계약" not in html and "<dl" not in html
    measure = _fn("w5bUsMeasurementCards")
    assert "w5bUsGradeForwardCard(" in measure and "w5bUsStrategyPerfCard(_US_PERF)" in measure
    loader = _fn("w5bLoadMeasurement")
    for route in ("/api/tag_edge", "/api/eod_review", "/api/improvement",
                  "/api/us/candidate_grade_forward", "/api/direction_grade"):
        assert route in loader


def test_widgets_stay_read_only() -> None:
    """조회 전용 — 이 블록은 POST·주문·요청 마커를 만들지 않는다."""
    block = _HTML[_HTML.index("═══ 측정·학습 축 위젯 (DK-18 W5-b)"):
                  _HTML.index("═══ 커맨드 팔레트 + 최근 본 종목 원장 (DK-4)")]
    for forbidden in ("method:'POST'", 'method:"POST"', "/api/improvement/decision",
                      "watchAdd(", "orderSubmit", "fetch('/api/order"):
        assert forbidden not in block
