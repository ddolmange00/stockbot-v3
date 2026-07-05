# S05 모멘텀 추격 — emit 개방 + prior 구현 계획 (2026-07-05 설계 확정)

> 근거 = `../research/01_manage_priors.md`. R1-② 세 번째 실값. **S05는 emit 생산자 0**(실후보 0/405)이라
> 이 슬라이스 = 진입권한 개방(S02 b0977a8 동형) + prior 값이 한 몸(사문 선언 금지).

## 확정 값

```python
S05: stop_source="prior_high"              # _STOP_SOURCES += "prior_high"(실데이터 100% 가용)
     manage=ManageParams(tp1_r=1.5, tp1_fraction=0.5, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0)
     grade_risk_mult=None
```

| 항목 | 글로벌 | S05 | 근거(검증도) |
|---|---|---|---|
| tp1_r | 1.0 | **1.5** | "TP1 = 1.5~2R 절반" 실무 수렴 하단 [C·2출처] — tp2_r(2.0)>tp1_r 교차검증 통과 |
| tp1_fraction | 0.4 | **0.5** | scale half + 잔량 트레일 [C 수렴] |
| tp2_r/tp2_fraction/trail_r | 2.0/0.5/1.0 | 동일 | 차등 근거 없음(via-negativa)·저승률 러너 보존은 trail이 담당 |
| stop_source | None | **"prior_high"** | 돌파레벨 재이탈 = 논지 사망(invalidation `trigger_level_break_intraday` 정합)·구조 스톱 = prior_high−0.4ATR·S02 동결 가드(≥entry 미운반) 기커버 |

## emit 자격 게이트 (진입권한 개방 — 동커밋 필수)

- **위치**: `intraday_vote`(`engine/signals/enrich/intraday.py`) — ORB/RECLAIM과 대칭.
- **자격(분봉 자기완결)**: `above_vwap ∧ 세션 신고가 근접`(last_close ≥ session_high × (1−밴드), 밴드
  prior=1.0% — env/상수 노출·shadow 조정 ⑥). 세션 신고가 = 연속체결 정규세션 봉의 max(high)(기존
  `_regular_session_bars` 재사용·look-ahead 없음). RECLAIM과 배타 아님(둘 다 참이면 둘 다 emit —
  primary는 select_primary_playbook/style이 결정).
- **기하·품질은 기존 계층이 담당**(중복 게이트 금지): prior_high 트리거+3% cap = watcher ·
  rvol_confirm+vwap_control = activation. IBD +5% chase 금지는 3% cap이 이미 보수 집행.
- **firewall 핀 동커밋**: `test_entry_authority_firewall.py` — intraday_signals emits에
  INTRADAY_MOMENTUM_CHASE 추가(진입권한 부여 diff 가시화).

## 구현 명세 (동커밋 4점)

1. `intraday.py`: 자격 충족 시 `playbooks.append("INTRADAY_MOMENTUM_CHASE")` + votes 태그(기존
   TAG 어휘 확인 후 — 신설 필요 시 signal_unit_registry 등록 여부 확인·원칙 A).
2. `strategy_spec.py`: `_STOP_SOURCES` += "prior_high" · S05에 manage+stop_source(위 값).
3. `engine_registry.py`: intraday_signals `emits_playbooks`에 CHASE 추가(드리프트 가드 정합).
4. 테스트: ①자격 emit(신고가 근접+above_vwap → 승격 / 신고가 멀면 미승격 대칭) ②S05 override 사다리
   (+1.2R HOLD·+1.7R에서 50% — tp1 1.5R 차등 실증) ③stop 해석(prior_high) ④manage None 핀 갱신
   (others 7→6·예외 S02/S04/S05) ⑤firewall 핀 ⑥R2 동결 리터럴 무접촉 확인(trigger_chain 불변).

## 잔여 위험 → 귀속

| 위험 | 해소 | 귀속 |
|---|---|---|
| 값 미검증(tp1 1.5R·자격 밴드 1%) | shadow S05 cohort(n≥30 전 보류)·밴드는 emit 카운트 모니터 | 11 plan §④ 환류 |
| 확장도×RR 악화 정량 부재 | shadow 확장도(진입가/트리거−1)×net-R 회귀 | 11 plan 환류 |
| VI 완충 게이트 부재(기준가 +8~9% 추격) | 구조 도출 임계 — 진입 게이트 슬라이스 별도(문헌 아님 정직) | 13 plan 백로그 |
| scenario target 빈곤(rr=None 다발 가능) | shadow rr=None 비율 측정 → target 후보 체인 개선 | 13 plan 백로그 |
| 클라이맥스 부분익절 가속 미표현 | fade 감지 = §6 동적청산 Stage | system_flow_map §6 ◻ |
| TAG_INTRADAY_MOMENTUM_CHASE signal_unit_registry 미등록(검수 MINOR — tag lift 미측정) | 의도적 기각: 선례(TAG_INTRADAY_ORB_RANGE) 정합·counts 연쇄 회피. 밴드 튜닝 근거가 부족해지면 등록 슬라이스 | 13 plan 백로그(intraday 태그 일괄 등록 검토) |
| 세션 윈도우 비대칭(CHASE=15:30 포함 vs ORB=15:20 연속체결)(검수 MINOR) | 실효 무해(장후 진입은 세션 게이트 차단) — 형제 게이트 통일은 intraday 정리 슬라이스 | 13 plan 백로그 |
| 혼합 후보 스윙우선 확장(재검 informational — NEAR 패턴 SWING emit + 인트라데이 셋업 후보가 union 파생으로 DAY→SWING 재분류·스윙우선 방침 정합) | shadow에서 재분류 비율·S05 cohort 순도 관찰 | 13 plan §9.7 확인 합류 |

## 검수 결과 (2026-07-05)
- v3-quant **FAIL 적발 → 근본 수정 → 재검**: **MAJOR = F2 style-flip 채널**(확장 스윙 돌파주는
  candidate_types 에서 SWING 탈락 → CHASE(idx3<SWING idx4)가 raw [0] 선점 → style DAY 플립 → F2 가드
  우회·eod_flatten 탈취 재생산 — 실행 재현). **근본 수정 = style/eligible_sleeves 파생을 union 기반**
  (types+playbooks 전체·위치 무관 — emit 집합 확장에 불변)으로 전환 + 플립 회귀 테스트
  (`test_style_union_immune_to_forward_playbook_insertion`). 구 F2 테스트의 "DAY 대조" 픽스처가 플립
  형상을 byte-identical 로 박제하고 있었음 → 순수 DAY 형상으로 정직화.
- MINOR 2건 = 위 표 귀속. self-reviewed, no cross-model.

## 진행
- [x] research 2트랙 → 01_manage_priors.md
- [x] 구현(4점 동커밋: emit 게이트·화이트리스트+레지스트리·registry emits·firewall 핀 — coder 위임)
- [x] 검수 FAIL→union 근본수정→수정분 재검(아래) — pytest 4892→4897·ruff clean
- [ ] result.md = shadow 성과 후
