"""W13 C2 — 자동매매 화면(8블록)·시장 탭 흡수·섹션 폴링의 렌더 락.

두 층을 함께 잠근다(하나만 있으면 거짓 통과다):

1. **계약** — 화면이 읽는 키가 *실제 서버 조립기*(``dashboard/auto_desk_reader.py``) 산출물에
   있는가. payload 를 손으로 쓰지 않고 판독기를 직접 돌려 만든다.
2. **런타임 렌더** — 그 payload 로 ``desk.html`` 의 블록 렌더러를 node 에서 실제 실행해 값이
   화면 문자열까지 도달하는가. 순서·건수·사유를 문자열이 아니라 **실행 결과**로 본다.

잠그는 사실(인벤토리 §2·§3 이 짚은 결함의 재발 방지):
  · 블록 **순서의 SSOT 는 서버**(``payload.block_order``)다 — 화면이 순서를 적어 두면 서버가
    블록을 더할 때 그것만 조용히 빠진다. 뮤테이션(순서 뒤집기)으로 실효를 증명한다.
  · 0 건 블록은 **사라지지 않고** 서버 blank_reason 을 문다(구 결함: 관찰 시나리오 0 → 카드 소멸).
  · lane 스트립은 서버 lanes 배열의 건수를 그대로 그리고 클릭 필터가 표를 실제로 좁힌다.
  · 자동매매 US 탭은 KR 과 **같은 8블록**이다 — 구 US 탭의 스캔·관심·목표·성과 4장(다른 화면과
    3중 표시)은 폐기됐다.
  · 구 미장 전용 화면(``renderUs``)은 없고 그 카드는 브리핑·포트폴리오 US 탭이 갖는다.
"""
from __future__ import annotations

import json
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

import pytest

from stockbot.surface.dashboard.auto_desk_reader import BLOCK_ORDER, AutoDeskReader

_HTML = (
    Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
).read_text(encoding="utf-8")


def _fn(name: str) -> str:
    """desk.html 인라인 JS 의 최상위 ``function <name>(`` 한 개 본문(다음 최상위 함수 직전까지)."""
    start = _HTML.index(f"\nfunction {name}(")
    return _HTML[start : _HTML.index("\nfunction ", start + 1)] + "\n"


def _var(name: str) -> str:
    """``var <name>=...`` 선언 한 덩어리(다음 최상위 ``function`` 직전까지) — 원본 줄을 그대로 실행한다."""
    start = _HTML.index(f"\nvar {name}=")
    return _HTML[start + 1 : _HTML.index("\nfunction ", start)] + "\n"


#: 블록 렌더러가 쓰는 공용 포매터·소품. 여기서 검사하는 것은 **키가 값까지 도달하는가**이므로
#: 표기는 단순화하되 dash 규약(없으면 0 이 아니라 —)은 원본과 같은 뜻으로 둔다.
_STUBS = r"""
function esc(v){return String(v==null?'':v).replace(/[&<>"']/g,function(c){
  return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
function fmtNum(v){if(v==null||v==='')return '—';var n=Number(v);return isFinite(n)?String(n):'—';}
function fmtDec(v,d,o){o=o||{};if(v==null||v===''||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  var n=Number(v);return (o.signed&&n>0?'+':'')+n.toFixed(d==null?2:d);}
function fmtPct(v,o){o=o||{};if(v==null||!isFinite(Number(v)))return '—';
  return fmtDec(v,o.digits==null?2:o.digits,o)+'%';}
function fmtFracPct(v,o){o=o||{};if(v==null||!isFinite(Number(v)))return (o.dash!=null?o.dash:'—');
  return fmtPct(Number(v)*100,o);}
function fmtRate(v){return fmtFracPct(v,{digits:1});}
function fmtR(v,o){return fmtDec(v,2,o);}
function fmtRatio(v,d){return fmtDec(v,d==null?2:d);}
function fmtPx(v){return v==null?'—':String(v);}
function fmtPrice(v){return v==null?'—':String(v);}
function fmtKstStamp(v){return String(v==null?'':v);}
function usdText(v){return v==null?'—':'$'+String(v);}
function clsOf(v){return v==null?'flat':(Number(v)>0?'up':(Number(v)<0?'down':'flat'));}
function nm(v){return v;}
function prettyToken(t){return String(t==null?'':t).replace(/_/g,' ');}
function scenarioLeadershipCell(){return '—';}
function autoToggleHtml(){return '<button id="botToggle">자동매매 ON</button>';}
function blankBlock(sec,title){
  var reason=(sec&&sec.blank_reason)||(sec&&sec.error)||'해당 데이터가 스냅샷에 없습니다.';
  return '<div class="blank"><div class="bh">'+esc(title||'데이터 없음')+'</div>'+
    '<div class="br">'+esc(reason)+'</div></div>';}
function cardT(tier,title,asof,body){
  return '<div class="card" data-title="'+esc(title)+'">'+body+'</div>';}
function emptyCard(title,reason,asOf){
  var sec=(reason&&typeof reason==='object')?reason:{blank_reason:String(reason==null?'':reason)};
  var line=String(sec.blank_reason||sec.error||'').trim();
  if(!line) line='사유 미각인';
  return '<details class="card card-empty" data-title="'+esc(title)+'">'+
    '<summary><span class="t">'+esc(title)+'</span><span class="why">'+esc(line)+'</span></summary>'+
    blankBlock({blank_reason:line},title)+'</details>';}
"""

#: 블록 이름 -> 화면 제목(desk.html ``AUTO_BLOCK_TITLE``). 제목을 손으로 베끼면 화면이 제목을
#: 바꿔도 순서 테스트가 옛 이름으로 통과하므로 원문에서 읽는다.
AUTO_TITLES: dict[str, str] = dict(
    re.findall(r"^\s*([a-z_]+):'([^']+)'", _var("AUTO_BLOCK_TITLE"), re.M)
)


_AUTO_FNS = (
    # 모바일 재배치·접힘 SSOT(화면 공용) — 스텁으로 베끼면 desk 원문이 바뀌어도 옛 규칙으로
    # 통과하므로 원본을 그대로 실행한다.
    "isNarrowDesk", "mobileStack", "mobileFoldOpen", "mobileFoldRemember", "mobileFold",
    # 손익 계산·표기(owner 2026-09-08 "얼마 수익중인지 안나와")
    "autoFinite", "autoPnlOf", "autoPnlCell", "autoMoneySummary", "autoMoneyText",
    "autoMoneyStripHtml", "mobileFoldAutoBlock",
    "obsReasonKo", "autoBlockCard", "autoMoney", "autoPx", "autoStamp", "autoClock",
    # 수량 상한 스탬프(참여율 clip) — '왜 못 샀나'·보유 행이 함께 쓰는 부품이라 스텁이 아니라
    # 원본을 실행한다(스텁으로 베끼면 desk 원문이 바뀌어도 테스트가 옛 문장으로 통과한다).
    "euroRo", "sizeCapKo", "sizeCapMetaOf", "sizeCapText",
    "autoStatusBody", "autoTimelineBody", "autoLaneStrip", "autoPipeRow", "autoPipeTable",
    "autoPipelineBody", "autoWatchingBody", "autoPosRow", "autoPositionsBody",
    "autoWhyNotBody", "autoSleeveBody", "autoSleeveRevisionNote", "autoCoreAlertsHtml",
    "autoCoreBody",
    "autoBlockHtml", "autoBlocksHtml",
)


#: 폰 폭 판정과 접힘 원장의 런타임 환경. ``isNarrowDesk`` 는 ``window.matchMedia`` 를,
#: ``mobileFold*`` 는 ``localStorage`` 를 읽는다 — node 에는 둘 다 없어서 기본값이 데스크톱이므로
#: 폭을 **명시적으로** 준다. CSS 미디어쿼리와 같은 820px 인지는
#: ``test_mobile_breakpoint_matches_the_css_media_query`` 가 따로 잠근다.
def _mobile_env(narrow: bool) -> str:
    flag = "true" if narrow else "false"
    return (
        f"var __narrow={flag};\n"
        "global.window={matchMedia:function(){return {matches:__narrow};}};\n"
        "var __ls={};\n"
        "global.localStorage={getItem:function(k){"
        "return Object.prototype.hasOwnProperty.call(__ls,k)?__ls[k]:null;},"
        "setItem:function(k,v){__ls[k]=String(v);}};\n"
    )


def _auto_js(case: str, narrow: bool = False, mutate: str = "") -> str:
    return (
        _mobile_env(narrow)
        + _STUBS
        # 표기 SSOT 는 스텁을 만들지 않고 원문을 실행한다(부호·단위·색 관례가 어긋나면 red).
        + _fn("fmtSignedWon")
        + _fn("usPct")
        + _fn("stripCell")
        + "var _autoLane=null;\n"
        + _var("MOBILE_BREAKPOINT")
        + _var("MOBILE_BLOCK_ORDER")
        + _var("MOBILE_FOLD_KEY")
        + _var("AUTO_BLOCK_TITLE")
        + _var("AUTO_MOBILE_FOLD")
        + _var("OBS_REASON_KO")
        + _var("SIZE_CAP_KO")
        + _var("ADV_BASIS_KO")
        + "".join(_fn(name) for name in _AUTO_FNS)
        + mutate
        + case
    )


def _node_run(tmp_path: Path, name: str, source: str) -> str:
    node = shutil.which("node")
    if node is None:
        pytest.skip(f"node 부재 — {name} 런타임 검증 미실행")
    path = tmp_path / f"{name}.js"
    path.write_text(source, encoding="utf-8")
    proc = subprocess.run(
        [node, str(path)], capture_output=True, text=True, encoding="utf-8"
    )
    assert proc.returncode == 0, f"{name} 런타임 실패:\n{proc.stderr}"
    return proc.stdout


# --------------------------------------------------------------------------- #
# 실제 서버 조립기로 payload 를 만든다(손으로 쓴 JSON 이 아니다)
# --------------------------------------------------------------------------- #
def _snapshot() -> dict[str, Any]:
    return {
        "generated_at_utc": "2026-09-04T06:00:00+00:00",
        "system": {
            "mode": "shadow", "env": "prod",
            "order_capability": {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"},
            "loops": {"observe": {"present": True, "alive": True, "tick": 12, "pid": 41424}},
        },
        "auto": {"status": "OK", "count": 2, "lanes": {
            "WATCHING": {"status": "SUPPORTED", "items": [{
                "request_id": "r1", "symbol": "005930", "state": "WATCHING",
                "playbook": "SWING_BREAKOUT", "entry_band": [100.0, 101.0],
                "valid_until": "2026-09-04T07:00:00+00:00", "distance_to_entry_pct": 1.5,
                "current_price": 99.0, "price_health": "LIVE",
                "price_asof": "2026-09-04T05:00:00+00:00",
                "supported_scenario_count": 1, "rejected_scenario_count": 0,
                "position_present": False, "scenario_id": "scn1", "scenario_revision": "rev1",
            }]},
            "EXPIRED": {"status": "SUPPORTED", "items": [{
                "request_id": "r2", "symbol": "000660", "state": "EXPIRED",
                "playbook": "ORB", "entry_band": [], "scenario_id": "scn2",
            }]},
        }},
        "scenarios": {"watching": [{
            "symbol": "005930", "scenario_id": "scn1", "scenario_revision": "rev1",
            "playbook": "SWING_BREAKOUT", "state": "WATCHING", "entry1": 100.0, "entry2": 99.0,
            "stop": 95.0, "target": 110.0, "zone_lo": 99.0, "zone_hi": 101.0,
            "expires_at": "2026-09-04T07:00:00+00:00", "current_price": 99.0,
            "entry_distance_pct": 1.5, "leadership_evidence": [],
        }], "entered": []},
        "positions": {"rows": [{
            "trade_id": "t1", "symbol": "035720", "sleeve": "SWING", "qty_open": 10,
            "entry_price": 50.0, "actual_avg_entry": 50.0, "current_price": 52.0,
            "active_sl": 51.0, "initial_stop": 48.0, "position_state": "TP1_LOCKED",
            "tp1_done": True, "r_now": 1.0, "mfe_r": 1.4, "atr_at_entry": 2.0,
            "structure_lo": 47.0,
        }], "book_source": "shadow_book"},
    }


def _reader(tmp_path: Path, **extra: Any) -> AutoDeskReader:
    return AutoDeskReader(
        snapshot_fn=lambda: _snapshot(),
        control_fn=lambda: {
            "runner_alive": True, "entry_paused": True, "kill_active": False,
            "entry_pause": {"reason": "operator:dashboard — 자동매매 OFF"},
            "kill": {"reason": "지난 사유(비활성)"},
        },
        ledger_dir=tmp_path / "ledger",
        us_ledger_dir=tmp_path / "us_ledger",
        **extra,
    )


def _full_payload(tmp_path: Path) -> dict[str, Any]:
    """8블록이 전부 LIVE 가 되도록 나머지 판독기도 주입한 payload."""
    reader = _reader(
        tmp_path,
        observation_fn=lambda date: {
            "trading_date": "2026-09-04", "available_dates": ["2026-09-04"],
            "rows": [{
                "symbol": "005930", "name": "삼성전자", "reason": "rvol_confirm",
                "ever_ready": True, "passes": 7, "last_decision": "WATCH_TRIGGER",
                "last_price": 99.0, "low_price": 97.0, "high_price": 101.0,
                "last_seen_utc": "2026-09-04T05:30:00+00:00",
            }],
        },
        kr_perf_fn=lambda: {"by_sleeve": {
            "currency": "KRW", "net_available": True,
            "attribution_basis": "ENTRY_FROZEN_STRATEGY_ID",
            "coverage": {"n_closed_total": 2, "n_attributed_total": 2,
                         "unsupported_sleeves": []},
            "rows": [{
                "sleeve": "SWING", "status": "MEASURED", "n_closed": 2, "win_rate": 0.5,
                "net_win_rate": 0.5, "avg_net_r": 0.31, "net_profit_factor": 1.2,
                "total_net_krw": -30090.24, "observation_months": 1,
                "decision_gate": {"min_closed": 30, "min_observation_months": 3,
                                  "verdict": "INSUFFICIENT"},
            }],
        }},
        portfolio_fn=lambda: {"core": {
            "rows": [{"symbol": "005930"}], "position_count": 1,
            "market_value_krw": 1000.0, "unrealized_pnl_krw": 10.0, "fill_count": 1,
            "rebalance": {"available": False,
                          "blank_reason": "core 리밸런스가 아직 실행되지 않았습니다."},
        }},
    )
    return reader.state("KR", "2026-09-04")


# --------------------------------------------------------------------------- #
# ① 블록 순서 SSOT = 서버
# --------------------------------------------------------------------------- #
def test_auto_screen_renders_all_eight_blocks_in_the_server_order(tmp_path) -> None:
    payload = _full_payload(tmp_path)
    assert list(payload["block_order"]) == list(BLOCK_ORDER)
    html = _node_run(tmp_path, "auto_order", _auto_js(
        "process.stdout.write(autoBlocksHtml("
        + json.dumps(payload, ensure_ascii=False) + ",'KR'));"
    ))
    titles = re.findall(r'data-title="([^"]+)"', html)
    expected = [
        "상태 — 봇·진입·주문 권한",
        "오늘 한 일 — 밴드·체결·거부 타임라인",
        "시나리오 파이프라인 — lane",
        "관찰 시나리오 — 봇이 노리는 자리",
        "보유·관리 — 스톱·R",
        "왜 못 샀나 — 관찰·거부 이력",
        "슬리브 성과 — 단타·스윙·장투",
        "CORE 레인 — 적립·리밸런스",
    ]
    assert titles == expected, "8블록이 서버 순서대로 그려지지 않는다"
    # 카드가 8장 전부 존재한다(0건이어도 사라지지 않는다).
    assert len(titles) == len(BLOCK_ORDER)


def test_block_order_comes_from_the_payload_not_from_the_template(tmp_path) -> None:
    """뮤테이션 — 서버가 순서를 바꾸면 화면 순서도 바뀐다(하드코딩 순서면 이 테스트가 red).

    블록 하나를 서버가 빼면 화면에서도 사라져야 한다: 화면이 자기 목록을 들고 있으면 서버가
    내려주지 않은 블록을 '사유 미각인' 카드로 계속 그린다(존재하지 않는 축의 유령)."""
    payload = _full_payload(tmp_path)
    reversed_payload = dict(payload)
    reversed_payload["block_order"] = list(reversed(payload["block_order"]))
    html = _node_run(tmp_path, "auto_order_mut", _auto_js(
        "process.stdout.write(autoBlocksHtml("
        + json.dumps(reversed_payload, ensure_ascii=False) + ",'KR'));"
    ))
    titles = re.findall(r'data-title="([^"]+)"', html)
    assert titles[0] == "CORE 레인 — 적립·리밸런스"
    assert titles[-1] == "상태 — 봇·진입·주문 권한"

    dropped = dict(payload)
    dropped["block_order"] = [b for b in payload["block_order"] if b != "why_not"]
    html2 = _node_run(tmp_path, "auto_order_drop", _auto_js(
        "process.stdout.write(autoBlocksHtml("
        + json.dumps(dropped, ensure_ascii=False) + ",'KR'));"
    ))
    titles2 = re.findall(r'data-title="([^"]+)"', html2)
    assert len(titles2) == 7 and "왜 못 샀나 — 관찰·거부 이력" not in titles2


# --------------------------------------------------------------------------- #
# ② 빈 블록은 사라지지 않고 서버 사유를 문다
# --------------------------------------------------------------------------- #
def test_empty_blocks_keep_the_server_reason_instead_of_vanishing(tmp_path) -> None:
    """구 결함: ``scenarios.watching`` 0 건이면 카드가 **사유 없이** 사라졌다(인벤토리 §7-2).

    판독기가 주입되지 않은 축(why_not·sleeve_perf·core)도 같은 규약이다 — 0 으로 위장하지 않고
    무엇이 없는지 말한다."""
    payload = _reader(tmp_path).state("KR", "2026-09-04")
    assert payload["why_not"]["status"] == "UNSUPPORTED"
    assert payload["timeline"]["status"] == "EMPTY"
    html = _node_run(tmp_path, "auto_empty", _auto_js(
        "process.stdout.write(autoBlocksHtml("
        + json.dumps(payload, ensure_ascii=False) + ",'KR'));"
    ))
    titles = re.findall(r'data-title="([^"]+)"', html)
    assert len(titles) == len(BLOCK_ORDER), "빈 블록의 카드가 통째로 사라졌다"
    # 서버가 쓴 사유 문자열이 그대로 화면에 있다(요약·치환 0).
    assert payload["timeline"]["blank_reason"] in html
    assert payload["why_not"]["blank_reason"] in html
    assert "사유 미각인" not in html, "사유 없는 빈칸이 정상처럼 렌더된다"


# --------------------------------------------------------------------------- #
# ③ lane 스트립 — 건수·클릭 필터
# --------------------------------------------------------------------------- #
def test_lane_strip_counts_come_from_the_payload_and_filter_the_table(tmp_path) -> None:
    payload = _full_payload(tmp_path)
    lanes = {row["lane"]: row["count"] for row in payload["pipeline"]["lanes"]}
    assert lanes == {"WATCHING": 1, "EXPIRED": 1}
    case = (
        "var d=" + json.dumps(payload, ensure_ascii=False) + ";\n"
        "var out={};\n"
        "out.all=autoPipelineBody(d.pipeline,'KR');\n"
        "_autoLane='EXPIRED';\n"
        "out.filtered=autoPipelineBody(d.pipeline,'KR');\n"
        "_autoLane='REJECTED';\n"
        "out.emptyLane=autoPipelineBody(d.pipeline,'KR');\n"
        "process.stdout.write(JSON.stringify(out));\n"
    )
    out = json.loads(_node_run(tmp_path, "auto_lane", _auto_js(case)))
    # 스트립은 서버 lanes 배열 그대로(칸 2개·건수 1/1)
    assert out["all"].count('onclick="autoLane(') == 2
    assert ">WATCHING</span><span class=\"v\">1</span>" in out["all"]
    # 필터 전에는 두 종목이 다 있고, EXPIRED 를 누르면 그 lane 만 남는다
    assert "005930" in out["all"] and "000660" in out["all"]
    assert "000660" in out["filtered"] and "005930" not in out["filtered"]
    assert 'class="on"' in out["filtered"]
    # 0건 lane 은 빈 표를 조용히 내지 않고 사유를 쓴다
    assert "항목 0건" in out["emptyLane"] and "전체 2건" in out["emptyLane"]


def test_watching_rows_carry_the_evaluation_queue_join_badge(tmp_path) -> None:
    """관찰 시나리오 ↔ 평가 큐 조인은 '큐에 없다'와 '큐 값이 0'을 구분한다(서버 판정 그대로)."""
    payload = _full_payload(tmp_path)
    assert payload["watching"]["rows"][0]["evaluation_join_status"] == "JOINED"
    html = _node_run(tmp_path, "auto_watching", _auto_js(
        "process.stdout.write(autoWatchingBody("
        + json.dumps(payload["watching"], ensure_ascii=False) + ",'KR'));"
    ))
    assert "큐 WATCHING" in html
    broken = json.loads(json.dumps(payload["watching"]))
    broken["rows"][0]["evaluation_join_status"] = "NOT_IN_QUEUE"
    broken["rows"][0]["evaluation"] = None
    html2 = _node_run(tmp_path, "auto_watching_mut", _auto_js(
        "process.stdout.write(autoWatchingBody("
        + json.dumps(broken, ensure_ascii=False) + ",'KR'));"
    ))
    assert "평가 큐에 없음" in html2 and "큐 WATCHING" not in html2


def test_positions_block_names_the_management_axes_it_cannot_show(tmp_path) -> None:
    """표면에 실리지 않는 관리 축은 침묵하지 않고 **왜 dash 인지**를 서버 사유로 말한다."""
    from stockbot.surface.dashboard.auto_desk_reader import _KR_POSITION_UNSUPPORTED_AXES

    payload = _full_payload(tmp_path)
    axes = payload["positions"]["unsupported_axes"]
    # 목록의 SSOT 는 판독기다 — 여기에 이름을 베껴 두면 서버가 축을 하나 더 끊었을 때 화면이
    # 그것을 말하지 않아도 테스트가 통과한다.
    assert set(axes) == set(_KR_POSITION_UNSUPPORTED_AXES)
    html = _node_run(tmp_path, "auto_positions", _auto_js(
        "process.stdout.write(autoPositionsBody("
        + json.dumps(payload["positions"], ensure_ascii=False) + ",'KR'));"
    ))
    assert f"표면에 실리지 않는 관리 축 {len(axes)}개" in html
    for reason in axes.values():
        assert reason in html, "관리 축 결손 사유가 화면에서 사라졌다"
    # 본전 위 잠금은 플래그가 아니라 스톱·평단 관측(서버 값)이다.
    assert "본전 위" in html and "TP1" in html
    # 국장은 트레일 **근거 스탬프**가 원장에 없다 — structure_lo 가 있다는 이유로 근거를 지어내지
    # 않는다(그 사후 추정이 바로 unsupported_axes.trail_source 가 경고하는 것이다).
    assert "구조 저점 47" in html and "진입 ATR 2" in html
    assert "trail source" not in html


# --------------------------------------------------------------------------- #
# ④ 미장 흡수 — 자동매매 US 탭은 같은 8블록, 중복 4장은 폐기
# --------------------------------------------------------------------------- #
def test_us_auto_tab_is_the_same_eight_blocks_without_the_duplicated_cards() -> None:
    """구 US 탭은 스캔·관심·목표·성과 4장이었고 같은 카드가 us 화면·scan US 탭에도 있었다
    (최대 3중 표시 — 인벤토리 §2). 흡수 후 자동매매는 시장과 무관하게 8블록 하나다."""
    render = _fn("renderAuto")
    assert "autoBlocksHtml(d, m)" in render
    assert "usAutoBody" not in _HTML, "구 US 탭 본문이 남아 있다"
    assert "autoTabsHtml" not in _HTML, "구 US 전용 탭 부품이 남아 있다"
    # US 탭이 국장 봇 컨트롤을 얻지 않는다.
    status = _fn("autoStatusBody")
    assert "market==='KR'" in status and "autoToggleHtml()" in status


def test_us_only_screen_is_gone_and_its_cards_moved_to_market_tabs() -> None:
    assert "renderUs" not in _HTML and 'id="v-us"' not in _HTML
    brief = _fn("renderBrief")
    for card in ("usMarketCard(s)", "usContextCard(s)", "usVixTermCard()",
                 "usBreadthCard()", "usSectorEtfCard()", "briefUsScheduleCard(s)"):
        assert card in brief, f"브리핑 US 탭에 {card} 가 없다"
    portfolio = _fn("renderPortfolio")
    for card in ("pfUsTargetsCard(pf)", "usPerfCard()", "usScreenCard()",
                 "w5bUsMeasurementCards()"):
        assert card in portfolio, f"포트폴리오 US 탭에 {card} 가 없다"
    # 시장 탭 어휘 — 브리핑 3키(국장·미장·매크로) · 포트폴리오 3키(국장·미장·합산)
    keys = _HTML[_HTML.index("var VIEW_MARKET_KEYS ="):]
    keys = keys[: keys.index("\n//")]
    assert "brief:['KR','US','MACRO']" in keys
    assert "portfolio:['KR','US','ALL']" in keys


def test_market_candidate_screen_owns_scan_watch_and_screener() -> None:
    views = re.search(r"var SCREEN_VIEWS = \{(.+?)\};", _HTML, re.S)
    assert views is not None
    assert "scan:['scan','watch','screener']" in views.group(1)
    assert "auto:['auto']" in views.group(1)
    # 검색식·태그 화면이 세 축을 다 그린다(영수증·태그 registry·사후 edge)
    screener = _fn("renderScreener")
    for call in ("screenerReceiptsCard(", "screenerTagRegistryCard(", "w5bTagEdgeCards()"):
        assert call in screener
    # 관심종목의 시장 선택기는 화면 탭 하나다(구 시장 칩 폐기)
    assert "wlScopeChips" not in _HTML


# --------------------------------------------------------------------------- #
# ⑤ 섹션 폴링이 실제로 켜져 있는가
# --------------------------------------------------------------------------- #
def test_section_polling_is_active_and_distinguishes_not_requested_from_missing() -> None:
    """C1 은 seam 만 뚫고 ``VIEW_SECTIONS`` 를 비워 뒀다(= 전체 문서 요청). C2 가 그것을 켠다.

    켜는 것만으로는 부족하다 — 화면 전환(``nav``)도 그 화면 섹션만 요청해야 하고, 안 받은 섹션은
    '생산자 부재'가 아니라 '요청 안 함'으로 보여야 한다(§3-O② 조용한 폴백 금지)."""
    boot = _HTML[_HTML.index("function boot()") : _HTML.index("function boot()") + 2000]
    assert "loadScreenSections()" in boot, "화면→섹션 계약을 부팅에서 받지 않는다"
    loader = _fn("loadScreenSections")
    assert "'/api/desk/surface/screens'" in loader
    assert "VIEW_SECTIONS=screens" in loader
    # nav 가 목적지 화면의 섹션을 요청한다(전체 문서는 계약이 없을 때만).
    nav = _fn("nav")
    assert "viewSections(v)" in nav and "loadViewSurface(need)" in nav
    assert "surfaceCovers(need)" in nav
    # 폴링도 같은 계약을 쓴다.
    refresh = _fn("refreshSnap")
    assert "viewSections(curView)" in refresh
    # 요청 안 함 ≠ 생산자 부재
    omit = _fn("markOmittedSections")
    assert "sections_omitted" in omit and "NOT_REQUESTED" in omit
    assert "요청하지 않은 구획" in omit
    assert "markOmittedSections" in _fn("loadSurface")


def test_screen_section_contract_covers_every_rail_screen() -> None:
    """서버 계약(SCREEN_SECTIONS)에 없는 화면은 소속 레일 칸 계약으로 되물림된다 — 빈 배열로
    떨어져 카드가 통째로 빈칸이 되는 경로가 없어야 한다."""
    from stockbot.surface.dashboard.app import SCREEN_SECTIONS

    nav = re.search(r"var NAV = \[([^\]]+)\]", _HTML)
    assert nav is not None
    rails = [v.strip().strip("'") for v in nav.group(1).split(",")]
    for rail in rails:
        assert rail in SCREEN_SECTIONS, f"레일 화면 {rail} 의 섹션 계약이 서버에 없다"
    fallback = _fn("viewSections")
    assert "SCREEN_OF[v]||v" in fallback, "서브 화면이 소속 칸 계약으로 되물림되지 않는다"


# --------------------------------------------------------------------------- #
# ⑥ 모바일 — 상태줄·표 카드화
# --------------------------------------------------------------------------- #
def test_mobile_status_bar_scrolls_instead_of_clipping_its_badges() -> None:
    """375px 실측 잘림의 원인은 overflow 가 아니라 flex-shrink 였다 — 배지가 눌려 글자만 잘리고
    넘치지 않으니 스크롤도 걸리지 않았다."""
    css = _HTML[_HTML.index("<style>") : _HTML.index("</style>")]
    mobile = css[css.index("@media (max-width:820px){", css.index("셸 반응형 3단")) :]
    mobile = mobile[: mobile.index("\n  }")]
    assert ".statusbar>*{flex:0 0 auto}" in mobile, "배지가 눌려 글자가 잘린다"
    assert "overflow-x:auto" in mobile and "flex-wrap:nowrap" in mobile
    assert ".statusbar .spacer{display:none}" in mobile
    # 본문 스크롤 소유자는 .main 하나 그대로(상태줄이 페이지를 늘리지 않는다)
    assert "overflow-y:hidden" in mobile


def test_dense_tables_become_cards_on_mobile_with_data_labels() -> None:
    css = _HTML[_HTML.index("<style>") : _HTML.index("</style>")]
    assert "table.cardify td::before{content:attr(data-label)" in css
    assert "table.cardify thead{position:absolute" in css
    # 라벨을 단 표만 카드가 된다 — 후보(KR/US)·관심종목·자동매매 블록 표가 그 대상이다.
    for marker in ('<table class="dense cardify">', '<table class="watch-table cardify">'):
        assert marker in _HTML
    labelled = _fn("candRowsHtml")
    for label in ("순위·종목", "적합도", "단타", "스윙", "스캔 전략", "진입 전략"):
        assert f'data-label="{label}"' in labelled


def test_inline_scripts_parse(tmp_path) -> None:
    """인라인 JS 전 블록이 파싱된다 — 문법 오류 하나면 그 아래 화면이 통째로 죽는다."""
    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — 인라인 스크립트 파싱 검증 미실행")
    blocks = re.findall(r"<script(?![^>]*\bsrc=)[^>]*>(.*?)</script>", _HTML, re.S)
    assert len(blocks) >= 8, "인라인 스크립트 블록 수가 급감했다"
    for i, block in enumerate(blocks):
        path = tmp_path / f"inline_{i}.js"
        path.write_text(block, encoding="utf-8")
        proc = subprocess.run(
            [node, "--check", str(path)], capture_output=True, text=True, encoding="utf-8"
        )
        assert proc.returncode == 0, f"인라인 스크립트 블록 {i} 파싱 실패:\n{proc.stderr}"


def test_every_screen_requests_the_sections_its_renderers_actually_read() -> None:
    """섹션 폴링을 켠 뒤의 핵심 위험: 계약에 빠진 섹션은 그 화면에서 **조용한 빈칸**이 된다.

    화면 렌더러(와 그것이 ``s`` 를 넘겨 부르는 카드들)가 읽는 ``s.<섹션>`` 을 전부 모아 서버 계약
    (``dashboard/app.SCREEN_SECTIONS``)과 대조한다. 새 카드가 새 섹션을 읽기 시작했는데 계약을
    안 고치면 여기서 red 가 된다 — 화면에서 조용히 사라지기 전에."""
    from stockbot.surface.dashboard.app import _SURFACE_ALWAYS_KEYS, SCREEN_SECTIONS
    from stockbot.surface.surface_export import _SURFACE_SECTION_KEYS

    js = "\n".join(re.findall(r"<script(?![^>]*\bsrc=)[^>]*>(.*?)</script>", _HTML, re.S))
    # 분모는 **생산자 어휘**다. 계약들의 합집합으로 재면 "어느 화면도 요청하지 않는 섹션"이
    # 분모에서 빠져 그 구멍이 조용히 통과한다(실측: brain 에서 signal_scorecard 를 빼도 green).
    all_sections = set(_SURFACE_SECTION_KEYS)

    def body(name: str) -> str:
        start = js.index(f"\nfunction {name}(")
        return js[start : js.index("\nfunction ", start + 1)]

    def reads(name: str, seen: set[str] | None = None) -> set[str]:
        seen = seen if seen is not None else set()
        if name in seen:
            return set()
        seen.add(name)
        try:
            src = body(name)
        except ValueError:
            return set()
        # 주석 줄은 뺀다 — 설명문에 적힌 섹션 이름은 소비가 아니다.
        src = "\n".join(
            line for line in src.splitlines() if not line.lstrip().startswith("//")
        )
        # W13 C3: 카드가 실제로 쓰는 두 문법을 정규화한다. 안 하면 소비를 놓쳐 계약 구멍이
        # **조용히** 통과한다(놓친 실사례 = ``(SNAP||{}).market_sentiment`` 심리 카드).
        src = re.sub(r"\|\|\s*\{\}", "", src)          # (SNAP||{}).x → (SNAP).x
        src = re.sub(r"\(\s*(SNAP|s)\s*\)\.", r"\1.", src)  # (SNAP).x → SNAP.x
        out = set(re.findall(r"\bs\.([a-z_0-9]+)", src))
        out |= set(re.findall(r"\bSNAP\.([a-z_0-9]+)", src))
        for fn in set(re.findall(r"(?<![\w$.])([A-Za-z_$][\w$]*)\s*\(\s*s\b", src)):
            out |= reads(fn, seen)
        # 무인자 카드(``briefSentimentCard()``·``usPerfCard()``)는 전역 SNAP 을 직접 읽는다 —
        # 인자로 s 를 받는 카드만 따라가면 그 소비가 계약 대조에서 통째로 빠진다.
        for fn in set(re.findall(r"(?<![\w$.])([A-Za-z_$][\w$]*)\s*\(\s*\)", src)):
            out |= reads(fn, seen)
        return out

    screens = {
        "brief": ["renderBrief"],
        "auto": ["renderAuto"],
        "scan": ["renderScan", "renderWatch", "renderScreener"],
        "portfolio": ["renderPortfolio"],
        "search": ["renderSearch"],
        "account": ["renderAccount"],
        "system": ["renderSystem"],
        "brain": ["renderBrain", "renderLearn", "renderLibrary"],
    }
    gaps: dict[str, list[str]] = {}
    for screen, fns in screens.items():
        used: set[str] = set()
        for fn in fns:
            used |= reads(fn)
        used &= all_sections
        contract = set(SCREEN_SECTIONS[screen]) | set(_SURFACE_ALWAYS_KEYS)
        missing = sorted(used - contract)
        if missing:
            gaps[screen] = missing
    assert not gaps, f"화면이 계약에 없는 섹션을 읽는다(조용한 빈칸): {gaps}"
    # 주사가 실효인지 — 화면이 실제로 읽는 것으로 확인된 섹션 몇 개를 표본으로 못 박는다.
    # (주사가 조용히 0 건을 세면 위 assert 는 늘 통과한다.)
    assert "market_sentiment" in reads("renderBrief"), "무인자 카드의 SNAP 소비를 못 본다"
    assert "signal_scorecard" in reads("renderLearn")
    assert "positions" in reads("renderAccount")
    # 자동매매 화면은 표면 섹션을 하나도 읽지 않는다(8블록 = /api/auto 단일 소스).
    assert not (reads("renderAuto") & all_sections)
    assert SCREEN_SECTIONS["auto"] == ()
    # 상태바는 화면과 무관하게 항상 그려진다 — 그 키가 always 목록에 있어야 한다.
    status = body("renderStatus")
    for key in re.findall(r"\bs\.([a-z_0-9]+)", status):
        assert key in _SURFACE_ALWAYS_KEYS, f"상태바가 섹션 {key} 에 의존한다"

# --------------------------------------------------------------------------- #
# ⑧ 모바일 — 돈이 먼저 · 세로 길이(owner 2026-09-08)
#    owner 원문: "보유중인 포지션이 모바일 화면에서 너무 밑에있고 얼마 수익중인지 안나와
#    너무 세로로 길어 전체적으로 읽기가 너무 불편해".
#    두 사실을 잠근다 — ① 국장 평가손익이 화면까지 도달한다(dash 가 아니다) ② 폰에서 보유가
#    맨 위로 오고 부차 블록은 한 줄로 접힌다. 데스크톱은 무변경이어야 한다.
# --------------------------------------------------------------------------- #
def _payload_with_unpriced_row(tmp_path: Path) -> dict[str, Any]:
    """보유 2건 — 하나는 시세가 있고 하나는 없다(현재가 부재 ≠ 손익 0)."""
    snapshot = _snapshot()
    snapshot["positions"]["rows"].append({
        "trade_id": "t2", "symbol": "000660", "sleeve": "DAY", "qty_open": 5,
        "entry_price": 100.0, "actual_avg_entry": 100.0,
        # current_price 없음 = 시세 미수신. r_now 도 없다.
        "active_sl": 95.0, "position_state": "INITIAL_RISK",
    })
    reader = AutoDeskReader(
        snapshot_fn=lambda: snapshot,
        control_fn=lambda: {"runner_alive": True, "entry_paused": True, "kill_active": False},
        ledger_dir=tmp_path / "ledger",
        us_ledger_dir=tmp_path / "us_ledger",
    )
    return reader.state("KR", "2026-09-04")


def test_kr_positions_show_the_unrealized_pnl_instead_of_a_dash(tmp_path) -> None:
    """구 결함: 국장 보유 행의 평가손익 칸이 **항상 dash** 였다(``autoPosRow`` 의 ``pnl`` 이
    미장에서만 값을 받았다). 미장 판독기가 서버에서 계산해 내려주는 것과 같은 공식을 국장은
    화면이 계산한다 — 그 입력 키가 payload 에 실제로 있는지부터 잠근다."""
    payload = _full_payload(tmp_path)
    row = payload["positions"]["rows"][0]
    for key in ("entry_price", "current_price", "qty_open"):
        assert row[key] is not None, f"손익 계산 입력 {key} 가 payload 에 없다"
    html = _node_run(tmp_path, "auto_pnl", _auto_js(
        "process.stdout.write(autoPositionsBody("
        + json.dumps(payload["positions"], ensure_ascii=False) + ",'KR'));"
    ))
    # (52 - 50) x 10 = +20원 · 52/50 - 1 = +4.00%
    assert "+20원" in html and "+4.00%" in html
    # 계산값임을 숨기지 않는다(원장 각인값과 같은 칸에 놓되 출처를 각주로 말한다).
    assert "이 화면이 계산합니다" in html


def test_missing_quote_is_not_degraded_to_zero_pnl(tmp_path) -> None:
    """뮤테이션 — 현재가 부재를 0 으로 강등하면 red.

    시세가 없는 것과 손익이 0 인 것은 다른 사실이다(§D). 합계도 그 행을 세지 않고 몇 건이
    빠졌는지 밝힌다."""
    payload = _payload_with_unpriced_row(tmp_path)
    assert payload["positions"]["rows"][1]["current_price"] is None
    case = ("process.stdout.write(autoPositionsBody("
            + json.dumps(payload["positions"], ensure_ascii=False) + ",'KR')+"
            + "autoMoneyStripHtml(" + json.dumps(payload, ensure_ascii=False) + ",'KR'));")
    html = _node_run(tmp_path, "auto_pnl_missing", _auto_js(case))
    assert "시세 없음" in html, "시세 부재가 화면에서 사라졌다"
    assert "+0원" not in html, "시세 없음을 손익 0 으로 강등했다"
    # 합계는 값이 있는 1 건만 세고, 빠진 건수를 말한다.
    assert "+20원" in html and "값 없는 행 1건 제외" in html
    assert "R 미각인 1건 제외" in html

    degraded = _node_run(tmp_path, "auto_pnl_missing_mut", _auto_js(
        "process.stdout.write(autoPositionsBody("
        + json.dumps(payload["positions"], ensure_ascii=False) + ",'KR'));",
        mutate=("autoPnlOf=function(r,us){var e=Number(r.entry_price)||0,"
                "p=Number(r.current_price)||0,q=Number(r.qty_open)||0;"
                "return {value:(p-e)*q, pct:0, source:'COMPUTED', why:null};};\n"),
    ))
    assert "시세 없음" not in degraded and "-500원" in degraded, (
        "뮤테이션이 실효가 없다 — 강등 경로가 화면을 바꾸지 않는다"
    )


def test_money_summary_strip_leads_the_panel(tmp_path) -> None:
    """owner 가 못 찾은 것은 "지금 얼마" 다 — 요약은 8블록 **밖**의 패널 머리라 서버
    block_order 를 건드리지 않고도 항상 맨 위다(포트폴리오 NAV 스트립과 같은 자리)."""
    assert "body=autoMoneyStripHtml(d, m)+autoBlocksHtml(d, m);" in _HTML, (
        "패널이 손익 요약을 앞에 두지 않는다(배선 끊김)"
    )
    payload = _full_payload(tmp_path)
    dumped = json.dumps(payload, ensure_ascii=False)
    html = _node_run(tmp_path, "auto_strip", _auto_js(
        "process.stdout.write(autoMoneyStripHtml(" + dumped + ",'KR')+autoBlocksHtml("
        + dumped + ",'KR'));", narrow=True))
    assert html.index("평가손익(보유 전체)") < html.index('data-title='), (
        "손익 요약이 첫 블록보다 뒤에 있다"
    )
    for label in ("평가손익(보유 전체)", "합계 R", "오늘 실현", "봇"):
        assert label in html
    # 국장 타임라인은 원장에 원 단위 net 이 없다 — 없는 값을 지어내지 않고 사유를 쓴다.
    assert "오늘 청산 0건" in html


def test_mobile_puts_holdings_first_and_leaves_the_desktop_order_alone(tmp_path) -> None:
    """뮤테이션 — 모바일 순서 맵을 비우면 보유가 첫 블록이 아니게 되어 red.

    데스크톱(넓은 폭)에서는 같은 함수가 **서버 순서 그대로**를 낸다 — 순서 SSOT 는 계속 서버다."""
    payload = _full_payload(tmp_path)
    case = ("process.stdout.write(autoBlocksHtml("
            + json.dumps(payload, ensure_ascii=False) + ",'KR'));")

    wide = re.findall(r'data-title="([^"]+)"', _node_run(tmp_path, "auto_wide", _auto_js(case)))
    assert wide == [AUTO_TITLES[name] for name in BLOCK_ORDER], "데스크톱 순서가 바뀌었다"

    narrow = re.findall(
        r'data-title="([^"]+)"', _node_run(tmp_path, "auto_narrow", _auto_js(case, narrow=True))
    )
    # lead: 상태 블록(ON/OFF 토글)은 보유 바로 다음 — 장중에 봇을 끄는 손이 첫 스크롤 안에 있어야 한다.
    assert narrow[:4] == [AUTO_TITLES[n] for n in ("positions", "status", "watching", "timeline")]
    # 순서만 바뀌고 **빠진 블록은 없다**(재배치는 숨김이 아니다).
    assert sorted(narrow) == sorted(wide)

    flat = re.findall(r'data-title="([^"]+)"', _node_run(tmp_path, "auto_narrow_mut", _auto_js(
        case, narrow=True, mutate="MOBILE_BLOCK_ORDER.auto=[];\n")))
    assert flat == wide and flat[0] != AUTO_TITLES["positions"], (
        "순서 맵을 비워도 화면이 그대로다 — 맵이 실효가 없다"
    )


def test_mobile_folds_the_secondary_blocks_into_one_line(tmp_path) -> None:
    """뮤테이션 — 접힘 헬퍼를 항등으로 바꾸면 red.

    접힘은 숨김이 아니다: 접힌 줄에 건수가 남고, 데스크톱에서는 접지 않는다."""
    payload = _full_payload(tmp_path)
    case = ("process.stdout.write(autoBlocksHtml("
            + json.dumps(payload, ensure_ascii=False) + ",'KR'));")
    narrow = _node_run(tmp_path, "auto_fold", _auto_js(case, narrow=True))
    # 이 payload 에서 timeline 은 EMPTY 라 emptyCard(이미 한 줄 요약)로 나간다 — 접힘 대상은
    # LIVE 블록이다. timeline 의 접힘 자체는 아래에서 직접 부른다.
    for name in ("why_not", "sleeve_perf", "core"):
        assert f'data-mfold="auto-KR-{name}"' in narrow, f"{name} 이 폰에서 접히지 않는다"
    for name in ("positions", "watching", "status", "pipeline"):
        assert f'data-mfold="auto-KR-{name}"' not in narrow, f"{name} 은 접으면 안 된다"
    # 접힌 줄이 건수를 문다(사실이 남는다).
    assert "관찰·거부 1건 · 탭하면 펼침" in narrow
    folded = _node_run(tmp_path, "auto_fold_timeline", _auto_js(
        "process.stdout.write(mobileFoldAutoBlock('timeline',{count:7,rows:[]},'KR','<i>본문</i>'));",
        narrow=True))
    assert 'data-mfold="auto-KR-timeline"' in folded and "오늘 한 일 7건" in folded
    assert "<i>본문</i>" in folded, "접힘이 본문을 지웠다(숨김은 해결이 아니다)"

    wide = _node_run(tmp_path, "auto_fold_wide", _auto_js(case))
    assert "m-fold" not in wide, "데스크톱에서도 접혔다"

    flat = _node_run(tmp_path, "auto_fold_mut", _auto_js(
        case, narrow=True, mutate="mobileFold=function(t,c,b,k){return b;};\n"))
    assert "m-fold" not in flat, "접힘 헬퍼를 없애도 화면이 그대로다 — 헬퍼가 실효가 없다"


def test_fold_state_is_remembered_per_block(tmp_path) -> None:
    """한 번 펼친 블록은 다음 렌더에서도 펼쳐 연다(매번 다시 접히면 접힘이 아니라 방해다)."""
    payload = _full_payload(tmp_path)
    dumped = json.dumps(payload, ensure_ascii=False)
    out = _node_run(tmp_path, "auto_fold_memory", _auto_js(
        "var pat=/data-mfold=.auto-KR-why_not.[^>]*open>/;"
        "var before=autoBlocksHtml(" + dumped + ",'KR');"
        "mobileFoldRemember('auto-KR-why_not', true);"
        "var after=autoBlocksHtml(" + dumped + ",'KR');"
        "process.stdout.write(JSON.stringify({before:pat.test(before), after:pat.test(after)}));",
        narrow=True))
    assert json.loads(out) == {"before": False, "after": True}


def test_mobile_breakpoint_matches_the_css_media_query() -> None:
    """JS 폭 판정과 CSS 미디어쿼리가 다른 값을 말하면 "순서는 폰인데 밀도는 데스크톱"이 된다."""
    assert "var MOBILE_BREAKPOINT='(max-width:820px)';" in _HTML
    assert "@media (max-width:820px){" in _HTML


def test_mobile_shortens_the_page_by_density_not_by_hiding() -> None:
    """세로 길이는 글자를 줄여서가 아니라 **여백·중복 구조**로 줄인다 — 본문 14px 는 그대로."""
    css = _HTML[_HTML.index("<style>") : _HTML.index("</style>")]
    mobile = css[css.index("@media (max-width:820px){", css.index("셸 반응형 3단")) :]
    mobile = mobile[: mobile.index("\n  }")]
    for rule in (
        ".pf-stack{gap:8px}",                            # 카드 사이 12 → 8
        ".pf-stack>.card{padding:12px}",                 # 카드 안쪽 16 → 12
        "table.cardify tr{margin:0 0 6px;padding:4px 8px}",
        "table.cardify td::before{font-size:9.5px}",
    ):
        assert rule in mobile, f"세로 압축 규칙이 없다: {rule}"
    # 도입부·운영 배너는 숨기지 않고 1줄로 접는다(탭하면 펼침) — display:none 이 아니다.
    assert "-webkit-line-clamp:1" in mobile
    assert ".screen-head .sub.clamp-open" in mobile
    assert ".screen-head .sub{display:none}" not in mobile
    # 본문 글자 크기(토큰 --fs-base = 13px)는 폰에서도 그대로다 — 밀도는 여백으로 얻는다.
    assert "--fs-base: 13px" in css
    assert "--fs-base:" not in mobile and "body{font-size" not in mobile
