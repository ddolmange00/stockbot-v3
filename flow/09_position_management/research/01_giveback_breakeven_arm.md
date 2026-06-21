# flow/09 giveback 보호 (MFE-armed breakeven stop) — 자료조사

> time-stop과 짝: time-stop=안 움직인 죽은 돈 청산, **이것=움직였다 되돌린 winner 보호**. time-stop 작업 중
> Codex 자문 #1·deep-review가 공통으로 짚은 giveback 갭(out-of-scope로 명시했던 별도 governor)을 채운다.

## 갭 (실코드 검증)
- 현 stop 체인: `protective stop(price≤current_stop→FULL_EXIT) > TP1(BE) > TP2(trail start) > RUNNER trail`
  (`position_manager.py:7`·:72). **INITIAL_RISK(TP1 전)에선 stop이 절대 안 올라감** — breakeven은 TP1에서만
  (`position_manager.py:89` `breakeven_stop`), trail은 RUNNER에서만(`stop_manager.py` trail_stop).
- 결과: +0.9R(MFE 0.9R, TP1=1R 직전)까지 갔다 되돌리면 stop은 여전히 entry-R → **+0.9R 포지션이 -1R 손실로**
  (1.9R swing) 무방비. "winner를 loser로 만들지 마라"(architecture.md SL 올릴-수만) 위반의 구멍.
- **측정 primitive는 있으나 레버 부재**(원칙 E): `trade_attribution.py:256` `giveback_r = mfe_r - realized_r`
  (peak 대비 R 되돌림)·`etd_pct`(giveback off high)는 측정만. 보호 governor 부재 확인(grep: arm/giveback/
  breakeven-arm 0건).

## 방법론 (Codex GPT-5.5 xhigh 자문 thread 019ee916 + 맹신 금지 코드 대조)
- **⚠️ breakeven stop은 보편적 선(善)이 아님(중요·정직)**: Kaminski & Lo — random-walk서 단순 stop-loss는
  기대수익을 **낮춤**; momentum/trend 존재 시에만 가치. Han/Zhou/Zhu — momentum crash 완화엔 stop-loss 유효
  가능. Zambelli — stop threshold는 관행적 임의설정 多, drawdown 분포 기반이어야. → **이 substrate는 "측정
  도구"**: forward cohort가 net expectancy **개선을 입증해야만** live(원칙 G·principles.md:116). 입증 못 하면
  켜지 않는다(만들고 default off로 묵히는 게 아니라, SHADOW 측정은 켜되 live action은 측정 통과까지 보류).
- **아키텍처 정합(architecture.md:55 대조 TRUE)**: long stop을 `raise_only`로 올리기만 → #1(SL 확대 금지)·
  #2(올릴 수만)·#3(SL폭 좁아짐→수량축소 트리거 없음)·#4-5(물타기/평단조작 무관) 전부 정합.
- **위치=stop_manager.py(TRUE)**: 순수 stop geometry(raise_only/breakeven_stop/trail_stop 같은 계열). time_stop.py는
  state/bars/MFE→exit 여부 decider라 성격 다름. float 반환(caller가 `>current_stop` 비교해 TIGHTEN_SL/HOLD 판정,
  trail_stop 패턴 `position_manager.py:113`).

## 설계 (Codex 채택, 각 사실+V3적합 2단계)
- **함수**: `arm_breakeven_stop(current_stop, entry_price, per_share_risk, mfe_r, arm_r, lock_r=0.0) -> float`
  — `mfe_r >= arm_r`면 candidate = entry + lock_r·R, `raise_only` 클램프; 아니면 current_stop(no-op).
  lock_r=0→breakeven, 0<lock_r≤arm_r→부분 이익 lock.
- **edge(원칙 H, Codex)**: mfe_r None→no-op(데이터 부재로 stop 올리면 안 됨)·mfe_r bool/음수/non-finite→
  fail-loud(MFE≥0 불변 `trade_attribution.py:50`[mfe_r 필드 ">= 0"]·:78[MFE=max(0,…)])·arm_r≤0/non-finite→reject(footgun: arm_r=0=진입직후 항상 BE)·
  lock_r<0→reject(partial-loss lock 됨)·lock_r>arm_r→reject(관측 MFE보다 높은 stop 후보).
- **wiring 제약(attended·order-path)**: ①`0≤lock_r≤arm_r<tp1_r` 강제(lock_r≥tp1_r면 TP1 partial 대신 full
  stop exit 선점) ②순서: protective(current_stop) > armed_stop 체크 > TP1 partial > raise면 TIGHTEN_SL
  (enum 존재 models.py:48·order_loop:1043 in-place 무브로커) ③**live rollout=신규 포지션 한정**(기존 보유분
  소급 arm은 첫 tick 대량 exit) ④inclusive high-water로 mfe_r 산출.

## 고수익 최종형 (Codex #6·forward 비교 후보 — 이번 슬라이스 아님)
arm_breakeven_stop은 **최소 누수차단 primitive**. high-return 최종형은 같은 trade_journal cohort에서 3 정책
SHADOW 비교 후 채택: ①BE-lock(이번) ②MFE-giveback trail(arm 후 `entry+max(lock_r, mfe_r-giveback_r)·R`)
③ATR/Chandelier(`high_water - k·ATR`, 변동성 큰 종목 multiplier↑로 whipsaw↓·추세 더 탐). 이번엔 ①만 구현,
②③은 plan에 후보로 박음.

## 검수 경로
- ollama 웹서치 불발(OLLAMA_API_KEY 부재). Codex gpt-5.5 xhigh 방법론(thread 019ee916·맹신금지 코드대조 전건 TRUE)
  + 구현 후 Codex 코드 적대검수 + ultracode Workflow deep-review(둘 다·internal_review §3).
