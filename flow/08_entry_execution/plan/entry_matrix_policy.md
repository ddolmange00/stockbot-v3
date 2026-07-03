# 진입 정책 설계 노트 — 확신도×과열도 매트릭스 + 단타/스윙 차별화

> **상태: 박제(설계 메모)·미배선.** order-path(watcher/entry_decider/order_loop) 수정 = attended + 봇 가동 게이트라
> 아직 구현 전. 그때 작업할 때 참고. 임계값은 prior-first(이론 prior로 시작·SHADOW 측정으로 조정·손추측 금지·0.49 AUC 함정).
> 검증일 2026-06-22(실코드 grep/Read). 06 activation/watch + 08 entry에 걸침.
>
> ⚠️ **부분 추월(2026-07-03 R0 정정)**: 이 메모의 일부 실측(스톱 소스 부재·chase 고정)은 이후
> `flow/13_strategies` 구현이 해소 — 구조 스톱 훅(D0 `8f030e1`, `StrategySpec.stop_source`)·graded
> conviction 사이징(S00 P2, "확신도" 축의 첫 실구현). **잔여 골자(확신도×과열도 매트릭스 배선, AB-0009)는
> 유효**하되, 착수 시 R-트랙 L1 계약(`docs/phases_detail.md` §R) 위에서 — 2026-06-22 실측 수치는 재검증 후 사용.

---

## A. 대표님 프레임워크 (목표)

진입은 **확신도(Thesis Strength) × 과열도(Extension)** 2축 교차로 결정:
- 확신도 高 × 과열도 低 → **즉시 진입**(시초/돌파 추격 OK — "좋은 종목은 비싸도 더 비싸진다")
- 확신도 高 × 과열도 高 → **눌림 대기**(VWAP/지지선 풀백 지정가)
- 확신도 低 → **패스**(관찰만)

추가 분기: Gap 밴드(+5~15% 즉시 가능 / +15~30% 눌림 / +40% 관찰만)·시장 레짐(강세=즉시 / 약세=눌림 확인).
핵심 = "기회 놓침(FOMO) vs 고점 추격 위험" 중 어느 쪽이 큰가를 확신도×과열도로 정량 분리.

## B. 현 코드 실태 (검증된 사실 — 파일:라인)

### ✅ "눌림 vs 즉시" 메커니즘은 실재
- `engine/activation/watch/watcher.py:188-234` — TriggerIntent 분기
  - 돌파형 `_breakout`: 가격<트리거→WATCH / ≤트리거×1.03(×1.005)→IMMEDIATE / 그 위→QUEUE(눌림 대기)
  - 눌림형 `_pullback`: <anchor→WATCH / ≤anchor×1.01→PULLBACK_LIMIT(지정가) / ≤×1.03→QUEUE / 그 위→WATCH(추격 포기)
- 진입 액션: `engine/entry/entry_decider.py:14-18` (WATCH_TRIGGER/QUEUE_PULLBACK/ENTER_LIMIT_PULLBACK/ENTER_NOW)

### ⚠️ 과열도 축 = 부분만 (고정 %, 확신도 무관)
- 분기 입력 = "현재가가 트리거에서 몇 % 위인가" — `watcher.py:64` `chase_cap_pct=3.0`(고정). 모든 종목 동일.
- ❌ `do_not_chase_above`(종목별 추격 상한가) = **DEAD CODE**: `thesis_classifier.py:171,299,323` 계산 →
  `candidate_writer.py:299` 기록 → `candidate_schema.py:680` 검증. **그러나 watcher/entry/order_loop 소비처 0**(grep 확정).
- ❌ Gap 밴드 분기 = 부재: `gap_pct`는 specialist vote만(gapup_continuation/gapdown), activation/entry/order_loop grep 0건.
- ❌ extension 비례 사이즈 축소 = 부재(3% 넘으면 binary QUEUE, 점진 없음).

### ❌ 확신도 축 = 진입 게이트에 미배선
- `thesis_type`(11종)·`expected_path` 계산됨(`thesis_classifier.py:283`)이나 **trade-inert**(진입/랭킹 미사용·family={}).
- `context_score = intraday_potential_score = swing_context_score = 전부 같은 scout_score`(`candidate_ranker.py:229-231`) —
  분리된 필드지만 동일 값. "확신도" 정량화 아님(RVOL+레벨근접 scout_score일 뿐).
- 진입 = binary activation(PASS/FAIL). 강한 thesis도 약한 것과 같은 속도로 진입.

### ⚠️ 시장 레짐 분기 = 의도적 제거(2026-06-13 정책)
- `activation_policy.py:19-25` — regime은 hard gate 아님·soft penalty(regime_weak 15pt)만. 강세/약세→즉시/눌림 hard 분기 없음.

## C. 갭 요약

| 매트릭스 셀 | 설계 요구 | 현 코드 |
|---|---|---|
| 확신도高×과열도低→즉시 | thesis 강하면 시초 추격 | watcher 가격≤트리거×1.03이면 IMMEDIATE (**thesis 입력 없음**) |
| 확신도高×과열도高→눌림 | thesis 강+많이오름→풀백 | watcher 트리거×1.03 초과면 QUEUE (**확신도 무관·고정%**) |
| 확신도低→패스 | 약하면 관찰만 | binary activation. **thesis strength 게이트 없음** |

근본: scanner는 thesis_type·scenario·do_not_chase_above까지 산출·기록(substrate+plumbing 완비). **빠진 건 trader-side가 그걸 읽어 분기에 넣는 배선뿐.** thesis 의도적 inert + order-path attended 후순위의 귀결.

## D. 배선 위치 (구현 시)
1. 확신도→watcher: thesis_type/strength를 `chase_cap_pct`에 연결(강한=넓은 추격 허용, 약한=좁게/눌림만). `watcher.py:192,222`.
2. `do_not_chase_above` 활성화: watcher가 종목별 상한 실소비(dead code 해소·가장 작고 즉효). `watcher.py:194`·`order_loop.py:~1929` 전달.
3. Gap/extension을 분기 입력으로: `watcher` gap_pct 입력·밴드 분기. `entry_decider` 액션 fork.

## E. 게이트 (선결)
- order-path → **봇 가동 결정 + attended 필수**(order_tick=attended 후순위). /codex-safety+/codex-redteam 의무.
- 임계값(확신도 컷·gap 경계·chase 폭)=손추측 금지→**이론 prior로 시작·SHADOW forward 측정으로 조정**(prior-first).

---

## F. 단타(DAY)/스윙(SWING) 차별화 실태 (질문 체크 결과)

### ✅ 전략(playbook·활성화 조건·진입 geometry)는 candidate_type별로 진짜 다름
- 활성화 조건: `activation_policy.py:48-63` — INTRADAY_ORB→(orb_hold,rvol_confirm) / INTRADAY_VWAP→(vwap_control) /
  SWING_BREAKOUT→(level_respect,rvol_confirm) / SWING_PULLBACK→(level_respect) / SWING_PULLBACK_BUY→rvol_confirm 금지(oversold).
- 진입 geometry/playbook: `thesis_classifier.py:37-62` — INTRADAY_ORB→breakout(orb_high) / SWING_BREAKOUT→breakout(resistance,prior_high) /
  INTRADAY_VWAP_RECLAIM→reclaim(vwap) / SWING_PULLBACK_BUY→pullback(support).
- 분류 기준: `candidate_type_classifier.py:26-28` — vwap_tolerance(INTRADAY_VWAP·분봉) vs near_level_atr(SWING_BREAKOUT) vs level_proximity(SWING_PULLBACK).

### ⚠️ 데이터 소스 = 부분 차별화
- 긴 TF(일봉+주봉) 지지: `htf_support.py`(SWING/하락장 accumulate용·aggregate_weekly). VWAP=분봉축(INTRADAY).
- 단 "DAY=분봉 풀스택 / SWING=일·주봉 풀스택" 같은 체계적 데이터 풀 분리는 아님 — type별 신호가 각자 필요 TF를 씀.

### ❌ style(DAY/SWING) 상위 축의 보유기간/청산 차별화 = scanner 메타만, trader-side 미배선
- `STYLES={DAY,SWING}`(`candidate_schema.py:93`). style 도출=`thesis_classifier.py:320`, 기록=`candidate_writer.py:296`.
- **그러나 trader-side(order_loop/watcher/time_stop)에서 style 소비처 0**(grep) — DAY/SWING별 다른 보유기간·청산(예: DAY=장마감 SESSION_FORCED_FLAT,
  SWING=수일 보유)이 진입·관리에 차별 배선 안 됨. `trade_journal.py:69` SESSION_FORCED_FLAT(DAY 청산)은 taxonomy로만 존재.

### ❌ 점수 차별화 = 없음
- intraday_potential_score·swing_context_score가 분리 필드지만 **둘 다 scout_score 동일값**(`candidate_ranker.py:229-231`). 단타용/스윙용 별도 스코어링 미구현(inert).

### 종합
- **전략 차별화(candidate_type 단위)는 실재** — ORB/VWAP/breakout/pullback이 각자 다른 활성화·진입 geometry.
- **단 상위 "DAY vs SWING" 축의 (a) 데이터 풀 분리 (b) 보유기간/청산 정책 차별 (c) 점수 차별은 부분/미배선.**
- → 확신도×과열도 매트릭스 배선과 같은 트랙(AB-0009)에서 함께: candidate_type/style을 진입·관리·청산 분기에 실제 연결.
