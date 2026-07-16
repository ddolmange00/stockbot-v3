# UPGRADE_CAMPAIGN — 자동매매 시스템 완성 캠페인 (owner 2026-07-17 취침 전 /loop 지시)

> **캠페인 SSOT.** 10분 크론 루프(세션 job 6ca8dcb2)가 매 회차 이 파일의 §진행 커서를 읽고 이어간다.
> 완료 정의 = §2 완료 게이트 전부 ✅ ("흠 하나 남지 않을 때까지").

## 0. Owner 지시 (2026-07-17 — 원문 요지)

1. 검수 브리핑의 **A급·B급 전부 보완** (S급은 "부족한거 없도록 완성"에 당연 포함 — 최우선).
2. 매매 철학에 맞게 **보강·수정·추가 전부 업그레이드** — 자동매매 시스템 완벽 완성까지.
3. 마지막 = **대시보드**: 진짜 트레이더가 보는 화면 수준(데이터 읽기 정확성 + 정보 표시 디테일).
4. **모델 라우팅**: Fable(lead) = 지휘·설계 검토만. 구현·검수·조사 = **opus/sonnet/grok/codex** 서브에이전트. Fable 토큰 최대 절약.
   - ⚠️ **codex 재승인(owner 2026-07-17, 이 캠페인 한정)**: 2026-06-28 ⛔Codex 규율을 owner가 이번 지시에서 검수 채널로 명시 호명해 뒤집음. `codex` CLI(`/opt/homebrew/bin/codex`) 직접 호출(Bash)로 사용 — `mcp__codex__*` MCP는 여전히 미사용. 고위험(order-path) 검수에 grok+codex 2채널 모델-독립 교차.
5. **기록**: 진행 과정을 flow_V2/에 제대로 기록. flow_V2 각 스테이지 폴더를 `goal.md`/`plan.md`/`research.md` 체계로(크립토 01_flow_V3 동형).
6. **trade/ 엔진 전수 검수·보완** — 합칠 것 합치고 분리할 것 분리, 하나하나 수정·보완까지.
7. 각 슬라이스 = **자료조사→설계→구현→검수→보완** (대충 금지·꼼꼼·풍부하게).
8. **북극성**: 공격형 고수익 — 핵심 = 매매 뼈대·포지션 관리 + 스캔 품질 → 정교한 시나리오 → **실제 트레이더 사고방식의 진입**. 크립토 01_flow_V3 정수(전략 1:1 시나리오·사건 기반 발화·구조 SL/TP·점수 차단 금지)가 의도 참조 SSOT.

## 1. 불가침 (캠페인이 못 넘는 선)

- ENABLE_TRADING/KIS 방화벽 · kill_switch · 발주 4중 방어 · SL raise-only · 1R 예산 · anti-martingale(계획 사다리만) · 손실 단타→스윙 전환 금지.
- shadow 모드 유지 — 실자본 점화는 owner 게이트(캠페인 밖).
- pytest 전 PASS + ruff 0 유지, 슬라이스 단위 커밋(미커밋 누적 금지).
- prior-first(measure-first 금지) · honest-None · 점수 하드차단 금지(무효화/결격만 차단).
- 크립토 anti-idea 원장(PLAN §8·04 Goal §16.7) 되살리기 금지: 무조건 돌파추격·제네릭 k×ATR SL·enter2 보간 기본화·K-of-N 합의·점수 검열·born_pct 라우팅·단일 confirm_mode.

## 2. 완료 게이트 (전부 ✅ = 캠페인 종료 → 크론 삭제 + PushNotification)

- [ ] G-A: 검수 findings S-1~3·A-1~7·B급 전부 해소(각 file:line 검증 + 테스트).
- [ ] G-B: trade/ 10계층(observe·levels·strategy·entry·risk·execute·manage·learn·infra·shared) 전수 3-part 검수(기존구현 검토→보완 발굴→설계 완성) + 구현·검수·보완 완료.
- [ ] G-C: flow_V2 스테이지 폴더 = goal/plan/research 체계 완비, 진행 기록 최신.
- [ ] G-D: 대시보드 = 트레이더 화면(시나리오 도면·포지션 R·레벨·발화 사유·deny 사유 표시 + 데이터 판독 정확성 검증).
- [ ] G-E: 전체 pytest PASS·ruff 0·커밋 clean·STATUS.md 커서 갱신.

## 3. Findings 등록부 (2026-07-17 검수 브리핑 — 해소 시 ✅+커밋)

| ID | 내용 | 근거 | 귀속 |
|---|---|---|---|
| S-1 | 발화 실권위=정적 터치(`price>=trigger`→IMMEDIATE 시장가). C1c 사건확증이 큐 상태만 전진, would_trigger 미연결(발주 권위 이원) | watcher.py:476-481·order_loop.py:3287·sq.py:796-799 | entry |
| S-2 | leg2 resting-limit = 가격 도달 무조건 체결 — SetupValidityGate(셋업 생존 재판정) 부재 = 붕괴 매수 | order_loop 사다리 경로 | entry |
| S-3 | TP 단일공장 — `_scenario_target` archetype 무분기(trail on/off 2택). M-book TP히트 0/7과 정합 | trade_plan.py:155-184 | strategy |
| A-1 | enter2 보간 2중 fallback(range_frac + ladder ATR) — 채택 비율 미측정 | scenario_intake.py:79-81·trade_plan.py:477-482 | strategy·entry |
| A-2 | generic 빌더 광범위 흡수("상위 N 대부분 generic" 주석 자인) — 1:1 매핑 위장 가능 | trade_plan.py:282-295 | strategy |
| A-3 | trigger 어휘 협소(touch/근접뿐) — rejection_wick·hold_N_bars·진짜 closed-bar 미구현 | grep 0건 | entry·observe |
| A-4 | 무효화 전부 장중가 근사 — 종가확정 무효화 부재 | invalidation.py:365-380 | entry |
| A-5 | min-floor 1.0×ATR 강제 — 크립토 기각 "min_sl floor 상향=순손실"과 충돌 소지 | trade_plan.py:218-221 | strategy·risk |
| A-6 | 돌파 vs 유지 라우팅 부재(레벨 접근 성격 판별 없음) | matrix 정적 테이블 | strategy·observe |
| A-7 | archetype 3종+generic — 크립토 S1~S9 대비 스윕·패턴·임펄스 기하 부재. 자본 2층(분배+split_reason) 부재 | strategy_spec.py | strategy |
| ✅ B-1 | matrix 죽은 사본 3필드 삭제 — 소비자 0 게이트 통과·grants byte-identical (`a1d61c5`) | matrix.py | strategy |
| ✅ B-2 | premarket_low honest de-declare — S07 trigger support-only(`0c9cc72`). 분봉 08:00 확장은 평일 KIS probe 게이트 | strategy_spec.py | observe |
| B-3 | 쿨다운 전역 고정 24h(style 무차별) | sq.py:88 | entry |
| B-4 | ~~라이브 OFF~~ **전제 stale 정정(W5)**: ENTRY_BAND_ADVANCE_ENABLED settings 기본 True(order_loop.py:7026)·wait_policy 실소비(sq.py:934) — verify-close 처분(라이브 shadow에서 3중 플래그 True 확인 후 종결) | order_loop.py:7026 | entry |
| B-5 | X-1 거래량 확증 fail-open(rvol 생산자 부재 시 통과) | entry_confirm.py:174 | entry·observe |

## 4. 웨이브 로드맵 (스테이지 = 검수·설계·구현 순서)

**W1 진입 급소** (S-1·S-2·A-3·A-4·B-5): entry 발화 권위 사건확증 재배선(order-path 최상 검수+grok/codex 교차) → leg2 ValidityGate → 사건 어휘 확장.
**W2 시나리오 정수** (S-3·A-1·A-2·A-5·A-7·B-1): strategy — TP archetype 분기·아키타입 카탈로그 확장·generic 축소·자본 2층·min-floor 재검.
**W3 스캔·레벨** (A-6·B-2): observe·levels — 돌파vs유지 접근성격 detector·미생산 소스 봉합·레벨 SSOT 검수.
**W4 관리·리스크**: manage(불타기 사건 기반·구조 트레일·21상황 충돌 매트릭스)·risk(하드블록 17종 정합 재검).
**W5 학습·인프라·잔여**: learn(귀속 키·deny 원장)·infra·execute·shared 전수 + B-3·B-4.
**W6 대시보드**: 트레이더 화면 재설계 + 데이터 판독 정확성 검증.
**각 스테이지 공통 3-part**: ①기존 구현 검토(file:line) ②보완 발굴(조사·크립토 정수 대조) ③설계 완성 → 구현 → 검수(opus/grok/codex) → 보완 → 커밋.

## 5. 모델 라우팅 (fable 토큰 절약 — owner 지시)

| 역할 | 채널 |
|---|---|
| 지휘·범위분해·설계 검토·최종판단 | Fable(lead) — 직접 구현 금지 |
| 자료조사·스테이지 검수·문서 초안 | Agent(researcher/general-purpose, model: opus) |
| 구현(명확한 계약 하) | Agent(coder, model: opus) · 대량 기계작업 = sonnet |
| 검수 1차 | code-reviewer/safety-auditor/quant-reviewer(opus 하한) |
| 모델-독립 교차(고위험·order-path) | grok(`invoke-grok`) + codex CLI(Bash 직접) |

## 6. 진행 커서 (매 회차 갱신 — 최신이 맨 위)

- **[iter-13] W2-S1 착수**: situation 직교 축(12전략 배정)+TP situation 분기(measured_move×3캡·opposite_band 신설·trail/nearest byte-parity)+S06 gate 충돌 해소(opus 가동). 병렬: W1-C1 보완+커밋·W5-I1 수복. 부수 과제=라이브 스탑 경로 실체 확인(W4 입력).
- **[iter-12] W1-C1 3채널 검수 합류 → 보완 가동**: grok-4.5+gpt-5.6-sol(교차)·safety-auditor 전부 완료 — S0/커밋차단급 0. 확정 보완 3건(F1 observe advance 순서 파리티=필수·SA-1 EVENT_DRIVEN 강등-라우팅 정렬=candidate_is_breakout 가드·SA-2 state_for 틱 memoize) 구현+커밋 위임(opus). F2=조건부 보존으로 계약 정정(geometry 결격 발화0=정당)·F3 TOCTOU=UNPROVEN 문서·F4/F5=무조치. W5-I1(14건 수복) 병렬 진행 중. 판정 상세=flow_V2/entry/plan.md.
- **[iter-11] W5 검수 완료 + ★baseline 정정**: "KIS 404 네트워크 플래키" = **오진**(mock transport 결정적 404) — 실체는 결정적 실패 14건(9=arm_r 0.75→0.35 stale 기대·2=marks arity·1=forecast-gate·2=격리 누수). iter-5의 "신규 실패 0" 게이트를 **W5-I1(전체 green 수복)**으로 대체. W5-I1 구현 가동(opus). B-4=전제 stale(라이브-ON)·verify-close. W5-L1/L2/L3·I2·E1 승인(plan.md 기록·E1은 runtime 안정 후). learn 전략 델타(AcceptanceSpec/DSR 부재)=owner 로드맵 후보. 합치기/분리: scan_runner 분리·rename 3건 승인·M-harness 처분=owner(§7 P-3).
- **[iter-10] W3-1/2 완료(B-2 해소) + 오염 의혹 규명**: `0c9cc72`(premarket de-declare)·`5feca55`(zone_width 하한 0.25ATR·보수 방향 골든 갱신). W3 코더가 제기한 "동시 에이전트 미커밋 오염"(models.py arm_r·surface_export marks)은 lead 직접 규명 결과 **오귀속** — 둘 다 캠페인 이전 커밋 코드(M-U9 등 세션8), working tree는 W1-C1 파일만 잔존. baseline 실패 12건 = 캠페인 이전부터 존재(KIS 404 라이브 의존·W2-S6 HEAD 대조 일치) → 목록화·오프라인 결정성 = W5 검수 과제로 기귀속. §3-J 존/스칼라 이중좌표 엣지 1건 = W3-5로 등록됨.
- **[iter-9] M-F1·M-F2 완료**: pyramid 이중 compute 제거(`ea23ecd`·byte-identical 증명·호출 1회 assert)·dead RR floor 돌파 면제 정합(`1af8575` — 삭제안은 rr_ratio 계약 실사용 확인으로 (b) 전환·근거 타당 판정). 스코프 190 passed·신규 실패 0·ruff clean. 가동 중: W1-C1 3채널 검수·W3-1/2 구현·W5 검수.
- **[iter-8] W1-C1 구현 완료 → 3채널 검수 가동**: 구현 보고 접수(224 신규 테스트·엔트리 회귀 468 passed·신규 실패 0·byte-parity 테스트 입증·style 파라미터 정합 보완 1건). 커밋 보류 상태로 safety-auditor + grok/codex 교차(전담 실행자 opus) 병렬 검수 중. 검수 통과 시 lead 최종판정→커밋. 잔여: 강등 실총량=매핑 커버리지(C1c-2 측정).
- **[iter-7] W5 검수 가동**: learn·execute·infra·shared 3-part(opus) 시작 — 귀속 키(engine vs situation)·deny 커버리지·first-hit EV 잔존·KIS 404 플래키 목록화·합치기/분리 후보 전수. 구현 3기(W1-C1·W3-1/2·M-F1/F2) 전부 진행 중(신규 테스트 c1c emission gate 관측). 전 스테이지 검수 커버 완료 예정 — 남은 조사 = W6 대시보드(구현 완료 후).
- **[iter-6] W4 설계 확정**: manage/risk 3-part 완료 — 상당 정합 판정(과차단 없음·승자보호 기구현). M-book 인과 = strategy 스탑배치+진입선별이 바인딩(manage 무죄). 즉시 슬라이스 M-F1(pyramid 이중compute)·M-F2(dead RR latent) 구현 가동(opus). M-L1/L3=W2 후, **M-L2(EOD 승자 EXIT_OR_REDUCE)=owner 정책 게이트 승인 대기 등재**, M-L4=승자 생성 후 defer. W2에 스탑배치 현행검증(swinglo10 vs S1 기작업) 슬라이스 추가 필요 — 다음 W2 구현 시 포함. 기록=flow_V2/manage/research.md.
- **[iter-5] W2-S6 완료(B-1 해소)** — `a1d61c5`, 타겟 54 passed·ruff clean·신규 실패 0. ⚠️ 전체 스위트 baseline 자체에 KIS 404 네트워크 플래키 12~13건 사전 존재(HEAD 동일 세트 확인) — 이후 슬라이스 판정은 "신규 실패 0" 기준, 해소 귀속=평일 실키 재가동. W3-1+W3-2 구현(opus)·W4 manage/risk 검수(opus) 가동. W1-C1 진행 중(4파일 수정 관측).
- **[iter-4] W3 설계 확정**: observe·levels 3-part 완료 — key_levels 생산자 전수표(premarket_low=구조적 MISSING·premarket_high=생산자 전무·분봉 필드=INTRADAY top20 게이팅)·B-5 정정(rvol 생산자 shadow 실재, 갭=transient None fail-open 정책)·존폭 하한 없음·터치횟수/spent-level 미구현. 슬라이스 W3-1~6 승인(plan.md 기록)·W3-7은 W1-C6 이관. W3-1 착수는 W2-S6 커밋 후(matrix 동시편집 회피). 구현 2기(W1-C1·W2-S6) 계속 진행 중.
- **[iter-3] W3 조사 가동**: W1-C1·W2-S6 구현 진행 중(무간섭 확인 — matrix.py 수정 관측). W3 observe·levels 3-part 검수(opus) 병렬 시작 — key_levels 생산자 전수표(선언↔실생산)·A-6 접근성격 detector·B-2/B-5 생산자 갭·분봉 버퍼 타당성. 다음: 구현 완료 → 3채널 검수.
- **[iter-2] W1·W2 설계 확정 + 구현 2기 가동**: W1 설계 C(하이브리드) lead 채택 — C1c 래치를 발주 권위로 승격·확증 전 IMMEDIATE→QUEUE 강등(발화 총량 보존)·강도 bypass(fail-closed)·SWING×BREAKOUT 한정. 슬라이스 W1-C1~C6 = flow_V2/entry/plan.md. W2 슬라이스 S1~S6 승인(S6 matrix 사본 삭제 먼저) = flow_V2/strategy/plan.md. 구현 중: W1-C1(opus·커밋 금지—3채널 검수 선행)·W2-S6(opus·독립 커밋). 다음: 구현 완료 시 safety-auditor+grok+codex 교차 검수.
- **[iter-1b] G-C 뼈대 완료**: flow_V2 11개 스테이지 폴더 goal/plan/research 32파일 생성(sonnet·기존 문서 무손상·git 확인). 실내용은 각 웨이브 검수가 채움. W1(S-1 설계조사)·W2(strategy 3-part) opus 2기 진행 중.
- **[iter-1 2026-07-17] 부트스트랩**: 크론 등록(6ca8dcb2)·본 SSOT 작성·findings 15건 등재. W1/W2 조사 웨이브 가동(opus×3: S-1 재배선 설계조사·entry 스테이지 검수·strategy 스테이지 검수) + flow_V2 goal/plan/research 뼈대 정비(sonnet). 다음: 조사 결과 lead 검토 → S-1 설계 확정.

## 7. Owner 승인 대기 (기상 후 확인 요청)

| # | 항목 | 사유 | 근거 |
|---|---|---|---|
| P-2 | **arm_r 0.75→0.35(M-U9·세션8 커밋) 거동 확인** — pre-TP1 BE arming이 크게 이르러짐(stop_hit↑·time_stop↓). 테스트는 새 거동으로 갱신하나(W5-I1), 전략적 타당성 + M-book 진단(TIME_STOP 5/7)이 stale baseline일 가능성 확인 요청 | 이미 커밋된 prior-first 변경의 사후 확인 | trade/manage/models.py:92·flow_V2/manage/plan.md §7 |
| P-3 | **M-harness 고아 체인 처분**(entry_selection_report+manage_resim ~898줄·소비자 0) — CLI 배선 vs 삭제 | 코드 자산 처분 판단 | flow_V2/learn/plan.md W5-L3 |
| P-1 | **M-L2: EOD 승자 EXIT_OR_REDUCE** — promote 불발 DAY winner의 15:19 전량컷을 부분청산+수익 잔량 오버나이트(1R 상한)로 완화 | 오버나이트 갭리스크 정책급 — 자율 범위 밖 판단. red line(손실 단타→스윙 금지)은 유지(수익 잔량만) | flow_V2/manage/research.md §W4 (크립토 #7/#13 EXIT_OR_REDUCE 정합·현행 eod_flatten.py:44 무조건 FULL_EXIT) |
