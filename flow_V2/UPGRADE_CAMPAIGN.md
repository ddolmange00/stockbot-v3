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
- 병렬 커밋 규율(iter-18 사고 후 강제): `git add` 후 별도 commit 금지 — **`git commit -o <명시 pathspec>` 단일 원자 커밋만**(공유 stage 경쟁으로 타 에이전트 파일 혼입 방지).
- prior-first(measure-first 금지) · honest-None · 점수 하드차단 금지(무효화/결격만 차단).
- 크립토 anti-idea 원장(PLAN §8·04 Goal §16.7) 되살리기 금지: 무조건 돌파추격·제네릭 k×ATR SL·enter2 보간 기본화·K-of-N 합의·점수 검열·born_pct 라우팅·단일 confirm_mode.

## 2. 완료 게이트 (전부 ✅ = 캠페인 종료 → 크론 삭제 + PushNotification)

- [x] G-A: findings 15건 전부 처리 — 14 해소 + A-2(축소 실행만 평일 실측 게이트·계측 배선 완료). §3 등록부.
- [x] G-B: 10계층 3-part 검수 + 구현·검수·보완 완료(W1~W5 전 웨이브·합치기/분리 포함 — scan_runner 분리·rename 3건·enter2/leg2 SSOT 통합).
- [x] G-C: 스테이지 goal/plan/research 체계 + 진행 기록 최신(iter-1~52).
- [x] G-D: W6-S1~S5 전부(도면·R/MFE/MAE·stale·situation·퍼널·deny 사유·cohort·SL 발산 감시 + 판독 정직화).
- [x] G-E: qa 종합 검증 PASS(iter-52) — 11386 passed/0 failed·ruff 0·import 10/10·boot guard 60/60·안전 불변식 diff 0(리네임 제외)·커밋 clean.

**캠페인 완료 선언(2026-07-17)**: 오프라인 범위 완주. 잔여 = ①평일 shadow 실측 게이트 항목(각 plan.md 등재 — prior 보정·A-2 축소·매핑 커버리지 C1c-2 등) ②owner 승인 대기 P-1~P-5(§7) ③라이브 점화 전 Grok 교차(internal_review §8·attended 체크리스트). 어떤 위험도 소유 트랙 없이 떠 있지 않음.

## 3. Findings 등록부 (2026-07-17 검수 브리핑 — 해소 시 ✅+커밋)

| ID | 내용 | 근거 | 귀속 |
|---|---|---|---|
| ✅ S-1 | 발화 강등 브리지(`84bd227`) — C1c 래치=emission 권위 승격·미확증 SWING 정렬돌파 IMMEDIATE→QUEUE(사다리)·강도 bypass fail-closed·3채널 검수(grok-4.5/gpt-5.6-sol/safety-auditor)+보완 3건(파리티 순서·EVENT_DRIVEN 정렬·틱 memoize). 전체 스위트 11115 passed/0 failed | watcher.py·order_loop.py | entry |
| ✅ S-2 | leg2 SetupValidityGate(`41492f2`) — pre-touch 셋업 사망 arm 철회(A안)+사유 재라벨(B안)·fill-before-stop 불변식 보존·F2 복합키 수정·3채널(safety-auditor+grok-4.5+codex). 완료 정의 = 대기 중 철회+체결분 정직 기록(붕괴 crash-fill 잔존 = resting 물리·측정 무결성) | order_loop·shadow_lifecycle | entry |
| ✅ S-3 | situation 축(8종·11전략)+TP 분기(measured_move×3캡·opposite_band)+S06 gate 자기충돌 해소(`ab74a49`) — 변경 3전략만·8전략 byte-identical 기계강제 | trade_plan.py | strategy |
| ✅ A-1 | enter2 단일 resolver 통합(`608bb1a`) — resolve_leg2 공유·retrace=deepening cap 보존·byte-identical 증명·entry2_by_source 상시 계측(채택 비율 shadow 자동 축적) | trade_plan.py·scenario_intake.py | strategy·entry |
| 🔶 A-2 | 점유율 계측 배선(`d70bc39` — scenario basis 분포 scan_complete 집계). 축소 실행 = 평일 실측 게이트(점유율 확인 후 playbook 커버리지 확대) | scan_orchestrator.py | strategy |
| ✅ A-3 | 확정 분봉 사건 어휘(`57eae92` — touched AND hold_above_n_bars·rejection_wick·forming 승격 차단·armed 한정 fetch 공유·auditor 보완 2건 반영·폴백 byte-identical) | retest.py·kis_indicator_feed.py | entry·observe |
| ✅ A-4 | RETEST_ARMED 종가확정 하방 무효화→ABORTED(`d56f1c1` — decide_support_lost DOWN 미러·terminal evict 결함 동반 수정) | retest.py·scenario_queue.py | entry |
| ✅ A-5 | min-floor style split 완결(`2319a6b`+`3140eb0` — DAY 0.5/SWING 1.0·표시↔실행 파리티 폐쇄·1R 불변·발주 게이트 무접촉 확인·prior=shadow 보정) | trade_plan.py·risk_sizer.py·runtime | strategy·risk |
| ✅ A-6 | 접근성격 soft 라우팅(`dc60621` — 4축 binary 분기표·BREAK/HOLD 재정렬(grant 확대 0)·CONFLICT=좁은 결격+deny 원장·NEUTRAL byte-parity·임계 prior env). 임계 보정 = 평일 shadow | approach_router.py | strategy·observe |
| ✅ A-7 | situation 8종(`ab74a49`)+자본 2층(`6f99a17`)+콜러 wiring 실발화(`ffc0e91`)+사건 어휘(A-3 병합분 `57eae92`) 완결. pullback clamp=P-5 owner 대기·prior 보정=평일 shadow | strategy_spec.py·trade_plan.py | strategy |
| ✅ B-1 | matrix 죽은 사본 3필드 삭제 — 소비자 0 게이트 통과·grants byte-identical (`a1d61c5`) | matrix.py | strategy |
| ✅ B-2 | premarket_low honest de-declare — S07 trigger support-only(`0c9cc72`). 분봉 08:00 확장은 평일 KIS probe 게이트 | strategy_spec.py | observe |
| ✅ B-3 | 쿨다운 style-aware(`c8b7a7e` — DAY 6h/SWING 24h prior·구키 폴백·shadow 보정 lock) | scenario_queue.py | entry |
| ✅ B-4 | verify-close 완료(iter-34 lead 정적 검증) — ENTRY_BAND_ADVANCE_ENABLED 기본 True(order:7102·observe:2945) → use_entry_gate_profile=True(:2498)·wait_enabled=True(:2946→2499) 라이브 전파 확인. wait_policy 실소비 확정(finding 전제 자체가 stale이었음) | observe_loop.py:2498 | entry |
| ✅ B-5 | rvol_unavailable 계측 배선+fail-open 존치 근거 lock(`81969cc`) — hold 승격은 평일 None 빈도 실측 후 재론(게이트 명시) | entry_confirm.py | entry·observe |

## 4. 웨이브 로드맵 (스테이지 = 검수·설계·구현 순서)

**W1 진입 급소** (S-1·S-2·A-3·A-4·B-5): entry 발화 권위 사건확증 재배선(order-path 최상 검수+grok/codex 교차) → leg2 ValidityGate → 사건 어휘 확장.
**W2 시나리오 정수** (S-3·A-1·A-2·A-5·A-7·B-1): strategy — TP archetype 분기·아키타입 카탈로그 확장·generic 축소·자본 2층·min-floor 재검.
**W3 스캔·레벨** (A-6·B-2): observe·levels — 돌파vs유지 접근성격 detector·미생산 소스 봉합·레벨 SSOT 검수.
**W4 관리·리스크**: manage(불타기 사건 기반·구조 트레일·21상황 충돌 매트릭스)·risk(하드블록 17종 정합 재검).
**W5 학습·인프라·잔여**: learn(귀속 키·deny 원장)·infra·execute·shared 전수 + B-3·B-4.
**W6 대시보드**: 트레이더 화면 재설계 + 데이터 판독 정확성 검증.
**W7 실가동 정합 (owner 2026-07-17 오후 "루프로 현문제점 싹 해결" — 07-17 장중 실관측 발견)**: 시나리오 생성·워치 큐레이션이
스캔 슬롯에만 묶인 반쪽 배선을 사건 기반으로 완결. 실측 근거 = 07-17 실가동: 워치 활성 86 중 시나리오 24뿐·CLOSE 70후보 중
no_stop_level 등 21 스킵+쿨다운 34 차단·시나리오 무효화→워치 삭제 배선 0(remove 호출자 전수 = 스캔시점+discord 수동뿐).
- **W7-1a re-intake 패스**: runner 주기 스레드(REINTAKE_INTERVAL_MIN, 기본 5분)+부팅 1회 — 당일 최신 후보 파일을 재읽어
  큐 밖(비활성·비쿨다운) 후보를 `scenarios_from_candidates` 재변환→멱등 enqueue. ScenarioRecord `origin`(scan|watchlist —
  구현 확정 도메인·재산출 provenance 는 W7-1b 에서 별도 마커) 필드 신설(from_dict 기본 scan·영속 하위호환). 신규 데이터 fetch 0(파일 좌표 재시도만 — 쿨다운 해제·퇴출 재적재·부팅 복구 커버).
- **W7-1b 장중 stop 재산출(설계 선행)**: no_stop_level 후보의 scenario_stop 을 intraday_swing_low 프로듀서(S-U1)+분봉으로
  장중 재산출 — researcher 설계 후 슬라이스 확정(rate 예산·look-ahead-safe 검증 동반).
- **W7-2 무효화→워치 강등**: 시나리오 ABORTED(무효화 사유) 전이를 `evaluate_removal` 신규 사유(`scenario_invalidated:<detail>`)로
  배선 — 워치리스트 파이프 "승격↔강등" 완결(현행은 block_risk/stale 만).
- **W7-3 2-lane 표시**: origin 축으로 surface_export·dashboard 시나리오 섹션 분리("오늘 스캔 후보 실시간 시나리오" /
  "워치리스트 매매 시나리오") — owner 지시 형식.
- (owner-only, 코드 밖) **P-0**: 고장 러너 재기동 + 주 키 prod 전환+ENABLE_TRADING=false 결정(§7).
- **W7 잔여위험 등재(§B — 검수발·해소 귀속 명시)**: ①**S3 latent(W7-1a 검수 MERGE-OK 부속)**: enqueue pre-position
  좌표-refresh 가 `rewrite_preentry` raise-only 상향을 되돌림(scan re-enqueue 선재 패턴·re-intake 5분 cadence 증폭·
  다음 observe 틱 재상향 = 노출창 수초·1R/anti-martingale 무위반) — 해소 = S5 candidate_view 좌표 소유권 정리 시
  "enqueue 좌표-refresh vs rewrite_preentry raise-only" 충돌을 함께 닫는다(귀속: 본 W7 후속 슬라이스). ②NIT 4(W7-1a):
  DATA_STATE_DIR 해석 헬퍼 통일·flock degraded 2-writer 테스트·intake_summary 로그 재방출 노이즈(durable 미오염 확인)·
  재-intake 영속 실패 관측성. ③NIT 2(W7-3): offline lane blank_reason passthrough·워치 lane blank 문구. ④**S3(W7-2 검수)**:
  워치 강등이 심볼 단위(WatchlistRecord 에 playbook 축 없음) — 한 셋업 abort 가 같은 심볼의 다른 살아있는 셋업까지 워치에서
  제거(trade-inert: 진입 후보는 큐 소싱이라 잔존 시나리오 평가 지속·다음 스캔 재등록 가능) — 해소 = 워치리스트 per-setup 축
  도입 시 함께(귀속: W7 후속). W7-2 검수의 락 경합·on_date tz 2건은 보완으로 즉시 수정(잔여 아님). ⑤**S2 운영결함
  (07-17 15:40 실측)**: retention 로그 프루닝(18098c7)이 **가동 중 프로세스가 열어둔 logs/trade_runner.log 를 삭제**
  (14:42 스윕·lsof 실증 — 프로세스는 고아 inode 에 계속 write) → 장애 진단 관측 완전 유실. 해소 = 프루닝이 활성 로그
  (당일/열린 파일)를 제외하도록 수정(귀속: W7 polish 슬라이스). ⑥**MINOR 4(W7-1b 검수 `0b88666`)**: (a)coord_source
  contract-lie — rescue 적재 후 scan re-enqueue 시 좌표는 scan-fresh 인데 라벨은 intraday_rescue 잔존(측정 코호트 오염
  소지·발주 무영향) — 해소 = 병합 시 incoming coord_source 채택 재설계 or 측정 소비 전 계약 정리(귀속: W7 polish·측정
  소비 배선 전 필수) (b)entry2 무효화 후 plan_risk_krw/plan_qty_leg1 과대 잔존(보수 방향·EB-5 skip 실코드 확인) — 워치
  per-setup 축과 함께 (c)quote 미구성 prod 가동 시 지표 fetch 가 main 키 rate 소비(현 env 는 quote 구성됨 — 문서화만)
  (d)픽스처 피드-빌드 부작용 = 전체 pytest exit=0 실측으로 폐쇄. NIT 는 W7 마감 polish 슬라이스에서 일괄 처리 또는
  정당 사유와 함께 기각 기록.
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

- **[W7-iter-2 2026-07-17 저녁 — W7 코드 완주]** 슬라이스 5종 전부 커밋: W7-1a(`9f72d48` re-intake+origin)·W7-3(`c6c3d98`
  2-lane)·W7-2(`6658b55` 무효화→워치 강등)·W7-1b+게이트+버그픽스(`0b88666` rescue·지표 피드 prod 허용·rewrite_preentry
  기하 정합). 검수 = code-reviewer 4회 전부 MERGE-OK(S0/S1 0)·needs-run lead 실측 폐쇄. 최종 게이트 = 전체 pytest
  exit=0(100%·FAILED 0)·ruff 전 스코프 0·tree clean. **운영**: owner 가 주 키 실전(prod) 조회 전용 전환(계좌끝 58·
  ENABLE_TRADING=false — KIS 모의서버 장애 회피)·재기동 후 관찰 패스 정상(observe_pass_failed 0)·re-intake 실동작
  (41 attempted/9 updated)·라이브 표면화 버그(rewrite entry2 불변식) 당일 발견→수정→커밋. 잔여 = §4 W7 잔여위험
  ①~⑥(polish 슬라이스)·W7-1b rescue 실효율 평일 실측·P-0 모의서버 복구 시 롤백 여부(owner). verdict =
  self-reviewed, no cross-model(발주 무접촉 — Grok/codex 는 라이브 점화 게이트 예약).
- **[W7-iter-1 2026-07-17 오후] 캠페인 재개(owner "루프로 현문제점 싹 해결")**: W7 실가동 정합 웨이브 등재(§4) — 07-17 장중
  실관측 6갭(boot/장중 re-intake 부재·무효화→워치 삭제 부재·2-lane 미분리·no_stop_level 재산출 부재·잔고폴 장애 전파)을
  슬라이스화. 가동: W7-1a coder(opus·origin+re-intake 패스) + W7-1b researcher(설계) 병렬 → 착지 후 W7-2∥W7-3.
  P-0(러너 재기동·prod 키 전환)=owner 실행 대기 유지. baseline = iter-52 커밋 상태 11386/0.
- **[iter-52 — 종료] G-E PASS·캠페인 완주**: qa 종합 검증 PASS(커밋 상태 11386/0·ruff 0·boot guard green·안전 불변식 무접촉 확인). qa 발견이슈 2건 = lead 기확인(codex=owner 재승인 채널·M-F2=dormant 확인). 완료 게이트 5종 전부 ✅ — 크론 삭제·owner 푸시. 총 40커밋·order-path 2건 3채널 교차(grok-4.5+codex)·검수발 실결함 수정 다수(F2 심볼붕괴·S2 터치 소실·파리티 역전 등).
- **[iter-51] 구현 전 슬라이스 완료 → G-E 종합 검증 가동**: W5-E1 rename(`946b1a2` — 24파일 import 갱신·이력 보존·manifest 무결)·W5-L2b deny 확장(`ce82eb3` — arm/plan/retest 15게이트)·11386 passed/0 failed. 잔여 owner 판단 = _finalize_ladder_plan deny 계측 확대(plan.md 등재). qa 에이전트로 커밋 상태 종합 검증(pytest·ruff·import·boot guard·안전 불변식 diff 대조) 가동 — 통과 시 캠페인 종료 절차(문서 커밋·STATUS·크론 삭제·push).
- **[iter-48b] W2-S4b·W5-L2 완료(A-7 완결)**: `ffc0e91`(situation 분배 실발화·3콜러 wiring)·`df3a2b3`(entry-deny 원장 — order BLOCK/REJECT+shadow consider_entry 7게이트·fail-soft). 11381 passed/0 failed. W5-L2b(shadow arm/ladder deny 확장) 등재. 최종 구현 묶음(W5-E1 rename+W5-L2b) 가동 → 이후 G-E 종합.
- **[iter-44] W1-C6 완료(A-3 해소 — 전 findings 처리)**: `57eae92`+`667069b` — S2(터치 정합)·S3(forming 차단) 보완 반영·11370 passed/0 failed. 잔여 구현 = W2-S4b(situation 콜러 wiring)+W5-L2(deny 원장) 묶음 가동·W5-E1(rename)은 그 뒤 → G-E 종합.
- **[iter-43] W1-C6 검수 → 보완 2건 지시**: auditor 실결함 2건 적발(S2=분봉 경로가 폴백보다 느슨·터치 요구 소실=추격 재도입 → 터치 AND 유지로 정정[정책 아닌 구현 정정 판정]·S3=TTL 캐시 forming 승격 → fetch 시점 고정). 동일 에이전트 재개·보완 후 커밋. 안전 불변식 위반 0.
- **[iter-42] W1-C6 구현 완료 → auditor 검수**: 분봉 확정봉 버퍼(TTL 90s·armed 한정·fetch 공유)·hold_above_n_bars+rejection_wick·세션 스칼라 폴백 byte-identical·provenance 스탬프·11362 passed. 커밋 보류·safety-auditor 1기 가동(품질 방향이라 1채널 기본). 통과 시 커밋 → A-3 해소.
- **[iter-41b] W6-S5 완료 — W6 대시보드 전 슬라이스 착지(G-D 충족)**: `27e1353` — cohort 측정탭 리더(v2/v1/부재 정직 3분류)·계획/실행 SL 대조+괴리 감시(R2 폐쇄)·11362 passed/0 failed. W6-S1~S5 전부 ✅(도면·R/MFE/MAE·stale·situation·퍼널·deny 사유·cohort). 잔여: W1-C6(진행)·W5-L2·W5-E1·G-E 종합.
- **[iter-40] W6-S4 완료 + W6-S5 착수**: 퍼널 패널(`0823ef3` — durable화·fail-soft·7 사유 한글·11314 passed). 스코프 확장 1건(scan_orchestrator 최소 배선) lead 승인(dead feature 방지·원칙 D). STATUS.md 커서+CLAUDE 미러 동기화 완료. W6-S5(cohort 리더+계획/실행 stop 대조 R2 — 마지막 대시보드 슬라이스) 가동. 2기: W1-C6·W6-S5.
- **[iter-39b] W5-L1b-v2 완료 + W1-C6 착수**: regime 축 활성(`a9583c6` — shadow=regime_state_used 동결·live=EntryDecision carrier·cohort 라운드트립 테스트·11306 passed/0 failed). W1-C6(A-3 — 분봉 확정봉 버퍼·rejection_wick·hold_N_bars·C1c 확증 품질 강화·커밋 금지→auditor 1기) 가동. 2기 병렬: W6-S4·W1-C6.
- **[iter-39] W6-S4 가동**(전환 퍼널 durable화+패널 — 파일 스코프 W5-L1b와 무겹침 확인). 2기 병렬: W5-L1b-v2·W6-S4. W1-C6는 L1b 착지 후(loop 파일 충돌 방지).
- **[iter-38] 세션 한도 공백 복구**: 세션 사용량 한도(~9:10 KST)로 W5-L1b-v2 중단·크론 대기열 적체 → 리셋 후 일괄 1회차 처리·에이전트 재개. 다음: L1b-v2 착지 → W1-C6(A-3·마지막 미해소) → W5-L2·W5-E1·W6-S4/S5 → 종합 검증(G-E).
- **[iter-37] wiring 묶음 착지(A-5 완결·MAE 소싱)**: `3140eb0`(W2-S5b 실행 파리티)·`ee1b06e`(W6-S1b low_water→MAE)·11295 passed/0 failed. W5-L1b = 정직 BLOCKED(CandidateItem에 market_regime 부재 — 전제 오류) → lead 채택: regime 소스=ev.regime_state_used(shadow)+EntryDecision carrier(live)로 재계약. 가동: W5-L1b-v2·W1-C6(A-3 사건 어휘 — 마지막 미해소).
- **[iter-36b] W3-5 완료(A-6 해소)**: `dc60621` — approach_router 신규(순수 4축)·thesis_classifier 주입·evidence_conflict deny 배선·25 신규 테스트·11295 passed/0 failed. 잔여 미해소 = A-3(사건 어휘)뿐 + 🔶 3건 잔여분. 가동 1기: wiring 묶음.
- **[iter-34] B-4 verify-close(해소)**: lead 정적 검증 — 3중 플래그 라이브 경로 전부 True 전파 확인(코드 인용 커서 위). 미해소 잔여 = A-3(사건 어휘·wiring 착지 후 W1-C6)·A-6(W3-5 진행 중)·🔶 3건(A-2/A-5/A-7 — 잔여분 진행·평일 게이트). 가동 2기: wiring 묶음·W3-5.
- **[iter-33] W1 묶음 완료(A-4·B-3·B-5 해소)**: 3커밋(`d56f1c1`·`c8b7a7e`·`81969cc`)·11262 passed/0 failed. runtime 해방 → 소형 wiring 3건 묶음 가동(W2-S5b 실행 min-floor·W6-S1b low_water 영속·W5-L1b regime 스레딩). 가동 2기: wiring 묶음·W3-5.
- **[iter-32b] W6-S3 완료**: `0852332` — 시나리오 도면 표(진입 밴드·2차·R:R·계획 리스크·state 한글 뱃지 7종·gap 사유 8종 한글)·ApproachFacts 표시·11262 passed. 잔여 표시 = W6-S4(퍼널·W1/스캔 안정 후)·S5(cohort 리더·R2 대조)·S1b(MAE). 가동 2기: W1 묶음(B-5)·W3-5.
- **[iter-32] W1-C3·B-3 착지 + W3-5 가동**: A-4 종가확정 하방 무효화(`d56f1c1`)·쿨다운 style-aware(`c8b7a7e`) 커밋 확인(B-5 계측 진행 중). W3-5(접근성격 soft 라우팅 — 재정렬만·CONFLICT=binary 결격+사유 기록·NEUTRAL byte-parity) 가동. 3기: W1 묶음 마무리·W6-S3·W3-5.
- **[iter-31] W6-S1/S2 완료 → S3 가동**: `8bc821c` — R/MFE 실배선(R 산출 SSOT=risk_metrics.unrealized_r_multiple 단일화)·stale age·situation 뱃지·11240 passed. 정직 정정: low_water 미영속 → MAE=honest-None(W6-S1b 등재·W1 묶음 후). W6-S3(도면 완성+facts 표시) 가동. 가동 2기: W1 묶음·W6-S3.
- **[iter-30b] W2-S5+A-2계측 완료**: `2319a6b`(min-floor DAY 0.5 표시측·SWING byte-identical·11240 passed)·`d70bc39`(generic 점유율 카운터). ⚠️ 잔여 = W2-S5b 실행 wiring(order_loop:3518·shadow_lifecycle:1146 eod_flatten 전달+env read — W1 묶음 착지 직후 최우선·transient 이원화 폐쇄). 가동 2기: W6-S1/S2·W1 묶음(C3+B3+B5).
- **[iter-29] W1-C2 완료(S-2 해소)**: `41492f2`+`bf453bc` — F2 복합키 수정(setup_candidate_map SSOT)·주석 정직화 3건·24 테스트·타깃 417 passed·신규 실패 0(4건 = W6 편집 중간상태). W1 잔여 묶음 가동(아래).
- **[iter-28] W2-S5+A-2계측 가동**: min-floor style split(DAY 0.5/SWING 1.0 prior·파리티 가드 선갱신) + generic 점유율 카운터(축소 자체는 평일 실측 게이트). 3기 병렬: W1-C2 F2·W6-S1/S2·W2-S5.
- **[iter-27b] W5-I2 완료**: scan_runner 3분리(`396596c` — AST byte-identical 증명·공개 API 29 심볼 re-export 호환·전체 11223 passed/0 failed). 로거명 델타는 lead 확인 결과 소비자 0(restart_bot.sh CLI 불변). 잔여 2기: W1-C2 F2 수정·W6-S1/S2.
- **[iter-27] W2-S4 완료(A-7 자본 2층)**: `6f99a17` — situation 분배 prior 8종+split_reason·전체 11220 passed·live inert(콜러 미배선 = 후속 wiring). **P-5 등재**: pullback leg2-우위 prior가 qty 단조 게이트에 clamp — owner 결정 대기(권장=계획 사다리 한정 완화·1R 고정 유지). 콜러 wiring+split 분포 집계 = 후속 슬라이스(W1-C2 착지 후).
- **[iter-26] W6 설계 확정 + S1/S2 착수**: 대시보드 3-part 완료 — R1(R/MFE/MAE None 하드코딩·리더 이원화)·R3(stale mark)·R4(facts 드롭)·신규 사유축 로그 체류 확정. 슬라이스 W6-S1~S5 승인(surface/plan.md). W6-S1+S2(판독 정직화·신규 저장 0) 구현 가동. 병렬: W1-C2 F2 수정·W2-S4·W5-I2.
- **[iter-25] W1-C2 3채널 합류 → F2 수정 지시**: safety-auditor(S0~S2 없음·apply now) + grok-4.5/codex(S0/S1 없음·**F2=S2 first-wins 심볼붕괴 교차 확증** — auditor가 놓친 걸 교차가 잡음). lead 판정: F2 복합키 수정 후 커밋·F1(touched-held reap)=정당 거동 유지·S3-1/F4 주석 정직화 동봉·F3/F5/F6=기존 패턴 비차단. 동일 에이전트 재개. 병렬: W2-S4·W5-I2·W6 조사.
- **[iter-24] W1-C2 구현 완료→3채널 검수 가동 + W5-I2·W6조사 착수**: W1-C2(A+B) 구현 보고 — 전체 11194 passed·pre-touch reap(breakout=trigger_level_break 실효)·gap-through 체결 보존·live leg2=synthetic 확정(P-4 등재). 커밋 보류·safety-auditor+grok/codex 검수 중. 병렬: W2-S4(자본 2층)·W5-I2(scan_runner 분리)·W6 대시보드 3-part 조사.
- **[iter-23] W5-L1 완료**: `d587f42` — situation cohort 3축 additive(리포트 시점 파생 = producer 무접촉·구 레코드 소급·sparse 하한 10)·크립토 P9 예방. regime 축은 honest-skip(생산자 스레딩 = W5-L1b 등재·W1-C2 후). 잔여 2기: W1-C2·W2-S4.
- **[iter-22b] W2-S3 완료(A-1 해소)**: `608bb1a` — 단일 resolver·파리티 값변경 0 증명·provenance 집계(entry2_by_source). 전체 11175 passed/0 failed. 리터럴 precedence 대신 retrace=deepening cap 보존(trader 기하 §3-J — strict 전환은 별도 슬라이스로 lock). 잔여 2기: W1-C2·W5-L1.
- **[iter-21b] W3-4 완료**: 접근성격 raw-fact(`099fc24` — ApproachFacts 3종 additive·기존 engine_votes 운반분 재스탬프 금지로 이원화 회피·커버리지 카운터·378 passed). A-6 재료 절반 완료 — 판정 라우팅=W3-5(strategy) 대기. 잔여 3기: W1-C2·W2-S3·W5-L1.
- **[iter-21] W5-L1 추가 가동**(situation·regime×side 층화 귀속 — additive·sparse no-promote·journal situation 스탬프 포함). 4기 병렬: W1-C2(529 복구 재개)·W2-S3·W3-4·W5-L1.
- **[iter-20] W2-S3·W3-4 가동**: enter2 단일 resolver 통합(A-1·precedence 구조>retrace>frac>ATR+provenance)·접근성격 raw-fact 스탬프(A-6 재료 절반·판정 없음·커버리지 카운터). 3기 병렬: W1-C2(재개)·W2-S3·W3-4.
- **[iter-19] W2-S2 완료 + W1-C2 정책 판정·재착수**: W2-S2 `832a711`(RR<1 기하 결격 강등·floor 1.0 strict·style 임계=risk 소관 경계 lock·전체 11126 passed/0 failed). W1-C2 coder의 정당한 STOP(S-2 vs fill-before-stop 불변식 충돌) 접수 → lead 판정 = **A(pre-touch 무효화 reap)+B(post-fill 사유 재라벨) 채택·C(pre-fill 게이트) 기각**(resting-limit 물리에서 터치 후 거절 불가 — 불변식 보존). S-2 완료 정의 정정(entry/plan.md). 동일 에이전트 재개(커밋 금지·검수 체인 유지).
- **[iter-18] W5-I1 완료 — 전체 스위트 green 회복**: `8f68fec` — 실측 정정(실패 12건·arm_r 단일원인 아님 = P-DYN/M-U6/RESCENARIO 동적 feature 간섭·Group4는 W3-2가 기해소). **커밋 HEAD 기준 11117 passed/0 failed/EXIT 0**. 커밋 경쟁 사고 1건 정직 보고됨(fe9cc3a 혼입→soft reset 복구·W1-C1 손실 0·lead 스택 검증 완료). anticipatory prod 도달성 확인=W4 M-L1 귀속. 가동 중: W1-C2·W2-S2.
- **[iter-17] S-1 해소 확정 + W1-C2·W2-S2 가동**: W1-C1 착지(`84bd227`·**전체 스위트 11115 passed/0 failed** — W5-I1 수복분 포함 working tree 기준·W5-I1 커밋은 대기). 보완 3건 반영·F2 잔여=breakout_retest_no_ladder 관측(C1c-2). 신규 가동: W1-C2 leg2 ValidityGate(order-path·커밋 금지→검수 선행·advance 단일호출 계약 테스트 추가 지시)·W2-S2 RR<1 기하 결격 강등(floor 1.0 고정·style 임계는 risk 소관 경계 lock).
- **[iter-16b] W2-S1 완료(S-3 해소)**: `ab74a49` — situation 직교 축 8종·11전략 전수 배정·TP situation 분기·S06 러너 자기충돌 해소(FIXED→OPEN_UPSIDE·nearest→trail)·789 passed·의도 변경 {S05,S06,S09}만 기계강제. 부수: 라이브 스탑 = 구조(resolve_stop_source_level) 1차·tier-ATR 폴백 확정(order_loop.py:3511·risk_sizer.py:264) → W4 M-L1/L3 게이트 입력. 잔여 위험: measured-move leg 정의·opposite_band 발화 빈도 = 평일 shadow prior 보정(주석 lock). ⚠️ W1-C1 보완 WIP가 _wait_feature_state 참조 잔존 중간상태 노출(11건) — 착지 보고에서 수렴 확인 필수.
- **[iter-15b] W3-3 완료**: 터치 evidence(`ea21577`·231 passed·격리 증명 신규실패 0·base strength 불변). evidence 소비 seam만 제공(candidate 경로에 일봉 history 부재 = 하드 블로커) — 실소비는 W3-5/6 귀속, lead 사전 판단 = **별도 levels-snapshot export 채널 선호**(시나리오 경로 오염 회피·에이전트 추천 동의). 잔여 3기: W1-C1 보완·W5-I1·W2-S1(현재 전체 스위트 13건 실패는 이들 미커밋 과도 상태 — 착지 시 수렴 확인 필요).
- **[iter-14] 기록 스냅샷 커밋 + W3-3 착수**: flow_V2 캠페인 문서 전체 git 커밋(유실 방지·명시 pathspec)·W3-3(레벨 터치 evidence·opus) 가동. 4기 병렬: W1-C1 보완+커밋·W5-I1·W2-S1·W3-3.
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
| **P-0 🔴 즉시** | **고장 러너 재기동(13:39 기준 여전히 PID 98212)** — `! kill 98212` → `! scripts/restart_bot.sh restart`. ⚠️ 갱신(13:39 조사): 토큰은 13:15 재발급 성공했으나 **모의투자 잔고 경로가 서버측 거부 지속**(HTTP 500 EGW00300 261회·OPSQ1002 179회·09:04 시작 — quote 스캔은 정상). 클린 재기동 후에도 지속 시 ①**주 키 prod 전환 + ENABLE_TRADING=false 권고**(security.md 허용 모드 — 조회 가능·주문 구조 차단·모의서버 불안정 탈출·shadow 충실도 정합. 트레이드 env 설정 = owner 자격증명 작업) ②또는 모의투자 참가기간 확인. 근본 구조 = 잔고 폴이 paper 키라 모의서버 오류가 틱 전체(시세·advance)를 죽임 | kill은 lead 권한 차단(정당) — owner 실행 | W5 에이전트 조사 13:14·13:39 |


| # | 항목 | 사유 | 근거 |
|---|---|---|---|
| P-2 | **arm_r 0.75→0.35(M-U9·세션8 커밋) 거동 확인** — pre-TP1 BE arming이 크게 이르러짐(stop_hit↑·time_stop↓). 테스트는 새 거동으로 갱신하나(W5-I1), 전략적 타당성 + M-book 진단(TIME_STOP 5/7)이 stale baseline일 가능성 확인 요청 | 이미 커밋된 prior-first 변경의 사후 확인 | trade/manage/models.py:92·flow_V2/manage/plan.md §7 |
| P-3 | **M-harness 고아 체인 처분**(entry_selection_report+manage_resim ~898줄·소비자 0) — CLI 배선 vs 삭제 | 코드 자산 처분 판단 | flow_V2/learn/plan.md W5-L3 |
| P-4 | **leg2 at-touch 게이트 재론(정보)** — live leg2 실체 = synthetic touch-submit MARKET(브로커 미리걸기 아님·position_store.py:348) → at-touch 거절이 live에선 물리적으로 가능. 단 shadow=resting-limit 모델이라 파리티 트레이드오프. 현행 = A(pre-touch reap)+B 채택으로 충분하나, 향후 정책 선택지로 보존 | 정책 선택지 기록(액션 불요) | flow_V2/entry/plan.md §W1-C2 |
| P-5 | **계획 사다리 leg2-우위 분배 허용 여부** — pullback 45:55 prior가 tranche qty 비증가 게이트에 clamp됨(45:45 균등화·`6f99a17`). 크립토 SSOT(04 Goal §6.2 40:60)·"계획된 물타기 허용" 철학은 leg2-우위 허용 방향 — **권장 = 계획 사다리 한정 qty 단조 완화(1R 총예산 고정 유지)**. 결정 전까지 clamp 유지(안전측) | 리스크 불변식 완화 = 정책급 | trade_plan.py resolve_leg_split·flow_V2/strategy/plan.md W2-S4 |
| P-1 | **M-L2: EOD 승자 EXIT_OR_REDUCE** — promote 불발 DAY winner의 15:19 전량컷을 부분청산+수익 잔량 오버나이트(1R 상한)로 완화 | 오버나이트 갭리스크 정책급 — 자율 범위 밖 판단. red line(손실 단타→스윙 금지)은 유지(수익 잔량만) | flow_V2/manage/research.md §W4 (크립토 #7/#13 EXIT_OR_REDUCE 정합·현행 eod_flatten.py:44 무조건 FULL_EXIT) |
