"""정적 manage decider 교과서-시나리오 거동 특성화 + regression fixtures (루프 세션6·iter5).

목적(플랜 §11 동적화 前 baseline): 현 **정적** `PositionManager.manage`(불타기·time-stop·트레일·
giveback·TP사다리)가 교과서 시나리오에서 sane 하게 거동하는지 S0 하네스(`resim_campaign`)로 특성화하고,
그 거동을 regression fixture 로 고정한다(M4 동적화가 거동을 바꿀 때 diff 가 보이도록·§H).

**정직(원칙 A·§7-2)**: 이는 hand-build 교과서 시나리오의 *특성화*이지 EV 검증이 아니다. curve-fit 금지 —
파라미터를 이 시나리오에 맞추지 않는다. 절대 net-R 은 이 특정 경로의 산물. 실 EV(추세이득 vs whipsaw
보호의 순효과)는 KRX-gated S1/S2 replay 로만 판정(플랜 §11-8 M2/M3).

**핵심 특성화 발견(structural·§11-3 발견 1 실증)**: 강한 상승추세에서 **불타기(pyramid)가 전혀 발화하지
않는다** — TP1(tp1_r=1.0)과 불타기(pyramid_arm_r=1.0)가 같은 1R 임계라, 브랜치 우선순위상 TP1 이 선점해
불타기 turn 을 뺏는다. → 고정-R TP 사다리가 승자를 trim 하며 불타기를 원천 봉쇄. 이는 shadow 원장 0-발화
(iter4)의 *샘플 부족 위* structural 원인이다. ablation 실측: TP off 시 같은 추세서 불타기 3발화·net-R
+1.90R→+3.71R(플랜 §11-2 비대칭 "let winners run"). **단 whipsaw 서는 불타기가 손실 증폭** → 순효과는
S2 replay 소관(이 파일서 "TP 제거" 결론 금지).
"""
from __future__ import annotations

from dataclasses import replace

from stockbot.learning.measurement.manage_resim import ResimBar, resim_campaign
from stockbot.position.models import ManageParams


def _run(bars, **kw):
    """entry=100·stop=90·qty=100 → R=10. bars = (open,high,low,close) tuple list."""
    return resim_campaign(100.0, 90.0, 100, [ResimBar(*b) for b in bars], **kw)


# ── 교과서 아키타입 5종 (관측된 sane 거동을 fixture 로 고정) ──────────────────────────

def test_archetype_strong_uptrend_lets_winner_run_via_tp_ladder():
    """강한 상승추세: TP1@1R·TP2@2R 발화 + 트레일 runner 가 끝까지 홀드 → 큰 win. 스탑아웃 아님."""
    r = _run([(100, 102, 99, 101), (101, 106, 100, 105), (105, 112, 104, 111),
              (111, 120, 110, 119), (119, 126, 118, 125), (125, 132, 124, 131)])
    assert r.win and r.net_r > 1.0
    assert r.exit_reason != "stop_hit"
    assert r.n_partials == 2  # TP1 + TP2 사다리 발화
    # ★특성화: 불타기는 TP1(동일 1R 임계)에 선점돼 미발화 — §11-3 발견 1(아래 preemption 테스트가 실증)
    assert r.pyramid_adds == 0


def test_archetype_whipsaw_after_arm_exits_near_breakeven_not_full_loss():
    """올라가 arm(MFE≥0.75R→스탑=BE) 후 shakeout 급락: 스탑이 BE(100)로 올라 -1R 아닌 ~BE 로 탈출(arm 보호)."""
    r = _run([(100, 103, 99, 102), (102, 109, 101, 108), (108, 110, 95, 96), (96, 98, 88, 91)])
    assert r.exit_reason == "stop_hit"
    assert r.net_r > -0.5           # arm 이 -1R 을 BE 근처로 방어(고정 스탑이면 -1R 였을 것)
    assert r.legs[-1].price >= 99.9  # BE(=entry 100) 근처 체결


def test_archetype_gap_down_fills_at_gap_open_honest_loss():
    """1봉째 스탑 아래 갭다운: 스탑가 아닌 갭 시가(85)에 체결 = 정직한 초과손실(-1.5R)."""
    r = _run([(100, 101, 99, 100), (85, 86, 80, 84)])
    assert r.exit_reason == "stop_hit"
    assert r.net_r < -1.0 and r.legs[-1].price == 85.0


def test_archetype_slow_bleed_cut_by_time_stop():
    """dead money(횡보~약간하락·MFE<0.5R): time_stop(stall 5봉)이 컷 → 큰 손실 前 탈출.

    ⚠️ rescenario_enabled=False 로 이 아키타입의 target 거동(time_stop)을 격리한다. 커밋 4cc7731
    (#8 trail defer)이 resim_campaign 에 RESCENARIO 반영을 추가한 뒤, intraday_structure_raise 가
    bar low 를 structure_lo 로 승격→structure_lo_raise 가 스톱을 그 바로 아래로 트레일해 하락 드리프트
    아키타입에서 time_stop 前 stop_hit 을 유발한다(구조 트레일은 별도 cross-cutting feature·자체
    테스트 소관). 이 archetype 은 time_stop 컷을 특성화하므로 구조 트레일을 끈다."""
    r = _run([(100, 101, 98, 99), (99, 101, 97, 98), (98, 100, 97, 99), (99, 100, 96, 97),
              (97, 99, 95, 96), (96, 98, 94, 95), (95, 97, 93, 94)],
             params=ManageParams(rescenario_enabled=False))
    assert r.exit_reason == "time_stop"
    assert -1.0 < r.net_r < 0.0     # 스탑(-1R)까지 안 가고 컷


def test_archetype_v_recovery_survives_dip_then_wins():
    """스탑 근처(low 92>90)까지 눌렸다 강한 회복: 조기 스탑아웃 없이 생존 → TP 사다리 win.

    ⚠️ rescenario_enabled=False 로 이 아키타입의 target 거동(눌림 생존)을 격리한다(위 slow_bleed 와
    동일 근거·4cc7731). 구조 트레일 ON 이면 bar0 low 92 가 structure_lo 로 승격→스톱이 91.908 로
    올라가 bar1 low 91(더 깊은 눌림)에 stop_hit → "생존" 특성화가 깨진다. 구조 인식 스톱 자체는 별도
    feature 로 정당하나(더 깊은 저점=구조 붕괴), 이 archetype 은 고정-스톱(90) 생존을 특성화한다."""
    r = _run([(100, 101, 92, 93), (93, 95, 91, 94), (94, 103, 93, 102),
              (102, 112, 101, 111), (111, 120, 110, 119)],
             params=ManageParams(rescenario_enabled=False))
    assert r.win and r.net_r > 1.0
    assert r.exit_reason != "stop_hit"   # 눌림에서 스탑아웃 안 됨
    assert r.n_partials == 2


# ── ★structural 발견: TP 사다리가 불타기를 1R 임계서 선점(§11-3 발견 1 실증) ────────────

def test_pyramid_is_preempted_by_fixed_r_tp_ladder():
    """같은 강한 상승추세에서 TP 사다리 on/off 로 불타기 발화가 갈린다 — 고정-R TP 가 불타기를 원천봉쇄.

    ⚠️ 이는 *structural 특성화*(불타기 미발화의 원인)이지 "TP 제거가 낫다"는 EV 결론이 아니다.
    이 favorable 추세선 net-R 은 오르나, whipsaw 서는 불타기가 손실 증폭 → 순효과는 S2 replay 소관.
    """
    up = [(100, 102, 99, 101), (101, 106, 100, 105), (105, 112, 104, 111),
          (111, 120, 110, 119), (119, 126, 118, 125), (125, 132, 124, 131)]
    base = ManageParams()
    tp_off = replace(base, tp1_r=999.0, tp2_r=1000.0)  # TP 도달불가 → 순수 트레일+불타기

    r_base = _run(up, params=base)
    r_tpoff = _run(up, params=tp_off)

    # baseline: TP 가 선점 → 불타기 0
    assert r_base.pyramid_adds == 0 and r_base.n_partials == 2
    # TP off: 불타기가 발화(≥1) 하고 이 추세선에선 net-R 이 더 높음(승자 태우기)
    assert r_tpoff.pyramid_adds >= 1 and r_tpoff.n_partials == 0
    assert r_tpoff.net_r > r_base.net_r
