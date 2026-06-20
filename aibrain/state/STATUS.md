# STATUS — STOCKBOT V3 aibrain 커서

> 사람이 읽는 대시보드. backlog 표는 SSOT 아님 = `aibrain_validate_state.py --fix-status`로 생성된 view.
> 손으로 status 적지 말 것.

현재: **[2026-06-20 뼈대 통합 트랙 — flow SSOT 정착 + 지침 절차주의 폐기 (대표님 /goal)]**
대표님 /goal: 봇 데이터수집 중단(결함 많은 상태선 무의미), **이론-완벽 뼈대 먼저**. 흩어진 거 다이어그램대로
연결→살→돌리며 사후튜닝. 목표=**최고 수익률**(안전 추구 아님). 단계 워크플로우=자료조사(flow/NN/research)→
구현계획(flow/NN/plan)→갈아엎기→검수(Codex+자체 둘 다 꼼꼼히)→보완→재검수. **이번 산출**: ①**진단**(발굴
스캐너=건강[엉킴 2: _build_ranked 다책임·시장맥락 5곳 분산], 실행=order_tick 733줄 god-function 압착,
**수익학습 루프[19 청산→attribution→04 환류] 물리 단절**[trade_journal·shared/events 부재], MISSING=시장맥락
단일레이어/Allocator/time-stop/carry-seed) ②**flow/ 12단계 체계 + 마스터플랜 SSOT**(`flow/00_OVERVIEW.md`:
뼈대지도·진단·통합순서·워크플로우·§7 골든불변식; Codex gpt-5.5 xhigh 검수로 사실오류 5건 정정[env 방화벽=활성
fail-closed·11 verdict배선·4-job명칭·9 WRITE 명시·Allocator 범위]) ③**자료조사 무기고**(twitter CLI·yt-dlp·
ollama웹검색·deep-research·GPT Pro·Massive Market Data)+**검수단**(Codex 5종·gemini·gpt-structure·deep-review·
narrow-verifier·서브에이전트)를 마스터플랜 §4에 박음 ④**검수 규율 3 SSOT**(`_SHARED_DOCTRINE`·`internal_review`·
`workflow.md`) 정리=검수 강화(order-path 강도 최상)·**attended 점화게이트/order-path 후순위/measure-first 절차주의
제거**(Codex 일괄검수 CRITICAL 0·검수 약화 0 확인 + MAJOR 보완 반영: _SHARED_DOCTRINE §5·internal_review §3/§6/§7·flow §0).
**다음**: 자투리 보완(STATUS 직전트랙 절차주의 슬림·workflow sub-agent output 항목 보강) → 변경파일 커밋 →
**03_market_context**(시장맥락 단일레이어 추출) 자료조사 착수(무기고 총동원). 봇 off.
─────────────────────────────────────────
**[직전: 2026-06-19 뼈대 §9 구현 — Phase 0 완료·main 병합 + Phase 1 U1/U2 + U3 판단(자율 중단)]**
대표님 지시로 뼈대 §9 구현 자율 진행(슬라이스마다 설계→구현→Codex 모델-독립 검수→커밋, 동작불변·
byte-identity). **Phase 0 완료·main 병합(`3ba7c64`, 4103 passed)**: U0 inventory guard·S-B1
runtime_candidate_state reducer(order-inert)·S-E1 PromotionGate 바 SSOT 잠금(+S8 갭 주장 정정=게이트
이미 완비[CPCV/triple-barrier/effective-trials 전부 구현]·Codex 재교정)·S-E2a substrate 삭제금지
가드·S-E2b 진입권한 방화벽(CX-5). 전부 저위험 가드/order-inert, 각 Codex 검수. **Phase 1 진행(브랜치
`refactor/skeleton-phase1`, 4112 passed, ⚠️미병합)**: U1 ScannerProviderBundle(`3aa77af`,
execute_live_scan provider 2중복 해소)·U2 ENRICH_RUNNERS 테이블(`5449adf`, 12 enrich 분기→테이블+
run_enrichers in-place extend·U0 가드 동반 갱신). 둘 다 run_scan 본문 무접촉·동작불변, golden/구조
테스트 + Codex xhigh 6포인트 CONFIRMED. **U3+ 객관판단(자율 중단)**: U3(live assembly 테이블)=auth
probe fail-fast·shared_quote/intraday.client 공유·capability 누적이 **의도된 올바른 coupling**이라
테이블화=과설계·위험→**강행 안 함**(인라인이 각 게이트·공유 근거 명확 주석). U4(4-state config 모델=
미소비 dangling)·U5(candidate 스키마 필드=계약 변경)·U6(트레이더 경계)·doc-lie(env/ protected 편집)=
설계 결정/owner 판단 필요. **→ Phase 1 깨끗한 동작불변 win(U1·U2) 완료, 나머지는 owner 검토 대기로 멈춤.**
다음=owner가 refactor/skeleton-phase1 검토→병합, U3+ 진행 여부 결정. 봇 off 유지.
─────────────────────────────────────────
**[직전: 2026-06-19 리팩토링·뼈대 재설계 트랙 — 딥리서치 기반 통합 뼈대 설계 정착]**
**대표님 지시: 새 기능 그만, 얽힌 파일·뼈대 정리·최적화·참조관계 분리(코드 추가보다 복잡).** 세션 착수 시
직전 세션이 측정·코호트·verdict substrate 전체(~15k줄)를 삭제한 botched working tree(130 미커밋) 발견 →
대표님 확정(측정모듈 삭제는 의도 아님·원래 의도=기록된 쓰레기 데이터 정리) → **복구**: 전체를
`wip/botched-refactor-20260617`(e8258a1) 무손실 보존 → main baseline(8cc4256) 복귀 → **4052 passed**·ruff
clean·측정 14모듈 복원(상세 memory [[project-refactor-recovery-20260617]]). **딥리서치 기반 뼈대 설계
프로그램 완료**(커밋 bebcd58→39f3c0a): ①**결합 지도**(`docs/module_coupling_map.md`, 4-에이전트 실측·엉킴
T1-T9: run_scan 32kw/19provider·order_tick 733줄 god-function) ②**외부 딥리서치 6클러스터**
(`docs/design_research_findings.md`, 출처 인용: KR/NXT 세션[NXT 08:00-20:00·기준가 KRX]·역할분담[분담 수렴]·
차트패턴 TF/lookback·매물대 방법론·워치리스트/시나리오·퀀트 아키텍처) ③**대표님 4결정**(NXT 시세 read-only
측정만·DAY/SWING 2종·4-job EOD분담·Allocator 별도층) ④**통합 뼈대 SSOT**(`docs/trading_system_skeleton.md`:
6섹션+충돌해소 C0+구현 슬라이스 Phase 0-3, 다관점 브레인스토밍 wf_f422f549[4제안→2비평→종합] + Codex GPT-5.5
xhigh 적대검수 CX-1~6 반영[thesis_state 네임스페이스·order_tick blocking-read 순서·capital_accounting 선결·
manifest 게이트·measure-first 권한필드 방화벽·OSM], 코드사실 전건 grep 검증·원칙 A). **다음**: 뼈대 §9 구현 —
**Phase 0**(U0 inventory guard·S-B1 runtime_candidate_state reducer·S-E1 PromotionGate·S-E2 measure-first
방화벽 테스트, 전부 저위험·동작불변·데이터 무관)부터. order-path(order_tick 분해 CX-2=최고위험)는 SHADOW
데이터 누적+attended+모델독립 교차 후순위. 봇 off 유지(데이터 미생산). ⚠️wip 브랜치 맹목 머지 금지.
─────────────────────────────────────────
**[직전: 2026-06-15 섀도우 기본거래 전환 + 첫 attended paper 점화 + 매매 시나리오 레이어]**
**① 첫 attended paper 양성경로 점화 성공(`launchctl kickstart`, PID 10527)**: 구 launchd order(PID 45589·
구코드·--enable-live-indicators·매매0)를 SIGTERM 정지 후 plist에서 폐기 플래그 제거→신 코드 reload+kickstart.
검증: auth_ok·session_open·**라이브 rvol 실값**(0.4~1.18, 이전 0)·**regime=bull 라벨only(게이트 아님)**·무효화 veto
측정·crash0·방화벽3중 무접촉. 0주문=**정직한 0**(셋업 트리거 미도달, regime 차단 아님 — 이제 어떤 후보든
rvol_confirm+level_respect+트리거 충족 시 레짐무관 발화). 데이터=매 틱 entry_evals/invalidation/regime 라벨 누적.
**다음**: launchd 09:00 자동기동(plist 수정완료)으로 일별 누적·tick 느림(~7분, P2-2 폴예산 튜닝 별개)·양성 주문 관측.
**② 매매 시나리오 레이어 완료(`ef1b8d6`, Action 슬라이스)**: 대표님 "대시보드는 실제 매매 과정을 보여줘야·진입
전 시나리오를 스캐너가 산출·대시보드는 읽기만". 빈칸 근본=대시보드가 SL/TP/R:R 즉석계산(_setup_risk_reward·풀백
지정가 종속). **S1** CandidateItem scenario_entry/stop/target/rr/basis(평면·optional·trade-inert)+SCENARIO_BASES.
**S2** thesis_classifier.derive_scenario — 진입 geometry를 **watcher _PLAYBOOK_SPEC와 동일축**(돌파/VWAP리클레임/
풀백)에서 도출='계획 진입가==트레이더가 노릴 진입가'·stop=지지하단-0.5×bar.atr_14·target=최근접 저항·상한가 클램프·
honest-None·드리프트 가드(scanner==watcher). **S3** observe _setup_risk_reward 삭제→scenario read-only 투영(빈칸 해소).
4박사(`wf_54db9f23`)→Codex /codex-quant(apply-with-fixes·MAJOR-1 paired+zone override·MAJOR-2 최근접 target·MINOR
2건 전건수정). 4052 passed. **⚠️오늘 후보파일(08:51)은 시나리오 레이어 前 작성→대시보드 빈칸은 다음 스캔부터 채워짐**
(capture_price/DASH-2b 동형). 상세 memory [[project-shadow-default-trading-20260615]]·[[project-trade-scenario-layer-20260615]].
─────────────────────────────────────────
**[직전: 섀도우 기본거래 전환 코드 — kospi_trend_ok 게이트 영구 제거]**
**대표님 격노 지적이 정곡**: 장중 2회 켰는데 매매 0건 → 측정-우선이 정작 측정할 매매를 구조적으로 막는 자기모순.
진짜 원인=기본값이 전부 OFF로 박힘(NullIndicatorFeed 기본·--enable-live-indicators opt-in·REGIME_SOFT_PAPER off).
**집행(`f986348`, 4033 passed·ruff clean)**: 갈아엎을 11파일 외부백업(`/Users/ljm/STOCKBOT_V3_backups/shadow-default-*`)
후 ①**반전#1 라이브 지표 paper 기본 ON**(build_order_runtime이 indicators/factory 없고 runtime.config.env=="paper"면
KisIndicatorFeed 기본생성 — MAIN config.env 기준=quote-split prod 누설 차단·Codex MINOR; NullIndicatorFeed는 이제
`--no-live-indicators` opt-out). 0거래 진짜원인(rvol/atr=0→activation 미발화→would_trigger 영구False) 제거=섀도우가
실매매로 forward 표본 생성. ②**반전#2 kospi_trend_ok/market_regime_ok 게이트 영구 제거**(KospiTrendOk/MarketRegimeOk
조건·params·REGIME_SOFT_PAPER 토글·resolve_regime_soft_conditions·soft_conditions 머신·kospi_regime_signals 주입 전부
삭제; candidate_schema는 legacy 토큰 reject→**strip**[count 로그]·진짜 미등록은 fail-loud; KospiRegime/Feed는 BULL/
SIDEWAYS/BEAR 코호트 LABEL로 보존=measure-first 축, 게이트 아님). **불가침**=KisOrderClient(env!='paper'→OrderGateError)·
config(prod→KisConfigError)·TraderEnvGuard 3중 무접촉·합성스톱/kill/reconcile/veto(S2-d)/naked/EXIT 라이브 유지(regime 미참조).
**방법=대표님 SOP 풀루프**: 4박사 설계토론(`wf_37bc2c2c`)→합성→Codex /codex-safety xhigh(CRITICAL/MAJOR 0·방화벽 라인단위
실증·apply-with-fixes)→MINOR 2+발전아이디어 반영(live_feed_built가 Null factory엔 regime feed 미생성·stale 주석 정정·
드리프트 가드 소스전체). 신규 `test_shadow_default.py` 드리프트 가드("다시 박히면 안 됨" CI 강제: regime 조건 재등록 금지·
REGIME_SOFT_PAPER/--enable-live-indicators 부활 금지·방화벽 핀). **━━ 다음 ━━**: ①**첫 attended paper 양성경로 점화**
(env=paper+ENABLE_TRADING, 라이브 지표 기본 ON·소액·kill-switch·/codex-safety 입회 — would_trigger 첫 LIVE 전이) ②검증 후
launchd 무인 일일 paper 스케줄(매 장중 자동→regime 전반 거래데이터 매일 축적=섀도우 데이터가 진짜로 쌓이기 시작)
③누적 후 thesis/regime cohort forward edge 측정→가중(원칙 G). 라이브 자본은 섀도우 몇 달 후.
─────────────────────────────────────────
**[직전 트랙: 매매 논리 레이어 — Candidate→Thesis→Projection]**
대표님 신규 지시: 후보를 Candidate→Thesis→Projection→Watch Zone→Trigger→Invalidation→Action **매매 논리**로 올려라.
**정책 전환=섀도우-측정-우선**(빈 family={} 대신 사전 historical backtest 기반 초기 가중치 prior→섀도우 forward 보정;
구현은 제대로·Codex 검수 슬라이스마다, **만든 건 켜서 섀도우 작동**[off/env-disable로 박아두기 금지], order-path 안전
코드는 라이브 동일 유지, 라이브 자본은 섀도우 몇 달 후). 상세=memory [[feedback-shadow-first-weighting-20260614]]·
[[project-trading-logic-layer-20260614]].
**gap-map(6-reader Workflow)**: ~65% 이미 존재(watch_zone=support_zone·trigger=activation_required·chase cap=watcher·
thesis W1/W2/M1·market map 7/11·측정 인프라). 진짜 갭=invalidation(계약+watcher 둘 다)·expected_path·do_not_chase 계약·
thesis→트레이더 전달·진입타이밍 R측정(Zone Learning)·market map 4(매물대/상한가/VI/테마heat)·Action 명시.
**슬라이스 1 완료(3928 passed·ruff clean)**: ①1a 계약 8필드(`c030635`, thesis_type·style·invalidation[]·expected_path·
do_not_chase_above·thesis_text/state/days_tracked, 어휘 화이트리스트·trade-inert·하위호환) ②1b-1 thesis_classifier
(`52311b0`, candidate_types/playbooks/votes/levels→ThesisMeta 결정론 도출·랭킹 무영향·honest-None, writer 배선)
③1b-2 thesis 전달(`342aabf`, prior thesis_store state/days/text를 후보에 stamp; 기존 "thesis 후보계약 격리" 불변식→
**"trade-inert 메타 전달" 재정의**[랭킹/engine_votes 무영향은 더 엄격]; fail-soft broad·Codex /codex-review 1-5 TRUE).
**슬라이스 2(무효화) 설계+S2-a/b/c/d 완료(3976 passed·ruff clean·전부 커밋)**: 설계 Workflow 재가동(`wf_254bfdfd`, 5-관점
퀀트/주식/아키텍처/안전/데이터 각자 Codex 교차)→합성→대표님 **4결정 확정**: ①평가위치=order_loop 틱 별도 순수함수
(watcher stateful 아님·5/5 만장일치) ②regime_flip_bearish=**어휘 제외**(소프트게이트 b1bbb73 보존) ③*_break_close=종가
부재→**장중 근사 _intraday**(semantics 정직표기) ④데이터 결손=**tri-state honest-skip**(SKIPPED 절대 발동 X) ⑤범위=**진입
게이트만**(보유청산 무접촉·EXIT 불변 보존). 구현 4슬라이스(S2-d ↓ 별단락): **S2-b(`3f2ecb2`)** 순수 평가기 `v3_trader/watch/invalidation.py`
(tri-state·footgun raw None→SKIP·Codex /codex-review 2R 5건 채택) · **S2-a(`7d8336c`)** 어휘 _intraday 정직화+regime 스탬프
제거(classifier+frozenset·SSOT 가드 유지·하위호환) · **S2-c(`c1446ee`)** order_loop+observe **OBSERVE_ONLY 배선**(평가기 매 틱
기록만·would_trigger/submit/EXIT 무변경·raw_rvol_opt F2 raw 캡처·fail-soft·shadow==live 단일소스 evaluate_candidate_invalidation
·**/codex-safety CRITICAL0** 6검증+OBSERVE_ONLY 드리프트 가드). **섀도우 측정 ON**(order_loop 틱·observe 매 패스 invalidated/
fired/skipped 기록=launchd 일별 누적, env off 아님=섀도우-first 정합).
**S2-d(`4923bac`) 무효화 진입 veto 섀도우 실작동(대표님 "코드만 짜놓기 금지·섀도우면 켜서 작동"·OBSERVE_ONLY 갈아엎기)**:
제출게이트 분리 veto(would_trigger 순수 유지=counterfactual 측정 표본·`if inval.invalidated: return EntrySubmissionRow(no_submit,
reason=invalidated_veto:<token>)`, sizing 前=entry-only)·observe INVALIDATED 라벨(vetoed vs watching)·fail-open 전건·1틱 즉시·
세부수치 measure-first 보수 유지. **5 박사 토론(`wf_a47baf9e` 경제/주식/퀀트/안전/아키텍처)→Codex 3R 검수/아이디어/재구현
루프→최고등급**(MAJOR-1 veto 분리·MAJOR-2 _close 유지[제거 시 파싱 reject·zone 무대응]·풀백 self-invalidation 실재無[진입존
[support,×1.01] vs veto<×0.995 비중첩, Codex 입증]·behavioral sizer-미호출 증명). /codex-safety CRITICAL/MAJOR 0(veto entry-only·
EXIT 무접촉·AST 가드 청산 4함수 inval 미참조). **무효화 레이어 섀도우 실작동 ON**(현 structural-0→양성경로[live indicator] 점화 시 실발동).
**━━ 다음 인수인계 ━━**: ①**양성경로 점화**(live KisIndicatorFeed→would_trigger 가능→veto 실발동, 상승장+attended) end-to-end
라이브 검증 ②**veto 효과 측정**(invalidation_verdict consumer·thesis_cohort 패턴·day-stratified·ENTRY_INVALIDATED 정책장부, 데이터
누적 후) ③세부수치 튜닝(false-veto율→buffer/N틱, 원칙 G) ④Market Map(매물대/상한가/VI/테마heat)·Zone Learning·가중치(backtest
prior). baseline **3976 passed**·git clean(of mine; ⚠️dashboard/index.html=동시세션 `6f19109` 커밋·내 무접촉·명시 pathspec).
**[Market Map 매물대 슬라이스 완료(`d01364c`, 2026-06-15 — Projection 레이어 착수)]**: 무효화 다음 갭 = Market Map(7/11→
매물대 추가). 후보 "현재가 위 어디에 거래량 매물이 쌓여 상승이 막히나"를 완료 일봉 **daily-OHLCV imputed VAP**로 추정 →
OVERHEAD_SUPPLY_HEAVY/LIGHT/CLEAR. resistance_zone(구조 레벨·volume 무관)·supply_flow(수급)와 별개 거래량 질량 측정축.
신규 `specialists/overhead_supply.py`(uniform 분배·ATR bin·overhead prominence-peak+half 병합·strength∈(0,1]·HEAVY=strength≥
0.15∧dist≤1ATR∧zone≥3세션·honest-None·look-ahead-safe) + `overhead_supply_engine`(DAILY_STRUCTURE·CONTEXT·family={}·
key_levels supply_zone_lo/hi/strength) + KeyLevels 3필드(_opt_supply_zone strength 별도검증)·writer 전파·engine_registry
(48→49)·signal_unit_registry(import 상수·PER_STOCK 58→61 → **tag_edge_report day-stratified 자동측정**·measure-first 원칙 G).
**방법=대표님 SOP 풀루프**([[feedback-full-process-sop-20260615]]): 5 박사 토론(`wf_888942c4`)→Codex 4R 검수/아이디어/재구현
→최고등급(engine 패턴·OVERHEAD_* 네임스페이스·MAJOR false-CLEAR[overhead 좌측비교]·MEDIUM 단일 spike[overlap>0 세션]·MINOR
param). **4013 passed**·ruff clean.
**[Market Map 상한가 거리 슬라이스 완료(`8327935`, 2026-06-15 — 하드 천장)]**: 매물대(소프트 천장) 다음. 후보가 오늘
상한가(prior_close×1.30 호가내림)에 얼마나 가까운가 = 남은 상방. 신규 `specialists/limit_up.py`(base=series[-2].close·
price=series[-1].close 분리[같으면 30% 퇴화]·round_to_kr_tick SSOT·dist=(limit_up-price)/price·NEAR≤5%/MID/FAR>15%·
비표준 게이트[최근 N봉 close-to-close>±30.5%→None: ETF/ETN/신규상장]·dist<0 backstop·ATR 불필요·honest-None·look-ahead-safe)
+ `limit_up_engine`(DAILY_STRUCTURE·CONTEXT·family={}). KeyLevels **limit_up_price 단일 가격만**(거리는 stamp 안 함 —
상한가 마감 dist==0이 ranker value≤0 드롭에 걸림=Codex MAJOR). engine 49→50·signal_unit PER_STOCK 61→64 → tag_edge_report
자동측정. regime-dependent 2가설(momentum/exhaustion)→family={} 측정. **방법=SOP 풀루프**: 4 박사(`wf_3ef77445`)→Codex 3R
검수/아이디어/재구현(MAJOR dist==0 드롭·NON_STANDARD 명명·게이트 recent window)→최고등급. **4040 passed**·ruff clean.
**다음 Market Map**: VI(vi_cls_code 코드표 probe)·테마heat(theme_cluster 확장) 각 독립 슬라이스 + 분봉 VAP·장중 상한가
(KIS 현재가)=데이터-게이트. do_not_chase cap(limit_up_price 소비)=별 슬라이스. 매물대·상한가 효과 측정은 forward 데이터 누적 후.
─────────────────────────────────────────
**[직전 완료 트랙: measure-first edge 측정 6슬라이스 — 상세 박제 ↓]** 원래 커서: **[2026-06-14 measure-first 트랙 착수 — 대표님 "Sector Strength가 돈 버는가 증명"]**
대표님이 IN-0005 measure-first 정제(Conviction AUC 0.49 교훈="그럴듯한 점수≠돈 버는 점수", 구현순서
Macro→Sector→Theme→Flow→**Measure→Cohort→Edge**→EV→EQS, 1순위 Sector RS, EV는 마지막)로 **"점수 만들기"가
아니라 "edge 증명"을 먼저** 지시 → 자율 착수(scanner-side·trade-inert·family={}·order-path 무관). **6 슬라이스 완료**:
①`stratified_test.py`(`b53b38f`)=day-clustering-correct exact 2x2(같은 forward_date 종목=regime 공유→pooled
binomial=거짓 edge; hypergeometric+convolution=exact conditional CMH+MH OR). ②`sector_cohort.py`(`87214da`)=
SECTOR_LEADING edge(priority①). ③flow_cohort+generic 추출(`4b9ea54`)=priority③ 수급(sector 코어를
`tag_day_stratified.compute_tag_stratified`로 추출→sector/flow thin wrapper, sector 17 tests byte-동등). ④**다중-태그
FDR edge table(`b03e1f1`)**=대표님 "edge table"(어느 신호가 실제 돈 버는지). `signal_unit_registry`(PER_STOCK 31태그
SSOT, 실 TAG_* import·breadth/regime은 DAY_LEVEL 구조적 제외)+`tag_edge_report.measure_tag_edges`(태그별 stratified
p→BHY q across family→significant). tag_verdict binomial lift의 day-clustering-correct+FDR 상위판. **Codex /codex-quant
2R 핵심수정 C**: edge를 pooled rate diff로 하면 dropped strata+Simpson's paradox로 significant p와 sign 역전(반례
OR 2.25지만 naive RD=-0.47)→**edge=MH stratum-weighted risk difference**(rd_num≡Σ(aᵢ-E[aᵢ])=exact test centered
statistic→sign GUARANTEED 일치). fdr_level∈(0,0.5)=significant⟹edge>0 보장(#4 footgun 차단). pooled rate=DESCRIPTIVE only.
+21 tests. ⑤**차트패턴+detector 태그 registry 등록(`d2ad9dd`)**=대표님 "차트패턴 16종"=detector *_DETECTED 27종
(chart_pattern 16·breakout_volume 10·reversion 1)을 signal_unit_registry에 추가→edge table 어휘 31→58. 어댑터
importable 상수 부재(inline f-string)→리터럴이되 **drift-guarded**(test가 어댑터 소스 AST+regex 재파싱해 등록셋
EQUAL=원칙 A는 import 아닌 가드로 충족). 비-_DETECTED specialist(ANCHORED_VWAP/CONNORS_RSI/MTF/trend/reversal)=
heterogeneous→deferred. +2 tests. ⑥**breadth between-day edge(`cc16733`, priority ② — 우선순위 리스트 완성)**=
breadth는 DAY_LEVEL(시장당 1값)이라 within-day 2x2 불가→**between-day**. RG-M1 consumer(provenance.market_regime의
scan-time breadth health READ→day별 hit-rate와 Spearman+**day-level permutation p**[breadth 라벨 날들 셔플·n<=8
exact·이상 seeded MC]). **핵심 방법 반전**: within-day stratified는 day-clustering을 confound로 제거, breadth는
day-clustering이 SIGNAL이라 day ON 클러스터(관측단위=DAY·per-candidate 측정=anti-conservative 역). Codex
/codex-quant(A/B/C/E TRUE·D dedup 수정=(date,symbol) 중복 hit-rate 부풀림 차단). regime=exposure-timing 신호. +13 tests.
**3906 passed**·ruff clean. (⚠️동시세션 dashboard/index.html 미접촉=명시 pathspec)
**★measure-first substrate + 대표님 우선순위 리스트(①Sector ②Breadth ③수급 ④거래대금[VOLUME_MONEY_SURGE_DETECTED로
부분 커버]) 완성**: stratified core + sector/flow/generic + 다중-태그 FDR edge table(58태그) + breadth between-day.
**잔여=전부 데이터-게이트 or owner-attended**: ①forward runner 배선(provenance breadth·tag_verdict pairs 소싱→
edge table/breadth report 산출, 데이터 충분 후) ②promotion(DSR/PBO/≥2 cohort, 데이터 후) ③비-_DETECTED specialist
태그 등록(heterogeneous, 저가치) ④theme(theme_cluster) edge·EV/EQS=**owner-attended**(원칙 G·큰 결정 레이어).
**→ loop은 데이터 누적 대기/owner 지시로 수렴.** **큰 결정 레이어(EV/EQS·strength 가중 승격)는 여전히 대표님 attended**(원칙 G: forward edge[DSR/PBO/≥2
disjoint cohort] 통과 후). → 잔여는 데이터-게이트(runner/promotion) + owner-attended(theme/EV/breadth 설계)로 수렴.
─────────────────────────────────────────
**V2 완전성 감사(`docs/v2_migration/07_completeness_audit.md`) → V2 아직 삭제 불가 확정.**
이번 턴 이식분(DART·Piotroski/SUE·RS·OFI/OBI·DSR/PBO·env 루트수정·종합 적대검증 6건, 커밋
`d5690bb`~`6410696`)은 라이브 probe+Codex 검수 완료. **그러나 5-auditor 전수감사가 T1-T7 계획이
놓친 미이식 알고리즘 다수 적발**(synthesis 재검증+Codex 반증: OFI/OBI·CSCV-PBO는 이식됨=오탐 정정).
**자율 이식 완료(`13b8a77`·`adf59fe`)**: ①측정 primitive 4종(walk-forward/**purged-CPCV** LdP Ch.7=V2
불완전 purge 개선·rank-IC/ICIR·per-trade MFE/MAE·depth-slippage, DSR/PBO 동류 순수, runner consumer 배선)
②스캐너 신호 3종(Connors RSI2 합성·Anchored VWAP V2 byte-faithful·MTF 주봉, daily specialist family={}).
**AB-0001 완료(`eb772a9`)**: look-ahead-gated historical replay feed→측정엔진 즉시 가동(자가발전 substrate
완성). **데이터-probe 게이트 부분통과(`ee8d3f5`·`934331a`)**: 6 TR probe 실측→신용잔고(credit_balance)·
외국계 거래원(broker_flow) 2종 가용→이식. frgnmem/VI는 TR작동·장중데이터 대기(다음 장중 probe), 대량체결
needs-params, 시간외 V2자체 500/404 dead. **리스크/청산 측정-이식 완료(`cb3c1a5`)**: chandelier(look-ahead-safe 청산 sim, Codex causality 실버그
수정)·CVaR/VaR·maxDD/throttle를 순수+backtest consumer로 이식(ExitRule opt-in으로 청산룰 DSR/PBO 비교,
라이브 order-path 무관). **스캐너 신호 4종 추가 이식(`b76fa77`)**: Residual/Dynamic Momentum(factor)·Volume Dry-Up·Market
Breadth(scan-level context)=감사 "medium" tier 과소포팅 보완. **V2 섀도우 대시보드 이식(`951c7e7`,
동시 트랙 보존)**=감사가 누락한 web/ 디렉토리 커버(net-of-cost P&L·look-ahead 게이트).
→ **모든 PURE V2 알고리즘 이식 완료**(신호+측정+리스크수학). **자가발전 클로즈드 루프 완성(`7f95149`)**:
improvement_loop(hypothesis→run_overfitting_analysis→**≥2 disjoint-cohort probation**→promotion record=
calibration 입력, family auto-flip 안 함). measure-then-weight ⑤ 루프 닫힘 — 신호 누적→DSR/PBO/purged-CPCV
측정→out-of-sample probation→promotion 증거. **V3-excellence 측정 정교화**: ⑴F2 이중선택편향 제거(`9b67de4`,
held-out propose/measure split+selection_mode 영속) ⑵**multi-horizon edge 측정**(`c6f54c7`, {1,3,5,10}일
지평별 edge→신호별 최적 보유기간="고수익", **N·H deflation**=교차지평 full 차감·거짓유의 불가·default 불변). **잔여=라이브 통합만, 전부 월요일 게이트**: ①리스크룰
order-path 배선(post-shakeout AB-0003) ②frgnmem/VI 장중 데이터(월 개장) ③T5 attended 셰이크아웃(월)
④BOK(post-shakeout). reentry/correlation=라이브 consumer SKIP. ⛔ NR7·OBV·hmm/gmm·fama_macbeth·US 기각.

**트레이더 검수 트랙(별도, 2026-06-08)**: 5-auditor Workflow+Codex /codex-safety로 "점화前 critical" 7건
→실제 2건 규명. **C8(`2df1eb6`)**=live equity 소싱실패 시 양수 stale fallback CRITICAL alert. **C1-minimal
완료(`14d335d`)**=만료(expires_at) 후보 진입차단(부팅 1회 고정로드 후보가 stale 스캔으로 진입 구동하던
갭 D1-#2 차단, 보유포지션 관리/청산 무영향): CandidateItem.expires_at 필드 + 로더 per-item 부착(observe_loop)
+ order_tick effective_now 만료skip. **Codex가 라이브 다운 실버그 적발**: naive ISO expires_at이 aware 시계와
비교→TypeError→order_tick이 보호SELL 패스 직후 죽어 추적스톱 정지 가능(기존 loader.py:142도 C1 이전부터
무방비)→`is_expired` fail-safe 강화(naive→UTC 해석·참조시계 coerce·except(ValueError,TypeError)→True=만료=
진입만 차단)로 둘 다 해소. pytest exit0(회귀0)·ruff clean·Codex 재검증 "결함 없음". 신규 테스트 12건.
**C3 S6b 완료(2026-06-09, 커밋 직후)**=부분 진입체결 빌드+성장+합성스톱(order-path 신규기능): `_build_position_on_fill`이
cum>0이면 즉시 빌드(합성스톱 같은 틱 무장, 이전엔 FILLED만→무보호창=critical)+`_grow_position`(같은 주문 추가체결을
qty_open=cum·VWAP entry 재산출, VWAP≤stop이면 freeze fallback=qty만 성장·entry 동결, current_stop 절대 안 낮춤,
INITIAL_RISK 동안만)+**모든 exit를 working-BUY 게이팅**(SELL과 growing BUY 동시생존 paper-view 폭발·pop-중-성장·
resurrection 동시차단, deferred-exit cadence)+managed-초과수량 naked 탐지(재시작 잔여체결)+resurrection-safe ledger
(entry_order_symbol/applied_cum, terminal에서만 consume). **Codex /codex-safety 2 CRITICAL+3 MAJOR 전부 해소/분류**:
UNKNOWN BUY가 exit 영구defer·UNKNOWN BUY 보유주식 naked미표면·managed초과분 UNKNOWN가림·stale defer미표면 4건 수정,
재시작mid-partial·VWAP double-average=기존 paper한계로 분류(C3회귀 아님·fail-loud·prod order-inquiry가 fix, Codex동의).
2554 passed·ruff clean·+9 테스트. 정직한 한계 코드 명시(paper working-order 조회無→재시작중 broker BUY잔여 게이트맹점=
fail-loud, partial-cancel terminal 관측불가→완전체결까지 청산defer; attended 셰이크아웃선 도달불가, prod서 닫힘).
**C1a 완료(2026-06-09)**=정방향 풀 재로드(trader-side, discord 무의존): 트레이더가 부팅 1회 후보 고정→종일 stale
문제 해소. `CandidateReloader`(observe_loop, mtime 시그니처 변화 시 _load_candidates 재실행+최신 리스트 캐시·
`current()` 항상 현재집합 반환) + run_order_loop이 매 틱 reloader로 후보 소싱(boot snapshot 미고정). 관리포지션
독립(후보서 빠져도 유지)·진입게이트 불변(중복/MAX_POSITIONS/expiry-block)·[] 반환=진입 PAUSE(fail-safe). Codex
/codex-safety MAJOR 1건 수정(restart 후 stale boot 후보 복귀=reloader 리스트 캐시로 해소). 2557 passed·+3 테스트.
**C1 잔여(다음)**: C1b 역방향 이벤트 emit(trader→shared/events JSONL, EXPIRED_SCAN+forward edge 측정)·C1c discord
소비(reader→Discord+메트릭). ⚠️대표님 결정=**양방향 제어** 채택 → C1b/C1c는 discord→trader 신호를 "안전방향만"
게이팅(진입 veto·신규진입 일시정지·스톱 강화 허용 / 강제매수·매도·하드SL완화·물타기 구조적 차단) + /codex-safety 필수.
역방향 flow·이벤트 모니터링·디스코드.

**T5 attended 셰이크아웃 음성경로 PASS(2026-06-09 화, owner attended)**: 첫 order-capable 점화. 하락장
(KOSPI 7484<MA20 7938·20d −0.08%→kospi_trend_ok 종일 FAIL)이라 진입 0건 예측→실현(라이브 probe로 확정,
NA 아닌 진짜 FAIL). 검증: ENABLE_TRADING=true boot 게이트 정확개방→런후 false 롤백·라이브 KisIndicatorFeed
wiring 무크래시·regime 게이트가 전 후보 정확차단·naked 매틱 []·KIS transient 4건(ConnectTimeout/Error)
fail-soft 흡수·supervisor 20틱 clean stop·durable runtime_state positions{}/open_buys{}·alert 0·reconcile 0·
git clean. **미검증=양성경로(주문제출→체결→C3 합성스톱무장→position build)=상승장 재실행 대기.** 점화前 의무
`/codex-safety` 최종 홀리스틱 감사: Codex 6 latent findings(전부 0진입서 미실현→오늘 점화 CRITICAL 0). 실코드
대조 후 분류 — 채택(양성경로 점화前 숙제): #5 in-run managed deficit(order_loop.py:849 SELL=position.qty_open,
held<qty_open시 과다SELL→reject)·#3 crash-recovery intent.qty 미캡(:342 qty=holding.qty)·#4 reloader current()
defense-in-depth try/except→[](실 fail-soft는 _classify가 집행=대부분무효 MINOR)·#6 mtime-only sig→size/hash.
기각: #1/#2 crash-window 이중제출=알려진 paper한계(prod working-order inquiry가 fix, runbook §6). → **양성경로
점화 전 #5·#3·#4·#6 수정.** **대표님 신규 전략 아이디어(설계대기)**: VALUE_PULLBACK 아키타입 — 우량주
(Piotroski/DART/SUE)+주요지지선(level_respect/pullback/oversold[Connors RSI2/tail_reversion]) 셋업의
activation_required에서 kospi_trend_ok 제거→하락장이 sit-out 아닌 주력 사냥터. 부품 다 있음(스캐너가 후보별
activation_required 스탬프=candidate.v1). 리스크=falling knife/value trap→지지선 바로아래 타이트SL·보수사이징·
물타기금지. **family 비우고 forward 측정후 가중=원칙G**(측정전 켜기 금지). C1b/C1c 양방향 "하락 regime"
입력과 연결. 트레이더=음성경로 1회 점화 완료(NullIndicatorFeed→라이브 indicator 켜고 0주문 구조 실증).

**A단계 측정·회계 기반 다지기(2026-06-09, 신규 매매시스템 토대)**: 대표님 신규 설계=**워치리스트 추적 시스템**
(성장가능성/주목 종목을 며칠에 걸쳐 추적, 대형주 아님)+**계획적 분할진입**(1·2·3차, anti-martingale만)+**단일
유동 자본풀**(스윙 보유가 단타 매수력 차감·근접도 기반 예약)+**active 관리**(스윙저점 추적스톱·scale-out)+
**scan 품질 사후검증**(핫종목 누락 원인). multi-agent 시나리오 카탈로그=`docs/watchlist_scalein_design_catalog.md`
(workflow 산출·미검수 WIP, 0 infeasible·25 safety-conflict→3 root=martingale/concentration/duplicate-block).
설계 전 **측정·현금회계 무결성** 먼저: **A1 완료(`6f7c321`)**=증권거래세 0.18→0.20 1차출처 검증(2026 실세율,
WebSearch로 0.15 기억 반증). **A2 코어 완료+Codex(`32d8eb2`·`cab2640`)**=size-aware 측정비용 single-source:
`VerdictParams.round_trip_for(turnover)`→DEFAULT_KR_COST 경유 `backtest.size_aware_round_trip_pct`(Bouchaud
sqrt-impact+Almgren taker+half-spread), `is_missed(cost_pct=)` 오버라이드+검증(flat=보수 fallback만). Codex
/codex-quant 반영(cost_pct 유한·≥0 검증·fallback 정직화 docstring). **A2 배선 완료(`b7d0bb7`, Codex CRITICAL
해소)**: size-aware 비용을 생산 verdict 경로에 연결 — flat 일괄사용 제거. scan-time turnover_krw를 RejectRecord에
영속(look-ahead-safe·to_dict/from_dict 하위호환·무효→None), RejectVerdict.cost_pct 각인(judge가 round_trip_for로
1회 산출→_classify[MISSED]·did_hit[baseline hit] 동일값=단일소스 원칙D), 3경로(scan emit·universe baseline·
tag) `resolve_turnover_krw`로 공식 거래대금(rrow.turnover_krw) 우선→close*volume→None(flat) 통일(reject vs
universe 비교 basis 일관), report `cost_flat_fallback_count` 표면화. Codex /codex-quant 2 MAJOR 채택(둘 다 실코드
검증·기각0): ①OhlcvSnapshotRow.turnover_krw 실재(krx_ohlcv:52/parser)→"미캡처" 주석은 grep 추정오류 정정(원칙A)
→공식 거래대금 통일 ②tag_verdict load에 scan_kst_date==trading_date gate 누락(look-ahead)→backtest_overfitting_runner
동형 가드 추가. 2573 passed·ruff clean·+5 테스트(thin/liquid verdict flip·turnover roundtrip·fallback·resolve
우선순위·tag gate). **tier spread는 후속**(size-aware impact 항이 thin 페널티 본체·V2는 호가 실측이라 "7/20/50
tier"=Codex 오인용 정정·adv20도 후속). **A3 완료(`0c9ad83`, Codex /codex-safety 통과)**: 누적 drawdown
circuit-breaker 라이브 order-path 배선 — daily-loss(당일·매일리셋) 보완하는 campaign 자본보존. peak
account_equity HWM 대비 하락폭 한계(기본 8%) 도달 시 신규 진입 HARD BLOCK(청산/킬 강제 안 함·기존 포지션
관리 무영향). `RuntimeState.peak_equity_krw` durable(save/load·finite>=0·구파일 graceful 0)→restart가
drawdown 0으로 리셋하는 안전구멍 차단(daily-loss MAJOR-2 동형). order_tick HWM=max·DD compute·breach
CRITICAL alert(transition-dedup)·PortfolioState thread·OrderTickReport 관측노출. Codex /codex-safety CRITICAL
0: MINOR-2 채택(비유한 inf equity HWM 오염방지 math.isfinite). MAJOR 2건=문서화 잔여(기존 패턴 동형·새 구멍
아님: stale-positive=C8 alert 표면화·in-tick save 윈도우=daily-P&L 동형 self-heal). 2585 passed·+12 테스트.
**A4 완료(`8669622`, Codex /codex-safety 통과)**: 현금회계 파서 — inquire-balance output2 현금/예수금 소싱+관측.
`AccountCash`+`parse_account_cash`(dnca_tot_amt 예수금 gross·nxdy/prvs 결제투영, tolerant·현금0 valid·
필드명 실 fixture 검증)→`get_balance_and_equity` 3-tuple(같은 호출 1회)→OrderTickReport 관측(결정 미사용=
foundation). ⚠️ord_psbl_cash(주문가능현금 authoritative)는 inquire-balance 부재=별도 inquire-psbl-order
(probe 확정)→orderable 라벨 안 붙임(원칙A). Codex CRITICAL/MAJOR 0, MINOR 2 채택=문서정정(order_loop
docstring stale·카탈로그 엔드포인트 오기). 2591 passed·+6 테스트.
**→ A단계(측정·현금회계 무결성 기반) 전체 완료**: A1 세율·A2 size-aware 비용·A3 drawdown breaker·A4 현금파서.
**신규 매매시스템 본설계 착수(2026-06-09, 대표님 선택=워치리스트+지지선 1차진입 묶음)**: 카탈로그 검수 →
**설계 워크플로우(`wl-restlimit-design`, 8에이전트 grounded 탐색→합성→Codex /codex-safety+/codex-quant 2회
적대검증)** → 정정 설계 SSOT=`docs/watchlist_restlimit_design.md`. **검증이 실결함 다수 적발(매우 가치)**: 원칙G
위반(thesis가 랭킹영향=측정전가중→순수 관찰/측정 레이어로 정정)·안전 CRITICAL 3(stop을 snapshot.price 사이징→limit
체결가 아래면 build 거절 naked / 부분체결 resting-LIMIT working-BUY로 합성스톱 매틱defer / cancel-부분체결
레이스+paper 미reconcile)·동시성 레이스(same-day 다중스캔 lost-update)·원칙A 자기오기(store 경로/필드). **핵심
사실**: resting-limit=순수 배선갭(submit_buy LIMIT 지원·build-on-fill order-type-agnostic 다 존재). **슬라이스**:
W1→W2→W3→M1(scanner-side trade-inert) → L1·L2(order-path, CRITICAL수정+/codex-safety+redteam) → L3(2 라이브
probe[KIS 지정가 세션수명·paper 미체결주문 가시성] BLOCKED). **W1 완료(`7c3d334`)**=durable thesis store
(ThesisRecord/WatchlistStore, position_store 3-layer 동형, days_tracked=len(set) idempotent, first_seen_at_utc
look-ahead 앵커, scanner-private·trade-inert·원칙G, 16 테스트). 2607 passed. W1 독립검증=deepseek-r1
narrow 3불변식 추론확인+16테스트+자체재검(아래 티어드).
**자체 감사/검수/리서치 티어드 시스템 구축(`6dca19b`, 대표님 지시=Codex 쿼터 자급화)**: 정직선언(원칙0/A)—
Claude 내부에이전트는 Codex 대체불가(맹점공유)·로컬7B 저능력 → '대체' 아닌 '티어드 자급'. **dogfood 실측**:
qwen2.5-coder:7b 자유형검수=전부 오탐(거짓CRITICAL·idempotency 정반대오독), deepseek-r1:7b 좁은 TRUE/FALSE=
추론정확·라벨뒤집힘. **정책 SSOT=`.claude/rules/internal_review.md`**: 4티어(규율·ollama narrow[deepseek
좁은질문만]·Claude서브 병렬·Codex 고위험예약), 철칙=맹신금지(라벨X 추론O)·ollama narrow-only·**order-path는
Codex 비타협**(쿼터소진→PROVISIONAL+점화차단·거짓통과 금지). reviewer 서브에이전트 2종 티어드 백엔드 갱신.
**효과: scanner-side(W2/W3/M1)는 이제 쿼터 무관 자급, order-path(L1-L3)만 Codex 예약(6/11 리셋, 어차피
attended+probe 게이트).** ★**후속 정정(아래 서브에이전트 정밀화 참조): order-path도 Codex-optional**(자체
deep-review+ollama narrow+attended가 기본, Codex는 순수 가산 — 영구 차단 아님).
**W2 완료(`7a083d1`)**=watching→ready→retired 상태머신(`thesis_tracker.py`, scanner-side·trade-inert·pure,
설계 §2.2). `update_thesis_tracking(prior + 오늘 ranked candidates → 갱신 thesis map)`: cross-day carryover·
dedup-by-trading_date(seen set 파생 idempotent)·score_history upsert by (date,scan_mode)+cap30 trim·
`build_thesis_text` 결정론 템플릿(archetype/support/maturation/days, honest-None). 전이 precedence=block-risk
(DISCLOSURE_BLOCK_RISK) > sticky-READY > promote(days≥3 ∧ 성숙태그) > WATCHING; RETIRED revival·staleness·
RETIRED-경유-후-prune(retention==stale에도 robust=이미 RETIRED인 것만 prune). 성숙태그 어휘=specialists/
adapters.py 실 vote 문자열(*_DETECTED·VCP_NEAR_PIVOT·CONNORS_RSI_*OVERSOLD·ANCHORED_VWAP_*·MTF_ALIGNED)
verbatim 확정(원칙A; 설계 doc "DISCLOSURE_BLOCK/halt risk_flags" 오기 정정=실제 engine_votes 태그 + halt는
R1 HARD필터 upstream). thesis_store `_MAX_SCORE_HISTORY`→공개 `MAX_SCORE_HISTORY`(단일소스). **자급검증
(쿼터0)**=규율+ollama narrow 2(idempotency·block precedence 추론확인)+4렌즈 적대 워크플로우(look-ahead/원칙G/
idempotency/correctness). 실결함 실코드 재검후 채택: ⓐMAJOR retention==stale→RETIRED 건너뛰고 prune(밴드
공집합)→robust 루프 ⓑMINOR `:g` 100만원↑ 과학표기/정밀손실→`:.0f` ⓒNIT 빈 maturation set 거부·revival
앵커 테스트. intraday 4스캔 collapse=다일깊이 우선 의도(동작유지·docstring정정·기각근거 1줄). +27 테스트.
**W3 완료(`54c9f3e`)**=thesis 상태머신을 scan_orchestrator에 배선. `run_scan(thesis_store=WatchlistStore|None)`
opt-in seam + `_update_thesis_tracking`: write_candidate_file **반환 후** 쓰여진 후보파일 re-read→parse→
`update_thesis_tracking`→store.save(thesis=파일 SSOT의 파생·created_at_utc 권위 앵커·crash-window self-heal).
전 블록 try/except fail-soft(market_breadth 동형). scan_runner는 production(capture_rejects) 경로만
`WatchlistStore(SHARED_THESIS_DIR 기본 shared/watchlist_thesis)` 구성·패스(on-demand /scan=thesis-inert).
**원칙G=구조적 보장**(후보파일이 thesis 전에 쓰임·thesis는 read-only·write-back edge 0; same-symbol arm 포함
byte-동일 테스트). **trader↛thesis 경계**=정적 AST import 가드(`test_process_boundary.py`, no-op 가드 포함);
독립확인 트레이더는 shared/candidates만 glob(observe_loop.py:428)·thesis 0참조. `.gitignore`에 watchlist_thesis
추가(라이브 데이터 커밋 사고 방지). **검수=/gpt-structure 대체 자체 3렌즈 워크플로우(Codex 쿼터0)+ollama narrow**:
boundary/fail-soft/원칙G 전부 SOUND. MINOR(gitignore) 수정·NIT 2테스트 추가. **다음 세션이 잊지 말 것**:
thesis 실패는 per-scan log.warning만(systemic 에스컬레이션 없음)→**M1 때 "N스캔후 store 빈채로면 health 신호"
추가 검토**(소비자=M1이라 지금 연기). thesis dir==candidates dir 오설정은 이미 SCHEMA_INVALID fail-safe(부트가드 skip).
**자체 검수 하니스 강화(`caacd21`, 대표님 지시=Codex 약하면 self-review를 정밀·다관점으로)**: 단발 3~4렌즈가
약했음 → 재사용 저장 워크플로우 `.claude/workflows/deep-review.js`(6규율: 다양한 실패모델 페르소나·반증강제[구체
재현 없으면 UNPROVEN+MINOR 상한]·find→refute 2단·completeness critic·cold 적대 프레이밍[저자 결론 미주입]·메인이
전부 ground-truth). 정책 SSOT=`internal_review.md §7`. **정직한계**: 맥락 독립이나 모델 독립은 아님(같은 Claude=상관
맹점)→scanner-side 자급, order-path는 비상관 2차모델(Codex/ollama narrow) 권장. 호출=`Workflow({scriptPath, args})`,
`name` 레지스트리 미등록이라 scriptPath로. args는 JSON 문자열로 와도 정규화(footgun 수정됨).
**W2/W3 강화감사 반영(`c31b7cc`)**: deep-review를 W2/W3에 실제 적용(30 에이전트, 23 raw→16 confirmed[7 반증 폐기],
전부 MINOR/NIT=trade-inert라 CRITICAL/MAJOR 0). **가벼운 리뷰가 NIT 기각/누락한 실결함 적발→수정**: ①RETIRED→READY
1-day 점프(block-risk 롤오프 후) → RETIRED는 WATCHING으로만 부활(재성숙 cool-down, 임팩트종목 READY코호트 오염차단)
②score_history observed_at_utc sort-on-insert(backfill 시 최신 drop·"most recent" 계약위반 → 항상 시간순·최신 cap)
③build_thesis_text math.isfinite(nan/inf support 날조 차단). +10 테스트(W3 end-to-end READY/RETIRED·save/parse
fail-soft·same-day idempotency·원칙G no-state-field·path-read 경계가드). 각 실코드 재검+ollama narrow 교차.
**서브에이전트 정밀화·체계화(대표님 지시=Codex 과의존 회피, 자체 spawn 지침 정교화; A=lean 노선 채택)**: 크립토
세션의 shared-doctrine 접근을 V3에 적응(맹목 이식 아님 — V3는 한국어·routing matrix·tiered·deep-review 보유,
README "과설계 회피·신규 에이전트 남발 금지" 존중→**새 코드화 에이전트 0**). 산출: ①**`.claude/agents/_SHARED_DOCTRINE.md`**
=모든 서브에이전트 공유 규율(사실·역할경계·맹신금지·**Codex-optional 독립성 §4**·출력계약·드리프트·안티패턴), 임시
spawn에 한 줄 임베드 ②**`.claude/agents/_ROLE_PLAYBOOKS.md`**=자체 spawn 역할 방법론(explore/test-gap/parallel-impl/
adversarial-review) — Codex 없이도 정밀 ③2 에이전트 enrich(anti-patterns+반환전 자가점검+doctrine 참조) ④**Codex-optional
정책 전환**(internal_review §2-3-6·doctrine §4·workflow.md·safety-reviewer 동기화): order-path도 "가용한 가장 센
독립검증"=기본 자체스택(deep-review+ollama narrow+규율+read-only 구조강제+**attended 점화**)+Codex는 가산, **영구
차단 아님·잔여위험 정직 명시** ⑤**`scripts/aibrain/prompt_drift_audit.py`+테스트**(prompt 파일의 참조 파일경로 stale
방지 CI게이트, 확장자 토큰만=false-positive 0; +3 테스트 비공허성·broken-ref catch). deep-review 호출은 `name`
레지스트리 미등록→**scriptPath**로 정정. 2659 passed.
**M1 선결 완료(`370f896`)**: ScorePoint `scan_profile` 필드 + upsert 키 `(trading_date, scan_profile or scan_mode)`
→ NXT_AFTER↔CLOSE_REVIEW 같은날 "CLOSE" 키 충돌 차단(같은 profile은 여전히 collapse, "" 레거시는 scan_mode 폴백).
deep-review 적발 🔴 해소. +3 테스트.
**M1 측정 core 완료(`497378a`, `v3_discord/scanner/thesis_cohort.py`, pure·trade-inert·measure-first)**: 멀티데이
thesis가 forward edge 예측하는지 측정(원칙G·family 비움). `thesis_forward_outcome`(last_seen 앵커 N일 forward·
net-of-cost via VerdictParams.is_missed)·`compute_thesis_velocity`(per-day rank monotone-improve fraction)·
`compute_maturation_lift`(상태/velocity 버킷 lift+binomial+BHY q+caveats·excluded_n). reject_tracker(compute_eod·
VerdictParams)+common/quant(binomial_sf_ge·bhy_qvalues) 재사용. **검증=deep-review 29에이전트(scanner-side
Codex-free)가 실 MAJOR look-ahead 적발**: first_seen-anchor 모드서 velocity/state가 forward 윈도우 안 관측 사용
(rising 버킷 순환부풀림)→**anchor를 last_seen 고정**(피처는 last_seen서 확정→forward는 strictly after, 구조적
누수차단). MINOR(velocity 정렬방어·lift excluded_n 표면화)+커버(max_drawdown·size-aware cost) 채택. 16 테스트.
**★측정 anchor 결정**: forward 앵커=last_seen(스냅샷, 설계 "first_seen 앵커"=cohort 그룹핑 별개축). 설계 §4 기록.
**━━ 다음 세션 인수인계 ━━**: M1 measure-first substrate 완성(measure-then-weight 루프 닫힘). **잔여 M1=데이터
누적 후 연기**(원칙 D): 라이브 forward-bar runner(dual gate created<09:00 KST ∧ scan-date==anchor + _forward_session_complete
≥15:30 fetch)·cohort DSR/purged-PBO·≥2 disjoint cohort probation·F2 held-out — small-T no-op라 `run_overfitting_analysis`/
`improvement_loop` 재사용해 thesis 며칠 쌓인 후 배선.
**L1·L2 완료(`c4a48f3`, order-path)**: 워치리스트 풀백 resting-LIMIT 진입. `_submit_market_buy`→`_submit_entry_buy`
일반화(단일 submit 경로, order_type을 decision.action서 파생, Fix-D 순서 공통). `_evaluate_and_submit_entry`가
PULLBACK_LIMIT을 entry_price=watch.limit_price(체결될 풀백가)로 공유 sizing/risk/decide 통과 → submit만 fork.
**CRITICAL-1(naked 방지)**: limit_price 기준 사이징 → stop<limit_price; decider 기존 가드(stop>=entry→REJECT)가
곧 하드블록(제출된 ENTER_LIMIT_PULLBACK은 항상 stop<limit, 구조적·테스트 실증). MAJOR-7 시장가 회귀핀+order_type
가드. **검증=deep-review order-path 23에이전트=CRITICAL 0·MAJOR 0**(refuter들이 correct-by-construction 확인),
MINOR 2+NIT 채택(LIMIT submit-failure·e2e fill→build·문서정확). +5 테스트. ⚠️**모델-독립 교차 부재**(ollama
타임아웃·Codex 차단 6/11) 잔여위험 명시·**라이브 점화 안 함**.
**━━ 다음 세션 인수인계 ━━**: 워치리스트 W1·W2·W3·M1core·L1·L2 완료. **남은 건 전부 게이트**: ①**L3**(reaper
`_reap_stale_limits`·CRITICAL-2 부분체결 cancel·CRITICAL-3 reconcile confirm_cancel·reap cooldown)=**2 라이브
probe BLOCKED**(KIS 지정가 세션수명·paper 미체결주문 가시성) ②**L1·L2 라이브 점화**=attended+소액+kill-switch+
셰이크아웃(Codex 6/11 리셋 후 gold 교차 권장) ③**M1 라이브 runner+DSR/PBO**=thesis 데이터 누적 후 ④int() tick-snap
(설계 MINOR-8). **actionable(non-gated) 후보**: 다음 장중 probe(L3 unblock)·VALUE_PULLBACK 아키타입 설계
([[project-trader-audit-20260608]])·C1b/C1c 양방향 제어. baseline=**2682 passed**, git clean.
**전체 감사+Stage0 ①②③ 완료(2026-06-10, /goal)**: 5축 전수감사(memory `project-full-audit-20260610`,
MAJOR 7 전건 실코드 확정) → 3슬라이스 수정 커밋. **①`7be431f`(order-path)**=점화前 숙제 #5 과다SELL
캡(_submit_market_sell 단일강제+deficit_no_shares)·#3 recover qty=min(holding,intent)·#4 reloader
try/except→[]·#6 sig+st_size + **M3**(두 피드 실패 fetch 일일캐시 제거→cooldown 재시도+escalation
alert+배선) + **deep-review 58agent confirmed MAJOR 2 수정**(ⓐdeficit-캡 FULL_EXIT 체결 phantom
잔여→position_qty_at_submit=min(qty_open,attributable)로 정직 pop ⓑM3 재시도 KIS timeout 틱 ~46s
스톨→지수백오프 600s cap+feed-wide 20s 실패게이트). **②`bb9db62`(M1 key_levels)**=flat 병합을
결정론-보수(min/max harder-entry)로 + **playbook_levels**(thesis 짝, 스키마 optional·subset-of-allowed
검증·하위호환) + watcher가 primary playbook 짝 레벨 우선(ref_source='paired.*') → L1·L2 진입가
무결성+레벨-thesis 측정축. **③`0016442`(측정 M5/M6/M7)**=DSR/PBO 기간을 **세션 단위**로 통일
(같은날 행=동시포지션, n_obs=세션·n_trials=len(configs))·진입 basis **entry-date 시가**(체결가능,
갭 미가산; prior_close 진단 opt-in)·per-signal **size-aware 비용 rebase**(SignalPath.turnover_krw
신설·미상=보수 thin floor+fallback_count 표면화). 멀티호라이즌 동형. **검증 정직표기**: SliceA=
deep-review 58agent(2 MAJOR 적발·수정·재현 pytest), SliceB/C=deep-review가 서브에이전트 세션한도
(9am KST 리셋)로 **불발→PROVISIONAL**(수학 자명 불변식 2건은 테스트 고정+ollama narrow 큐잉) —
**리셋 후 deep-review 재실행 권장**. Codex 6/11 리셋 후 gold 교차 권장(특히 ①). baseline=
**2722 passed**(커밋상태 2714, 차이=동시세션 미커밋 테스트)·ruff clean. ⚠️**동시 writer 실관측**:
A6a tiered-spread(models.py)+universe_reconciliation_design.md가 타 세션 미커밋으로 working tree에
공존 — 명시 pathspec 커밋으로 무접촉 보존(pitfall 준수). 대표님 결정(섀도우-퍼스트)=Stage3 게이트를
시점→**성과 기준**으로: paper 섀도우 성과 통과→소액 실계좌(체결 캘리브레이션 목적)→증액.

**음성경로 지지선 관찰 검증 + pocket_pivot vote-only(2026-06-11 장중, `3948723`)**: observe_loop read-only
2 pass로 '우량주 스캔→watcher 지지선 관찰' 음성경로 실증(주문0·auth OK·10후보 라이브 시세·crash0·KOSPI 하락장
price 7730<MA20 7963·20d −1.17%→kospi_trend_ok FAIL=음성경로). 관찰 메커니즘은 정상이나 **갭 적발**: watcher가
SWING_TREND_FOLLOW를 support-PULLBACK으로만 해석(_PLAYBOOK_SPEC) vs pocket_pivot은 레벨 날조 금지로 support를
비움 → pocket-only 후보(002220·319660)는 trigger=None→영구 _WATCH_NONE(dangling 진입 계약, 지지선 관찰·진입
구조적 불가). **A안**=pocket_pivot을 gap_up_continuation 선례 동형 vote-only 전환(POCKET_PIVOT_DETECTED 측정
태그 유지·measure-then-weight 무손상, 진입 주장[playbook/activation/level]만 제거). Codex 2회 교차(설계+구현
diff·블로킹0)·비판적 수용(anchored_vwap도 자체 playbook無→357880류는 cross-thesis contamination 제거=손실 아님).
support 동반 producer(volume_money_surge)만 SWING_TREND_FOLLOW 진입 후보로 남음. 다음 PREMARKET 스캔부터 반영·
**2839 passed**·ruff clean. 잔여=order_loop 음성경로 점화(watch/queue 지지선 추적·attended+Codex gold 교차) 대기.

**스캔 품질·regime 안정수익 전수 조사 + RG-M1 producer(2026-06-11, Codex 2-관점 토론)**: 스캔 실측=top_n=10
하드코딩(candidate_writer)·랭킹 scout_score(RVOL+레벨)만·우량주/단타/스윙은 태그만 랭킹 무영향(family 비움,
measure-first 정직 상태). Codex 전략조사(regime=exposure router)↔measure-first 적대비평 토론 수렴=**측정 먼저,
행동변경은 측정 통과 후**(regime router/whitelist/인버스ETF는 80+ knob 과적합→DSR/PBO/≥2 cohort 게이트 뒤).
PHASES `🌐 Regime 안정수익` 섹션 신설(RG-M1~M3·G1~G5·X1, `d757dd1`). **RG-M1 producer 완료(`2117154`)**=scan
시점 regime(breadth_health)을 candidate provenance.market_regime에 **file-level cohort axis** 각인(per-candidate
engine_votes 아님=비평가 권고 준수). Codex 검수 CRITICAL/MAJOR 0(measure-first 정합·look-ahead 없음·하위호환·
dangling 허용=git_sha 동류), 가드 5건·**2844 passed**. **잔여**: RG-M1 consumer(tag_verdict regime stratify —
⚠️Codex 잔여위험: provenance.market_regime만 읽고 verdict 시점 재계산 금지=시점 혼입 차단, 데이터 누적 후 M1
동형)·RG-M2 gross exposure hard cap(**구현 청사진 PHASES 확정**=A3 drawdown breaker 동형 2단계[단계A
_compute_gross_exposure 관측·단계B RiskEngine _chk_gross_exposure hard-block]. ⚠️발견=OpenBuyIntent에 order
price 없음[order_id/symbol/qty/stop_loss만]→working BUY notional=snapshot 근사/stop_loss 보수 fallback 설계 필요.
order-path=Codex /codex-safety 비타협→깨끗한 세션 구현 권장). **order_loop 음성경로 점화**=6/9 동일
조건 PASS + 변경분(C1a/C3/A3/A4)이 양성경로 로직이라 음성경로(진입0)서 안 탐 → 지금 재점화 가치 낮음(Codex
safety CRITICAL 0 확인)→양성경로(상승장 진입→체결→C3 합성스톱→build)와 함께로 보류.

**RG-M2 gross exposure hard cap 단계 A+B 완료(2026-06-11, order-path)**: `MAX_GROSS_EXPOSURE_PCT`(env 기본
100%=무레버리지) → `RiskEngine._chk_gross_exposure`(체인 max_positions 옆) → (committed_gross+proposed)/equity
>cap → `GROSS_EXPOSURE_EXCEEDED` HARD BLOCK. 단계 A=`OrderTickReport.gross_exposure_krw/pct/priced_fully` 관측.
risk_sizer 종목당 20%만이 못 막는 5×20%=100% 누적 과노출을 RiskEngine 레벨서 집행(measure-first·regime 무관).
**검증=Codex /codex-safety 4라운드 + deep-review 34-agent 병렬, 둘 다 GO 수렴 — 실결함 다수 적발·수정(매우 가치)**:
①**CRITICAL** managed만 합산→naked/boot-blocked **보유분(balance 실재)** 0원→타종목 cap 우회 → **holdings−external
(bot-owned held) 기반 재설계**(naked 자동 포함). ②**MAJOR** held fallback이 broker current_price(prpr) 건너뜀→
appreciated 과소 → snapshot→last_price→current_price→avg 체인. ③**MAJOR** resting-LIMIT 스캔서 빠지면 snapshot
無→stop floor 과소 → `OpenBuyIntent.commit_price`(limit/entry) durable 추가=결정론 notional + watch list에 open_buys
포함. ④**MAJOR fail-OPEN** cap=nan/inf면 `>nan`=항상False→침묵 무력화 → `RiskParams.__post_init__` finite>0 검증
(boot fail-closed)+비유한 equity 가드(gross+liquidation). 심볼별 MAX dedup(부분체결 중복 금지). same-tick BUY마다
gross GROW(MAX_POSITIONS HIGH-2 동형). 변경=models/risk_engine/order_loop/position_store + 신규 19 테스트.
**2871 passed**·ruff clean. **잔여·점화 preflight**: ⓐstale 양수 equity 분모=선재 systemic(C8 alert)→preflight=live
equity 소싱·`--account-equity 0`. ⓑlegacy open-buy(commit_price=None, 배포前 state)=stop floor 잔존(watch-list로
대부분 닫힘)→preflight=open_buys 전부 commit_price 또는 cold boot. ⓒpaper orchestrator gross 미집행(MINOR)→후속.
데이터=paper 양성경로 분포 누적 후 대표님 cap 숫자. **다음 우선순위**: RG-M1 consumer(tag_verdict regime stratify,
데이터 누적 후)·order_loop 양성경로 점화(상승장, attended+Codex gold 교차)·paper orchestrator gross 배선(ⓒ).

**대시보드 관찰 가시성 DASH-1 완료(2026-06-11, 대표님 지시)**: 대시보드 '트레이딩 루프 실시간'이 빈칸인 근본=
observe_loop이 후보별 판단(activation/watcher/gate)을 log로만 내고, 대시보드가 읽는 dashboard.json은 휴면 paper
orchestrator만 씀. DASH-1=`build_observe_dashboard_state`(observe_loop.py, ObserveReport→DashboardState 투영)+
`run_observe_loop(dashboard_sink=)`+main()이 매 패스 루트 shared/state/dashboard.json 영속 → 패널이 후보별
state·score·판단(READY_ENTER/WATCH/OBSERVING/BLOCKED)·spread·못 산 이유(unmet/gate)로 살아남(loop_running=True
unblank). 읽기전용·주문0·order-path 무관·8 테스트(`7ba6dad`). **DASH-2 완료**: WatchlistView에 현재가
(current_price)·지지(key_levels.support)·목표진입가(limit) + 템플릿 stWatch 컬럼(현재가/지지/목표진입/미충족) +
라벨 정정. 라이브 검증(임시 state port 9123): 005930 현재가55,700/지지55,000/목표55,000(WATCH:pullback). +2 테스트·
**2885 passed**. **DASH-4 완료(못-산-이유 일별 영속=데이터 축적)**: 4a `observation_history.py`(update_observation_day
순수 누적[passes·reason_counts·ever_ready latch·price range]+ObservationHistoryStore 일별 atomic, WatchlistView
재사용)+observe sink가 매 패스 observation_history/<date>.json load→update→save. 4b `dashboard/observation_reader.py`
(tolerant·미진입 사유 요약·not-ready 우선정렬)+`/api/observation_history`+템플릿 '📊 관찰이력—왜 그날 못 샀나' 패널.
라이브 검증(임시 state 9124): 005930 kospi_trend_ok 4관측 55,000~55,800·000660 준비도달·247540 symbol_blocked. **RG-M1
데이터 누적 substrate 가동 시작**. 10 테스트·**2895 passed**. **DASH-2b 완료(포착시점 가격/거래량)**: CandidateItem
`capture_price`/`capture_volume`(optional·사실값·trade-inert) + 스캐너 candidate_writer가 bar.close/volume 스탬프 +
WatchlistView/observe 빌더/템플릿 stWatch 컬럼(포착가·포착거래량). 하위호환·+7 테스트·**2902 passed**(다음 스캔부터
스탬프 시작). **잔여 DASH**: DASH-3(예상 손절익절)=**ATR 사이징 선행 필요**(observe에 KisIndicatorFeed 배선+dry-run
sizer — bot 자체가 ATR 없이 못 사이징=라이브 진입 structural-0과 동일 의존, "dashboard 마무리"보다 Stage-1 인프라).
"있는것만 표시"라 honest blank 유지 권장(매 패스 ATR fetch 비용도 큼). order_loop 동형배선=양성경로 점화 시.
**우선순위 판단(유지)**: RG-M1 consumer·양성경로 점화 둘 다 게이트(자율불가). 대시보드는 honestly-computable 전부
마무리(현재가·포착가/거래량·지지·목표진입·판단·못-산-이유·관찰이력) — DASH-3만 ATR 인프라 대기.
**DASH-OPS(observe launchd) plist 작성 완료·설치 대기**: observe 읽기전용·주문0이라 스케줄 안전하나 scripts/launchd/
쓰기 + secret env 로드가 둘 다 보안 가드(owner deliberate 운영행위) → 자율 설치/실행 불가(가드 정당). plist
staging=`logs/com.stockbot.v3.trader.observe.plist`(평일 09:00 기동·120s×180패스). **대표님 설치**: cp →
~/Library/LaunchAgents/ → launchctl bootstrap → (테스트) kickstart. 설치 시 다음 평일 09:00부터 일별 자동누적 시작.
오늘 2026-06-11 목 18:09 KST=장 마감 후. 대시보드 관찰 가시성 트랙(DASH-1/2/2b/4/1b) 완료·launchd 설치됨(09:13
kickstart로 파이프라인 실인프라 검증=auth OK·dashboard.json/observation_history 영속, 마감후라 후보 만료=빈 watchlist).

**적응형 관찰 cadence 착수(2026-06-11, 대표님 spec=타입×근접도 차등·설계 워크플로우 9-agent 적대검증)**: 후보를
균일관찰 X — 단타 타이트/스윙 널널, 지지선·트리거 근접=초단위(놓침 방지)/거리 멂=널널, 근접도 변하면 tier 재평가.
**워크플로우가 실결함 4건 적발·수정**(특히 풀백 하락접근 prox=0→COLD 묶임=분할매수 자리 놓침→등급화 FIX). **AC-1
후보확장(`scan_runner` SCAN_TOP_N 60·INTRADAY_FETCH_TOP_N 20 분리) + AC-2/3 핵심 스케줄러(`observe_scheduler.py`
순수·18테스트: compute_proximity[watcher 무변경·하락접근 FIX·crash-proof]·classify_tier[activated, ARMED 아님 FIX]·
candidate_family·cadence표·ObserveScheduler[next_check_at·예산·HOT우선·non-HOT예약 공정성·backoff]) 완료**.
**2924 passed**·ruff clean. **잔여(다음·신중)**: AC-4 observe 루프 배선(균일→적응형, due∪held만 폴·depth OFF·
proximity/tier record·show-all 캐시[폴 안 된 후보도 last+tier 표시=flicker 방지가 핵심 난점])·AC-5 대시보드 tier 컬럼.
PHASES §🎯 적응형 관찰. **다음 actionable**: AC-4 배선(관찰 루프 rework)·launchd 데이터 누적 지켜보기·게이트 해제 시
RG-M1/양성경로.

**AC-4 observe 루프 적응형 배선 + AC-5 대시보드 tier 완료(2026-06-12)**: `run_observe_loop`에 scheduler/mono_fn/
max_runtime_sec → scheduler 주입 시 `select_due(held=())`로 예산-bound CANDIDATE 폴(held는 observe_once force-poll,
예산 무소비)·`_ShowAllCache`로 dashboard 전 후보 표시(cached+fresh flicker 방지·tier+last-seen-age)·observation_history
는 fresh ONLY(stale 중복집계 차단). observe_once `poll_symbols`/`scheduler`/`now_mono`(None=하위호환)·held∪폴만 스냅샷·
fetch실패 backoff. `_dry_run_entry` compute_proximity+classify_tier→record+EntryEvalRow.proximity/tier. main()
with_depth=False(1콜/스냅샷)+ObserveScheduler(env OBSERVE_CALLS_PER_TICK=8)·`--interval`=base tick(2s)·plist staging
갱신(`--interval 2 --max-runtime-sec 23400`, ⚠️owner bootout→bootstrap 재설치 필요). AC-5=stWatch tier(🔴집중/🟡접근/
🟢대기)+갱신전(age) 컬럼·`WatchlistView.tier`(optional 라운드트립)·라이브 preview 검증(배지·age 버킷 정확 렌더).
**검수=Codex /codex-safety(CRITICAL 0·order-path 구조적 부재 확인)+deep-review 19-agent**: 실결함 적발·수정 — MAJOR
(held가 candidate 예산 잠식→held=() 분리)·MINOR(merged가 fresh None으로 cached good 스냅샷 덮어씀→non-None만 overlay)·
candidate_symbols 매 패스 재계산(dropped 후보 linger 차단)·from_dict tier d.get 가드. **2937 passed**·ruff clean.
**━━ 다음 세션 인수인계 ━━**: 적응형 관찰 AC-1~AC-5 완료. **잔여 actionable**: ①**AC-6(deep-review 적발, 별도 슬라이스)**=
observe 후보 라이브 reload+만료 처리 — observe main()이 후보 부팅 1회 고정(CandidateReloader 미사용)·expires_at 런타임
미판독 → 09:00 launchd run이 장전/첫스캔 후보 6.5h 고정관찰(intraday 4회 재스캔 무시·만료후보 계속 집계=RG-M1 substrate
오염). pre-existing·읽기전용 무자본위험이나 AC-4 목적 무력화. 수정=candidates_provider seam+CandidateReloader 주입+만료
per-pass 필터(plumbing은 candidate_symbols 매 패스 재계산으로 준비됨). order_loop C1/C1a 동형="observe C1a", 설계질문
포함이라 별도 슬라이스+검수 동반. ②**plist 재설치**(owner, --interval 2 의미변경) ③launchd 데이터 누적 지켜보기.
**게이트(자율불가, 변동없음)**: RG-M1 consumer(데이터 누적 후)·양성경로 점화(상승장+attended)·DASH-3/라이브진입(ATR 피드)·
L3(장중 probe 2종).

**AC-6 observe 라이브 reload + 만료 필터 완료(2026-06-12, deep-review frozen-snapshot MAJOR 해소)**: `run_observe_loop`에
`candidate_reloader`(매 패스 `reloader.current()` 라이브 갱신=intraday 재스캔 반영)+`now_fn`(wall-clock 만료 drop).
active set이 폴/스케줄/cache/dashboard/observation_history 전부 구동(ObservePassView.candidates). main() `_load_candidates`
1회고정→`CandidateReloader`. order_loop C1/C1a byte-동형(reloader 무가드=fail-soft current() 의존). **검수=Codex(CRITICAL 0·
order-path 부재)+deep-review 13-agent("구현 정확·7 불변식 검증")**: 실결함 0·문서 정직화·테스트(만료 mid-session 전이·
fresh⊆candidates) 추가. **2940 passed**·ruff clean. **인수인계**: ①**AC-7(최고 잔여위험)**=빈-reload health 신호 — reloader가
fail-soft `[]`(read-error/부팅레이스/malformed) 반환 시 observe 6.5h 0건 누적인데 노트는 "정상 가동 중" 오표시(빈-스캔 vs
결함 구분불가) → reloader "직전 실패" 플래그+연속 빈 N회 시 health 분기(W3 동형, 설계질문 포함 별도 슬라이스) ②plist 재설치
(owner) ③launchd 누적 지켜보기. **적응형 관찰 AC-1~AC-6 완료**, AC-7만 follow-up.

**P6 분할진입 + P8-1/2/4 신규 트랙 substrate 완료(2026-06-13, /goal 큰 신규 트랙)**: 4 sprint, Codex 적대검증
각 sprint(CRITICAL/HIGH 0). 게이트 현실=P4 L3 probe 2종 장중 BLOCKED+order-path attended → 자율 범위=
trade-inert substrate + scanner-side/read-only로 축소(Codex 검증 적정 확인). **Sprint1+2 `c0d6570`(P6, pure·trade-inert)**:
`v3_trader/entry/tranche_plan.py`(TranchePlan plan_id+tranche_id 키=symbol-collapse 차단·anti-martingale 구조보장
[가격 strict 내림차순∧수량 non-increasing, __post_init__ 거부+planner 미생성]·총리스크 1R 고정[단일 plan_stop·base
scalar로 risk+notional cap 동시 바인딩]·plan_reap_targets)+`limit_reaper.py`(L3 reap 순수판정 STALE_TIMEOUT/
PLAN_INVALIDATED, aware 입력계약·음수 elapsed fail-loud·NaN price no-reap). Codex MEDIUM 2+보강1 수정(enum
isinstance·clock-skew·strict-int). **Sprint3 `f3a9ab6`(P8-1, scanner-side)**: CandidateBrief 7섹션 계약
(주문 enum 0·forbidden 필드 거부·schema_version fail-loud)+brief_writer(결정론)+OllamaAdvisor(fail-soft·LLM=설명만·
주문권 0)+포맷터. **Sprint4 `e326bb3`(P8-4)**: /watchlist·/journal·/health·/pnl·/brief read-only 커맨드(shared 파일
직접·v3_trader/dashboard import 0=단방향 경계 process_boundary 가드)+P8-1 Codex 하드닝 3건. **Sprint5 `974fa3f`(P8-2)**:
theme_cluster cross-symbol 테마 발굴 substrate(순수·family 0·measure-first). **3487 passed**(3357→+130, 회귀0)·ruff
clean·index.html(동시세션 P8-6) 무접촉 보존. **잔여=전부 게이트**: P6 order-path 배선·L3 실제 cancel(probe BLOCKED+
attended)·P8-1 생산자 배선·P8-2 title 피드+cohort 측정(데이터 누적)·P8-4 /chart·/news·/disclosure(후속). 다음 우선순위
변동없음: RG-M1 consumer·양성경로 점화·L3 probe(월요일 attended).

**엔진 토글 + 차트패턴 + LLM 최적화 3-사이클 완료(2026-06-13, /loop 큰 자율 트랙)**: 전체 매매 알고리즘
9파트 정밀 감사(미흡·갭 색출) 후 3 사이클 자율 구현. baseline 3357→**3529 passed**(+172, 회귀 0). **사이클1
=엔진 on/off 토글 인프라**(대표님 #1 비전): `engine_registry.py`(EngineSpec 메타 SSOT 32엔진=specialist 20+
enrich 12·category·role[ENTRY_SETUP/CONTEXT/COHORT_AXIS/INFRA=언제 어떻게 참고]·pattern·EngineToggleConfig
env SCAN_DISABLED_ENGINES)·route registry 파생(동작 불변)·specialist+enrich(ORB/VWAP=intraday_signals)
양경로 토글. 토글=vote 생성 on/off만(family={}·랭킹/가중 무변경·원칙G). Codex 검증 specialist 경로 전건
통과 (`5e1c162`·`d5159c6`). **사이클2=컵앤핸들(O'Neil) 신규 엔진**(대표님 명시 차트패턴): `specialists/
cup_handle.py`(둥근 U자 컵+얕은 핸들+pivot 돌파·VCP 동형 look-ahead-safe·레지스트리 위 엔진 추가 시연)·
Codex 2 MAJOR 수정(min_handle_bars 실적용·핸들깊이 pivot기준)+`/engines` 디스코드 커맨드(비전② 엔진 역할·
on/off 가시화) (`f3acfdf`·`e01ff37`). **사이클3=LLM 배선+classifier config화**: OllamaAdvisor 모델 정정
(llama3→llama3.1:8b 설치태그·항상 None이던 근본수정)+from_settings env+/brief OLLAMA_ENABLED 토글(기본
off=동작불변·fail-soft·주문권0)·candidate_type 임계 7개 ClassifierParams+SCAN_CLASSIFY_* env(진입 게이트
결정 매직넘버 config화·원칙G 동작불변) (`4bc4353`·`a921440`). **감사 잔여 미착수(다음)**: 장중 ORB 진입
배선(orb_high producer·order-path attended)·포지션 관리 보완(time-stop·소형 TP1 구멍·order-path)·M1 thesis
runner·cross-process rate 예산·regime soft-weight producer. ruff clean·각 커밋 명시 pathspec.

**차트패턴 라이브러리 16종 구축(2026-06-14, /loop 차트모양 트랙)**: 대표님 "수십 가지 차트모양 조사해서
적용"(컵앤핸들은 시연일 뿐). GPT Pro 전수조사(Bulkowski/Edwards-Magee·검출 알고리즘·우선순위 TOP15) →
공유 SSOT `specialists/_swings.py`(causal ATR zigzag, VCP에서 추출·중복0) 위에 Workflow 병렬 3배치 구현
+ 각 detector 구현 에이전트가 Codex /codex-quant xhigh 적대검수·수정. **batch1(`2b15d7a`)**: 박스돌파·
상승삼각형·불플래그·하락쐐기·더블바텀. **batch2(`47b9a13`)**: 대칭삼각형·불페넌트·역헤드앤숄더·트리플바텀·
라운딩바텀. **batch3(`a49052d`)**: 아일랜드바텀(bullish) + risk 3종(하락삼각형·더블탑·헤드앤숄더 = CONTEXT
롱회피/측정전용 playbook없음 `_context_vote`) + 채널. 전부 _swings 기반·look-ahead-safe·honest-None·params
config·family={} measure-first. adapter `_breakout_vote`(bullish)/`_context_vote`(bearish/channel)·
engine_registry+_ENGINES 등록(엔진 32→**48개**·드리프트 가드). **look-ahead 일관성 수정(`74f2f6b`)**: Codex가
4종(double_bottom·falling_wedge·inverse_hs·ascending) circular 누수(마지막봉이 swing 확정+breakout 동시
trigger) 확정→detect_swings(base[:-1])로 차단(double_top/rectangle 선례·정당검출 무손상). **3771 passed**·
ruff clean. /engines 커맨드가 48엔진 역할·on/off 자동 노출. **잔여**: 측정 통과 후 가중(원칙G·forward verdict)·
batch별 facts(base_low/high) 누수 정밀화(reporting-only MINOR)·후속 패턴(다이아몬드·브로드닝 후순위).

이미 완료(이식):
- **T1 측정 프리미티브**(common/quant cost_model·multiple_testing, net-of-cost·FDR) — 커밋 `0836733`.
- **T2 aibrain control-plane**(engine v0.7.0 + V3 거버넌스 + 강제기 재배선 + seed backlog) — 커밋 `e0d83e9`.
- **T3a triple_barrier**(first-touch 라벨링, window-max 낙관 제거) — 커밋 `d61f105`.
- **T3b backtest 코어**(label_signal/run_backtest, net-of-cost 집계, 3 프리미티브 결합) — 커밋 `5b95aae`.
- **T4a 체결강도**(분봉 매수강도 soft 태그 EXEC_STRONG_BUY/SELL, measure-then-weight) — 커밋 `06385d2`.
- **T4b RS Rating**(IBD 1-99 per-stock cross-sectional momentum 순수, sector_rs 동형) — 커밋 `c21893a`.
  **+ 라이브 provider `b8013e2`**: krx_rs_provider(수정주가 by_date·top-N 유동 500·look-ahead 가드·
  fail-soft·lazy 캐시) → RS_LEADER/LAGGARD soft 태그(family={}, PREMARKET_DAILY 전용). dangling 해소.
  Codex 4건 채택(None-crash 루트수정=sector_rs/disclosure 동시 해소·부분benchmark·tradeable predicate).
- **T4c gap-up continuation**(일봉 디텍터+어댑터 tag-only, gap-DOWN/UP 대칭, _ENGINES 등록) — 커밋 `981c604`.
- **T6a Piotroski F-Score**(회계품질 9항목 순수, source-agnostic snapshot, F≥7 gate 금지) — 커밋 `cffc47c`.
- **T6b DART 공시 severity**(부정공시 hard-risk 필터·polarity 역전가드·recency, 학술 backing) — 커밋 `8c3fee0`.
- **T6c SUE-PEAD**(어닝서프라이즈 YoY proxy 순수, Piotroski 짝=모멘텀 leg) — 커밋 `09729f0`.
- **T6d DART 공시 라이브 fetch + 펀넬 배선**(`d5690bb`·`b918eef`): dart_client(corpCode ZIP 매핑+
  list.json 공시검색, probe로 응답 구조 라이브 실측) → DisclosureProvider seam → DISCLOSURE_BLOCK/
  WARN_RISK soft 태그(family={} 측정후가중, daily profile gating). Codex: 오류status≠clean(fail-OPEN
  방지)·bounded retry·"정정"≠reversal(진입 hard-filter는 [정정]횡령/상폐 계속 차단). dart_disclosure
  설계 CRITICAL 해소층. **env 파서 루트원인 수정**(분석키 인라인주석 오염 → _parse_env_value 정상화
  + get_bool fail-closed, Codex safety). dart_client·dart_disclosure 데이터층 = DART 축 V2-deletable.
- **OFI 호가 임밸런스**(`6005a9b`): order_book_imbalance(top-K 큐 임밸런스 OBI=(Σbid−Σask)/Σ,
  Cont-Kukanov-Stoikov)+kis_order_book_provider(probe `e30d46f` L1-10 잔량 실측)→OBI_BID/ASK_HEAVY
  soft 태그(family={}, INTRADAY 전용). 단일 스냅샷·무상태. Codex MAJOR(2차 토큰발급 회피=client 재사용).
- **백테스트 DSR/PBO**(`5077b33`): common/quant/overfitting(Deflated Sharpe[Bailey-LdP 2014]+PBO via
  CSCV[Bailey et al 2017], 정식 수식 Codex 확정)+backtest_overfitting_runner consumer(non-dangling,
  tag_verdict 동일 look-ahead). 측정 primitive(§G), small-T 무정보 caveat.
- **종합 적대검증 수정**(`6410696`): 이번 턴 신규코드 Codex 3축 홀리스틱 감사 6건(DART fail-OPEN
  역전어 전역매칭·enrich fail-soft call-site 격리[전 enricher]·백테스트 same-day 게이트·3 하드닝).
  슬라이스별 개별검수가 못 본 슬라이스-간 결함 포착 = 캡스톤 검증.
- **AB-0006 자가강제 강화 a/c/d**(`94d101f`·`f9635d6`, 대표님 지시·owner 비준): done-evidence pytest-
  attestation(코드검증 done은 verified 저널에 clean N passed 요구)·30일 loosening freeze·trial contract
  기계강제. crypto가 문서화만 한 3 갭 강제=자가발전 시스템 crypto보다 상위. Codex safety 2회(우회 2건 수정).
  (b) forward-evidence는 loosen-policy 신중 연기. META_LOG가 자기 strengthen 기록.
- **T-env Discord 채널 ID**(GUILD/SCAN/ALERT → discord.env, gitignore·0600·boot guard PASS) — AB-0007 env부분.

**━━ 2026-06-10 이어서: VALUE_PULLBACK→universe→A6→M-INTAKE 설계·구현 ━━**
체계적 멀티에이전트 파이프라인 4라운드(research→design→review→grade→plan, 메인 ground-truth)로
**VALUE_PULLBACK 아키타입**(우량∧지지선반전, 하락장 사냥터) 설계. **핵심 발견(실측)**: ①HARD-AND
(우량∧reversal)=0/80 = 현 universe서 구조적으로 비어 있음 ②워치리스트 "소형 성장주" 의도 vs
universe 1000억 하한 모순 ③소형주 reject는 이미 forward 측정되나 신호 부재(degenerate). **결론=
측정 universe⊋거래 universe 분리**(거래 하한 불변·누수 0). 설계 SSOT 2종 커밋(`fdd9921`).
**A6a 커밋(`81f7fdc`)**: VerdictParams.round_trip_for를 turnover-tiered 스프레드+보수 fallback floor
(고정 10bps→얇은 소형주 과소측정 제거; 동시세션 커밋 M7 `0016442`의 'conservative thin-floor(A6a)'
참조 완성=단일소스). **M-INTAKE 커밋(`0cb21f6`)**: run_scan/run_scan_once에 universe_params seam
(기본 None=생산 불변·회귀0)+WATCH_UNIVERSE(시총300억/거래10억 보수가정)+run_measurement_scan_once
(낮은 하한 펀넬→신호-조건부 소형주 측정, ★output_dir이 candidates면 ValueError=누수 fail-closed).
2726 passed·ruff clean·scanner-side·trade-inert. **⚠️동시-writer 레이스 실측**: 타 세션이 M1/M5/M6/M7
동시 구현(커밋 133c038)→정지·미커밋 3h 감지→대표님 지시로 대기 후 정합(파일 겹침 0, A6a가 M7 보완).
**다음(staged)**: ①라이브 `--measurement` CLI(execute_measurement_scan, build_* 재사용+launchd EOD 1회,
untestable-offline·KIS 비용·attended 게이트) ②VP2 eligibility seam+VALUE_PULLBACK_COHORT 태깅(측정
데이터 누적 후) ③A6b LIMIT-leg 비용현실화(promotion 경로, gated). 상세 SSOT=docs/value_pullback_design.md
·docs/universe_reconciliation_design.md.

**━━ 2026-06-10 오후: 감사 MAJOR 7 전건 완료 + ②③ deep-review 재실행 + M4 적대감사 ━━**
(토큰 리필 후 이어서) **M2+M4 `2b1993e`**: 52w 양봉게이트 복원(V2 1:1)·candidate market_cap_krw
사실값+classify_market_cap_tier(V2 KR 경계×참조환율 1400 가정명시)+order_loop/observe tier 파생
(미상→"unknown"=보수폴백) → **감사 MAJOR 7 전건 수정 완료**. **②③ deep-review 재실행**(47/57
agent; refuter 일부 세션한도 불발=confirmed는 통과분만, raw 27+39 미검증 드랍 정직표기):
**③측정 MAJOR 3 적발→수정 `9dff461`** — ⓐforward 완성게이트(premature VERTICAL=승격증거가 실행
시각의 함수→forward_days 전봉+마지막 세션마감 요구, forward_session_complete 공개화·now_iso 필수
kwarg fail-closed·excluded_incomplete_count 표면화·improvement_loop 동일배선) ⓑ갭스루 스톱 체결가
(LOWER 항상 lower_pct→opens 기반 min(시가수익률,·)=보수만, SignalPath.opens, UPPER=의도적 비대칭)
ⓒper-horizon DSR full-N deflation(valued-only 과소차감 제거). **②levels 3 수정 `d9f2288`**:
snapshot.* paired 오표기(측정축 오염)·_merge_level ingress 가드(NaN 순서의존+레벨값 1개 파일전체
kill 동시해소). **드리프트 1·2차 `4a0728a`·`6caf62b`**: 세션시각 7곳→market_session.py 공개상수
SSOT·±5/-3=VerdictParams 파생·forward_days·KIS host·spread sentinel 단일화 + **paper orchestrator
tier parity**(LoopParams.tier 제거 — 섀도우-퍼스트 게이트는 paper가 라이브와 같이 사이징해야 유효).
**M4 order-path deep-review(44agent, 리셋 후 정상) `cb22c38`**: MAJOR 3 — ①activation tier 배선
mutation 무방비→판별 통합테스트 고정 ②**"보수-only" 전제 오류 정정**: small/micro spread 게이트
실효 30→50bps **완화**(V2 검수 테이블의 휴면 행이 살아남, 31-50bps 진입 신규허용면; 테이블 유지=
Quant-검수 계약, **다음 attended 셰이크아웃 브리프에 명시 의무**; mega 사이징 leg=refuter 실측반증)
③kill-switch가 resting LIMIT BUY 미취소(버튼 후 체결=신규노출)→자동취소는 L3 probe-gated, CRITICAL
alert 표면화(transition-dedup). MINOR: unknown 폴백=최엄격 행(spread 25bps·vwap 22%)·bool 제외·
SizingParams fail-loud·문서 2건. baseline **2759 passed**·ruff clean·git clean. ollama narrow=
타임아웃(모델독립 교차 부재 정직표기), Codex 6/11 리셋 후 order-path gold 교차 권장.
**━━ 2026-06-10 오후 2부: 라이브 --measurement CLI 가동 + 검수정책 ollama→자체 narrow ━━**
**검수정책 전환(`be08371`, 대표님 지시)**: ollama narrow 강등(deepseek 반복 타임아웃 MCP -32001 실측
+7B 저능력) → narrow 교차 기본 backend=**자체 Claude narrow-verifier**(blind·좁은 TRUE/FALSE·버그
발명금지, internal_review §4·doctrine §4). 정직 한계: 맥락-독립이지 모델-독립 아님 → 실작동 모델-독립
교차=Codex 유일(가용 시 의무 가산), ollama=응답 시 보조만(재시도 금지).
**라이브 --measurement CLI 가동(`be08371`, 타 세션 staged ① 집행)**: execute_measurement_scan=
run_measurement_scan_once를 build_* 라이브 provider로 조립(신호 4종: daily_history·status HARD필터·
Piotroski·disclosure), 출력=측정 전용 dir 3종(shared/measurement_*, env 오버라이드 가능)·
scan_profile="measurement_close" 코호트 식별자·status systemic 백스톱. launchd 평일 16:10 KST
(`com.stockbot.v3.discord.scan.measurement`, **대표님 승인**으로 보호경로 쓰기+bootstrap 설치).
**attended 첫 라이브 probe PASS(2026-06-10 15:05-15:22 KST, exit 0)**: universe 2547→측정필터 937→
scouts 78→**후보 30(전건 market_cap_krw 스탬프=M4 계약 라이브 실증, 소형주<1000억 8건 포함·최소
327억=거래 universe 탈락분이 측정에 영입됨=M-INTAKE 목적 실현)**·rejects 2517 jsonl 영속·thesis
store 생성·거래 shared/candidates 무접촉(누수 0 실측)·스키마 파싱 정합·git clean(gitignore 동작).
2761 passed·ruff clean.
**refuter 재실행(resume, `af67682`)**: 불발 raw 27+39건 중 대부분 재검 — 라이브 refuter가 기수정
커밋을 역검증(중복 raw "refuted=수정됨") + **신규 생존 MAJOR 2 수정**: ⓐallowed_playbooks vote
순서의존(watcher primary 흔들려 PULLBACK_LIMIT vs WATCH 실행 실증)→PLAYBOOK_ORDER canonical 정렬
(결정론 장치=알파 아님 명시)+end-to-end 핀 ⓑ단일-호라이즌 full-N deflation 미핀(mutation 실증)→
degenerate config+emax identity 핀. 2763 passed.
**━━ 2026-06-11 이어서: S6 보류·S7a·M1a (trade-inert cohort 묶음 마무리) ━━**
- **S6(섹터 자금흐름) 보류**: deep-review MAJOR — supply_flow 라이브 provider 미배선(Protocol만,
  probe-gated)이라 SECTOR_ROTATION_INFLOW 영구 0 샘플=measure-first 위장+dead code(원칙 D). revert.
  supply/broker 라이브 배선(probe-gated)과 묶어 후속.
- **S7a `62c92e0`** VALUE_PULLBACK 3층 cohort(quality_reversal_cohort.py: VALUE_PULLBACK_COHORT/
  QUALITY_DIP_ONLY/REVERSAL_ONLY). 우량×반전 — "우량 필터가 reversal에 edge 더하는가"를 cohort 비교
  측정(대표님 핵심 우려). deep-review 16 confirmed→distinct 3: ★MAJOR disclosure 누수(우량='BLOCK
  부재'였는데 DART 미배선 시 차단공시 종목 오염→DISCLOSURE_CLEAR provenance+disclosure_evaluated
  적극 요구)·MINOR REVERSAL_ONLY가 fundamentals 미평가 흡수(WEAK 적극 요구)·테스트보강. NIT 기각
  (WARN=설계 block-only). S4 태그 상수화(drift 방지). 입력 라이브 가용 확인(S6 dead 재발 방지).
- **M1a `5b6f955`** cohort 태그 forward 측정 경로 확인: tag_verdict가 화이트리스트 없이 全 engine_votes
  per-tag 측정→S1/S3/S4/S7a 자동 측정(코드 0). 회귀 가드 테스트. M1b(measurement 후보 forward verdict
  배선·교차 cohort)는 데이터 누적+launchd 승인 후.
→ **trade-inert cohort 묶음 완료(S1·S3·S4·S7a·M1a)**. measure-then-weight 루프가 quality-swing
  cohort 소비 준비 완료(production 자동·measurement 게이트). 2835 passed·ruff clean.
**다음**: ①measurement scan 일일 누적(오늘 16:10~)→며칠 후 M1b(measurement verdict)·교차 cohort
②S5 우량 마스터(KIS 호출한도 probe 게이트, 대표님 입회) ③S2 시장 regime(KOSPI 지수 scanner 배선)
④order-path L0~L3(opt-out·per_stock_uptrend_ok·워치리스트 투영·분할진입, 측정 통과+attended 게이트)
⑤S6/supply provider 배선(probe-gated). S4 6렌즈 deep-review resume(rate-limit 해소 후).

**━━ 2026-06-11: quality-swing 통합 설계 + trade-inert 슬라이스 S1/S3/S4 ━━**
대표님 우려("하락장 저점매수만 고집→추세상승 우량주[삼전·하닉 몇백%] 놓침")→ultracode 61-agent
조사(그라운딩→4축 병렬→합성→7렌즈 적대검증→등급 B). **설계 SSOT=docs/quality_swing_design.md**
(13슬라이스·9 오너결정·measure-first 시퀀싱). 핵심=regime별 진입(시장 regime≠종목 regime — 종목이
상승추세면 시장 횡보여도 얕은눌림 올라타기). 대표님 결정: 운영모델=하이브리드(봇 자동라벨+Claude
섹터검토)·착수=regime+지지선 핵심부터.
**trade-inert cohort 분류축 3종 구현(전부 family 무접촉·랭킹/진입 0영향, 각 deep-review 검증)**:
- **S1 `3c9c3e6`** per-stock 추세 3-state(trend_state.py: UPTREND/DOWNTREND/SIDEWAYS, MA50/200
  정·역배열, always-tag). deep-review 3 MINOR 반영(windowed validity·SSOT drift·테스트명).
- **S3 `646b331`** confluence 지지영역(level_confluence.py: 여러 지지 ATR-비례 클러스터링→현재가
  이하 zone count=LEVEL_CONFLUENCE_N 태그). "단일 vs 범위"=범위 답. deep-review 23 MINOR/NIT→
  distinct 3 채택(dedup제거·greedy 첫값기준·nearest 소비+above-price 제외).
- **S4 `bd63b9f`** falling-knife/반전확정(reversal_confirmation.py: reversal_candle+capitulation,
  always-tag). "지지선 뚫리는지 vs 지지하는지" 답. deep-review 2 MINOR coverage 반영. ⚠️6 attack
  렌즈 rate-limit 불발→coverage critic만 완주(S1 동형이라 리스크 낮음, resume 권장).
**측정 설계**: S1×S3×S4 교차 cohort로 "상승추세 얕은눌림+지지confluence+반등확정 vs 하락 저점매수"
forward edge를 데이터로 판정(대표님 우려를 감 아닌 측정으로). 2821 passed·ruff clean.
**다음(trade-inert 잔여)**: S6 섹터자금흐름 컴포지트·S7 VALUE_PULLBACK 흡수·M1 측정 cohort.
S2 시장regime=KOSPI 지수 scanner fetch 배선 선행(후순위)·S5 우량마스터=KIS 호출한도 probe 게이트
(대표님 입회). S4 6렌즈 deep-review resume.

**━━ 발전 로드맵 STAGE 0–5 확정(2026-06-10, 대표님) + Stage0 완결 ━━**
대표님이 "국장 완성→미장 통합→세계최고" 6-단계(Stage 0–5)를 공식 정의 → **PHASES.md 최상단
STAGE 표에 SSOT 박음**(비공식 "Stage0/3" 라벨 혼선 제거). 요지: S0 결함청산(이번주)·S1 국장
라이브검증(섀도우 양성경로=S1 시작점, ~2주)·S2 측정→가중 첫 사이클(family 가중=알파 변곡점,
1~2달)·S3 국장 prod(소액 실계좌)·S4 미장(파라미터화·probe-first)·S5 세계최고(교차시장 24h).
**Stage0(결함 청산) 완결**: kill_switch atomic write+deactivate mkdir+절대경로(`b314ec4`,
audit MINOR 마지막 잔여)로 대표님 Stage0 정의 전건 청산 — 점화차단·M1·측정증거3·M4/M2·MINOR
드리프트(세션시각·임계·kill_switch). **섀도우 트레이딩 시작 시점 정정**: Stage1 완료 후가 아니라
Stage1 첫 항목(상승장 attended 양성경로 셰이크아웃)이 곧 섀도우 본격 가동. 2775 passed.
**다음=Stage1**(Codex 6/11 gold 교차 후 착수): 양성경로 셰이크아웃·L3 probe 2종→L3 완성·
VALUE_PULLBACK VP1-3·M1 라이브 runner.

**3차 resume 완료(불발 0 — ②③ raw 89건 전수 반증검증 종료)**: 라이브 refuter가 기수정 전건
역검증(refuted) + 신규 생존 수정 — ②`e73da02`(identity 키 canonical: symbol whitespace·date
zero-pad fail-loud + WatcherParams 불변식[band≤chase]) ③`65c966d`(**MAJOR cohort 경계 forward-라벨
겹침→embargo_dates=fd-1 배선**[독립 probation 보장] + 측정위생 6: -100% 클램프·NONE descriptive
제외·horizons 조기검증·vparams seam·turnover proxy 단일화·빈 spread_tiers fail-loud·dup 표면화).
같은날 ad-hoc --measurement 재실행=reject 코호트 이중누적 실측→scrub+경고(`a1b59ad`). 2772 passed.
**다음**: 측정 데이터 누적(launchd 일일) 후 VP2 cohort 태깅·A6b(둘 다 게이트) + MINOR 드리프트
3차(_to_float 8벌·Acklam 2벌·"expose via env"·kill_switch 경로/atomic) + 연기 잔여(레벨키 strict·
merge 2/9키 커버·dup 태그 union·purged-pbo@fd5 데이터누적·expiry UTC앵커 다시장 시).

**━━ 섀도우 점화 준비 + Discord A-4 phase화(2026-06-11) ━━**: 양성경로 셰이크아웃 점화 준비
완료했으나 **kospi_trend_ok FAIL(하락/횡보)로 오늘 양성경로 부적합 확정**(observe 09:01 라이브
전 10종목 unmet = 06-09 음성경로와 동일 추세). **점화 전 자체 안전감사**: deep-review order-path
23 raw 전수 ground-truth → `kill_switch` non-dict valid JSON fail-safe 결함 1건 수정(`76181f0`:
`[].get`이 AttributeError로 decode-guard 탈출→read_active 매틱 크래시→EXIT까지 정지=stranded,
isinstance 가드+9테스트), 나머지 refuted/by-design, **점화 차단 CRITICAL 0**. ⚠️**Codex gold
교차 미완**(09:26 리셋 후 필수)→현재 자체스택 PROVISIONAL. runbook 양성경로 카드(`6005c36`)·
observe read-path clean(auth·보유0·reconcile·주문0·비밀 redacted). **PHASES A-4 Discord 명령어
이관 phase화(`823e5a0`)**: V2 ~75 cog→V3 /scan 1개 갭(Workflow 5-agent 조사), A-4-1 워치리스트
funnel·A-4-2 perf/pnl·A-4-3 chart·A-4-4 news·A-4-5 예약브리핑·A-4-6 mtf(대기), trade-control=
v3_trader gated 제외. B-2-1 포지션 변동 알림 보강. baseline **2837 passed**.
**다음 세션 인수인계**: 대표님 결정 = **음성경로 점화 + 우량주/지지선 cohort 관찰**(미실행).
①Codex gold 교차(09:26+, `/codex-safety`로 자체스택 PROVISIONAL 닫기) ②order_loop 음성경로
점화(ENABLE_TRADING=true·`--enable-live-indicators`·`--max-ticks 20`·attended, kospi FAIL이라
진입 0 예상)하며 후보 cohort 태그(우량 FUND_QUALITY_STRONG·지지선 LEVEL_CONFLUENCE·S1/S4)+
order_loop watch/queue 지지선 추적이 잘 관찰되는지 확인 ③양성경로(주문→체결→C3 합성스톱→build)는
상승장 거래일 대기. ⚠️라이브 KIS 명령(observe/order_loop)은 secret guard로 **대표님 터미널 직접
실행**(내 Bash는 env 로드 차단=정상). 점화 절차 SSOT=`docs/shakeout_runbook.md` 양성경로 카드.

**RG-M2 paper orchestrator gross 배선 완료(2026-06-11, ⓒ 잔여 해소)**: 섀도우 paper 경로
(`v3_trader/loop/orchestrator.py` TradingLoop)도 라이브와 동일 gross 노출 cap 집행 — 이전엔
`_portfolio_state`가 `gross_exposure_krw` 미주입(default 0=inert)→paper P&L이 5×20%=100% 집중 허용→
라이브 리스크 프로파일과 발산(섀도우-퍼스트 게이트 충실도 저하). 신규 `_gross_exposure_krw()`(managed
`_positions` qty×market price, `_gross_price` last_price→cost-basis fallback=라이브 `_compute_gross_exposure`
의미동형; paper엔 working BUY 없어 open-BUY 항 없음)→`_portfolio_state` 주입. **Codex /codex-safety xhigh
3R가 실 fail-open 적발·수정(매우 가치, NO-GO→NO-GO→GO)**: go-flat sell 실패 시 매수된 naked 재고가
`_positions`에 없어 held-only 합산 누락→cap 우회(라이브가 balance holdings로 막은 CRITICAL의 paper 재발)
→ `_unmanaged_inventory` durable 추적+gross 합산, cost=`snapshot.price`(`has_finite_price()` 게이트로
finite>0 보장; faulted `fill_price`=nan이면 `NaN>cap`=False 침묵 fail-open이라 그걸 회피)+qty≥1 가드.
MAJOR-2(unmanaged per-tick repricing 부재)·MAJOR-3(unmanaged 재진입 dup-block)는 RG-M2 scope 밖·gross
SUM으로 risk-bounded → 정직 명시. Codex 최종 GO(모델-독립 frontier 교차=deep-review보다 강함). 변경=
orchestrator/models + 신규 4테스트. **2883 passed**(커밋 baseline 2879+4)·ruff clean. ⓐ stale 양수 equity
분모·ⓑ legacy open-buy는 라이브 측 선재 잔여(변동無). **다음 우선순위**: RG-M1 consumer(tag_verdict regime
stratify, 데이터 누적 후)·order_loop 양성경로 점화(상승장 attended+Codex gold 교차).

**P3 하드코딩 청산·env 배선 완료·커밋(`b7e4205`, 2026-06-12 "P3 진행해")**: order-path 6 dataclass
(Manage/Sizing/Decider/Stale/Risk 17필드/Activation scalar 12)+scout(SCOUT_RVOL_MIN/SCORE_MIN)·universe
(KR_MIN_*/KR_MAX_PRICE)를 env 배선. main→run_supervised_order_loop→build_order_runtime/run_order_loop→엔진
생성자 thread, 각 `__post_init__` 범위검증(boot fail-loud, 기본값 불변=원칙G). **alert↔block 단일소스**:
모듈상수 `_DAILY_LOSS_LIMIT_PCT`/`_CUMULATIVE_DRAWDOWN_LIMIT_PCT` 제거→order_tick이 `rt.risk_engine.params`
LIVE 판독(`RiskEngine.params` property·`_compute_mtm` 인자화) → env override 시 alert와 차단이 영구 동일값.
P3-3/P3-4 scanner(WATCH_UNIVERSE 인라인→명명상수 단일소스). P3-5 env example doc-lie 키(MAX_POSITION_SIZE_PCT·
ABSOLUTE_MIN_RR·SCOUT_MIN_SCORE 등 미배선) 정직화. 검증=신규 49테스트+Codex /codex-safety(CRITICAL0, MAJOR2
수정=int 필드 max_positions/stale ticks nan/inf 가드)+deep-review 31agent. **3066 passed**·ruff clean.
⚠️작업 중 동시세션이 P2 rate-limit(`ed6d2e2`)·P1-4 대시보드(`5b5f14f`)·주문경로 KisAuthError(`4f06db1`) 커밋=
활성 동시-writer 레이스 관측(order_loop.py 양 세션 편집) → P5 stash 격리로 그린 커밋·타 트랙 무접촉 보존.
**잔여**: P5 activation_policy(kospi_trend_ok universal→SWING_TREND, `test_ranking_honesty` 미정합=별도 트랙
미완 미커밋)·env 값 변경(KR_MAX_PRICE 등)은 측정/대표님 결정(원칙G). **다음 우선순위 불변**: RG-M1 consumer·
order_loop 양성경로 점화(상승장 attended)·P5 트랙 test 정합.

**P1 운영 생존성 전체 완료(2026-06-12, order-path)**: 봇이 죽거나 사고나면 화면 없이도 텔레그램으로 알린다.
P1-1 CRITICAL→텔레그램 **비차단** fan-out(`BackgroundNotifier` 데몬+종료 `flush`)·P1-2 heartbeat(order/observe
매틱 `heartbeat_<loop>.json`+외부 launchd 체커 `heartbeat_check.py` "봇 응답 없음" 에피소드dedup)·P1-3 전이 푸시
(전이 즉시만·state기반=트레일 스팸 차단·틱당1배치)·P1-5 AC-7 reloader 헬스(corrupt scan raise→연속N회 텔레그램+
'고장 의심' note)=`7ef91da`; P1-4 대시보드 PnL곡선(`equity_curve`)+발전패널(`improvement_reader`/`/api/improvement`)=
`5b5f14f`. 전부 order_tick/risk/합성스톱/kill **UNCHANGED** 관찰·가산. 검증=**Codex /codex-safety 3라운드(6+2+1
findings 전건 해소: 동기 텔레그램이 보호SELL 前 블록[CRITICAL]→비차단·콜사이트 가드[safe_fire]·corrupt-scan 헬스
감지·체커 가드·터미널 알림 유실[async 회귀]→flush·flush>send timeout)+deep-review 34-agent(동일 블로킹 독립확정)**,
관련 260 passed·전체 exit0(P5 제외)·ruff·+60 테스트. 명시 pathspec(동시 P5·exit-pop 무접촉). **owner 검증
(2026-06-12)**: heartbeat 체커 launchd **설치·kickstart 확인**(order/observe `absent`=루프 미가동 정상·no crash·
프로덕션 env 로드 성공). **⚠️텔레그램 DISABLED 적발**: 체커가 로드한 `env/trader.paper.env`에서
`missing_or_placeholder_credentials` → `TELEGRAM_BOT_TOKEN`/`TELEGRAM_CHAT_ID` 키명·실값(non-`your-`) 정정 필요
(코드 정상·env 설정 문제, 자격 정정 후 실발화). **잔여(코드 명시)**: heartbeat 상대경로(launchd 절대WD 무해·경고)·
marker 재알림(state dir 깨질 때만 fail-safe)·order loop reload 헬스는 observe 담당. **다음**: 텔레그램 자격 정정·
RG-M1 consumer·order_loop 양성경로 점화(상승장 attended).

**P1·P2·P3 전체 완료(/goal 2026-06-12, P2-6/P2-5 본구현+P1/P3 검수)**: **P2-6 quote-split(`d4c4b6a`)**=
KIS_QUOTE_* 네임스페이스의 계좌 없는 2번째 앱키(보통 남는 실계좌 prod 키)로 observe/order **시세 폴만**
분리(스냅샷·KOSPI 지수·indicator 일봉), 잔고/주문/reconcile=주 paper 키 불변 — 단일 앱키 rate-limit 합산
해소(대표님 결정 Option A). from_trader_quote_settings(opt-in·절반설정 fail-closed·계좌변수 주입 부팅거부=
구조 방화벽)+build_quote_stack(자체 토큰캐시·limiter)+**AuthFailSoftQuoteClient**(Codex CRITICAL 수정:
장중 quote 인증사망→KisApiError 강등→스냅샷 None+stale-protection=안전 강등, supervisor crash-storm→
보호정지 차단)+main 폴백(probe 실패=단일키+CRITICAL alert). security.md 명시 예외·env example(프로세스별
캡 분할·prod 토큰 캐시 고지·A1 세율 0.20 정정). 검증=Codex /codex-safety 2라운드(잔존 CRITICAL/MAJOR 0)+
테스트 22. **P2-5(`f8833a2`)**=soft-신호 provider(fundamentals/credit/status) quote client/limiter 공유
(빌더 주입 파라미터, 라이브+측정 스캔 양 경로) — P2-4 스로틀 단편화 해소, R1 status 종일캐시는 안전기각
유지(docstring 명문화). **P1·P3 검수 PASS**(spot-check: alert sink/heartbeat 180s/전이푸시/reloader 헬스/
improvement 패널/kospi env 양쪽 배선/alert 미러 단일소스 전부 실코드 확인)+PHASES P1~P3 체크박스 완료
이관+module_map 3종(heartbeat/heartbeat_check/improvement_reader) 등재. 중지세션 미완 diff(activation_policy
P5-2 1겹, test_ranking_honesty FAIL)=preserve/activation-policy-p52-20260612 브랜치 보존(`3d8fddf`).
baseline **3,164 passed**·ruff clean. **owner 액션**: ①텔레그램 자격 실값(placeholder=DISABLED) ②KIS_QUOTE_*
4키 주입(선택, example 참조 — 미주입=현행 단일키) ③실 env PAPER_TAX_RATE_PCT 0.18→0.20 확인.

**P4 점화 preflight ⓒ 완료(2026-06-12, order-path)**: **"상승장" 게이트 오류부터 정정** — paper 점화는 상승장
불요. `REGIME_SOFT_PAPER=true`(paper 전용, plist env 기설정)가 하락장에서 kospi_trend_ok를 non-blocking으로
만들어 진입 발화(soft_unmet 기록만, observe_loop.py:369·791·order_loop 적용) = P5 "하락장=기회" 메커니즘.
P4 점화 게이트 = **장중(라이브 시세)+attended+kill-switch+preflight**뿐, regime 무관. **본 작업 = equity-stale
신규 진입 자동 PAUSE**: `equity_stale = live_equity is None and account_equity > 0`(라이브 잔고 소싱 실패 +
양수 fallback)일 때, 이전엔 C8 CRITICAL **alert만**(비차단) 발화하고 진입은 stale 분모로 계속됐다(원칙 B 위반).
→ `HardBlockCode.EQUITY_SOURCE_STALE` + `PortfolioState.equity_source_stale` + `RiskEngine._chk_equity_source_stale`
(체인 data_quality 직후)로 **신규 진입 hard-block**(같은 equity_stale가 alert+block 단일소스, 보유 관리/청산
불변=daily-loss·drawdown 동일 정책). order_tick→`_evaluate_and_submit_entry(equity_source_stale=)`→PortfolioState
배선(default False=하위호환·정상 paper/live run은 live_equity 실값→무영향). **Codex /codex-safety MAJOR 적발·수정**:
stale 양수 fallback이 durable `peak_equity_krw`(HWM)를 전진시켜, live가 더 낮은 실값으로 복구된 뒤 **거짓
CUMULATIVE_DRAWDOWN 차단이 durable하게 지속**(self-clearing 실패) → `equity_trusted = >0 ∧ isfinite ∧ not
equity_stale` 게이트로 stale 시 HWM 전진/DD inert(진입은 EQUITY_SOURCE_STALE가 이미 막음). **deep-review
27-agent**: 확정 14건 전부 MINOR/NIT(CRITICAL/MAJOR 0) → 채택: ①최고가치=**보호 청산이 stale-게이트 armed에서도
얼지 않음** 회귀 테스트(equity_source_stale은 entry RiskEngine에만 흐르고 manage/exit 무관=구조적 분리 영구 고정)
②OrderTickReport.equity_source_stale 노출(형제 차단기 관측 패리티) ③zero-equity 경계 mutant 사살 ④A3 stale-DD
주석 정정. **검증=Codex /codex-safety GO(MAJOR 수정 재확인)+deep-review**. **3,171 passed**·ruff clean·+7 테스트.
**잔여 residual(정직)**: resting-LIMIT(L1/L2)이 stale 直前 이미 broker에 제출됐으면 체결→build는 stale 게이트가
안 막음(kill-switch resting-BUY와 동류 선재 잔여, L3가 공통 fix·C8 alert가 수동 cancel 경로)·daily-loss alert
attribution noise(MINOR, defer 동의).

**P4 preflight ⓐⓑ + B-1-4 무인 BUY 가드 완료(2026-06-13, order-path)**: **ⓐⓑ(`f93cedb`, alert-only 부팅 통지)**=
ⓐ `--account-equity` help 명확화 + 양수 inject 부팅 경고(테스트용·live 성공 시 덮어쓰임·실패 시 ⓒ가 PAUSE,
라이브 점화엔 0). ⓑ 부팅 시 legacy(pre-RG-M2) open-BUY 인텐트(commit_price=None) 표면화(gross stop FLOOR
under-count). Codex /codex-safety GO + LOW 정정(legacy open_buy는 정상 재시작 안 지움=fill 재입양/수동 reconcile).
**B-1-4 무인 BUY 가드(`549c3cc`, 만료형 trading-arm opt-in 기본 OFF)**=`v3_trader/risk/trading_arm.py`(read=FAIL-CLOSED·
write·arm_for_minutes, kill-switch 역게이트) + REQUIRE_TRADING_ARM env + --arm-minutes N(MAX_ARM_MINUTES=720 클램프).
켜면 신규 진입이 신선한 arm 요구 → attended 1회 무장→만료→다음날 무인 실행(플래그 미전달)은 매수0(ENABLE_TRADING
방치해도 구조적 차단). order_tick skip_submit|=trading_disarmed(entry-only·청산/kill/관리 무관)·매 틱 재read.
**검증=Codex /codex-safety 4라운드 + deep-review 30-agent**: 실결함 적발·근본수정 — fail-closed 크래시 갭 3종
(비-UTF-8 UnicodeDecodeError·3.11 int-digit ValueError·astimezone OverflowError→broad except로 매 틱 보호경로
크래시 차단=CRITICAL)·**MAJOR --arm-minutes 상한 없음**(fat-finger 다일 arm=방어 자체 footgun→720 클램프)·arm write
실패 graceful·relative cwd 경고. **3,196 passed**·ruff clean·+34 테스트. **⚠️ owner 액션(미적용=B-1-4 방어 OFF)**:
①`env/trader.paper.env`에 `REQUIRE_TRADING_ARM=true`(example 참조) ②attended 점화 시 `--arm-minutes 480`
③**deployed env에 ENABLE_TRADING=true 적발(Codex)** — 의도 아니면 false. kill_switch.py 동일 except 갭=별도 task 등록(선재).
**→ P4 점화 preflight 전체(ⓐⓑⓒ) + B-1-4 완료**.

**6/12 09:00 order-루프 사고 근본규명+수정(2026-06-13, `323d0b2`)**: 대표님 지적("섀도우 의도로 true")이
맞았음 — ENABLE_TRADING=true는 의도된 섀도우 설정(6/12 로그로 확정: enable_trading:true+live indicators+
regime_soft). **진짜 문제 = order 루프가 부팅 38초 만에 죽어 섀도우가 실제로 안 돌고 있었음**(주문 0).
근본인과(전부 실측): ①observe/order launchd 같은 초 부팅(같은 paper 키)+전일 09:00 토큰이 08:50 만료
(24h−10min)→매 영업일 동시 캐시미스→동시발급→KIS 1키/1분→order 403 ②당시 HEAD(b16fefa)는 P2-3 캐시
이전 ③supervisor 재시작 2/4/8/16s(30s)<60s cooldown→전부 차단→5크래시 브레이커 영구 halt. P2-3 배포 후에도
매일 403 크래시 1건+observe(supervisor 無)가 지는 날 그날 관측 전손 잔존. **수정(common/kis/auth.py)**=
①single-flight flock(발급 전 lock→획득 후 캐시 재확인→패자는 승자 토큰 채택=403 구조적 소멸, 타임아웃/
비POSIX→unlocked degrade=데드락 금지) ②cooldown-wait(즉시 raise 대신 잔여 bounded 대기 1회→캐시 재확인→
재발급=일시장애 ≤60s 자가회복, cache_path=None은 기존 계약). force=거부토큰과 다른 캐시만 채택. **검증=
Codex /codex-safety GO(CRITICAL/MAJOR 0)**·+8 테스트(스레드 동시발급 1-POST 실증)·**3,212 passed**·ruff clean.
부가 실측: 6/13(금) 09:00 런 자체가 없음(observe/order 로그 6/12가 마지막=머신 슬립 추정, owner 운영 확인).
동시 세션이 kill_switch 견고화(내가 등록한 task) 진행 중=무접촉(이후 `24136ca`+`2bccdfa` 완결 확인 —
공유 fail-safe reader 추출, 검수 PASS). ⚠️정정: "6/13(금) 머신 슬립 의심"은 오판 — 6/13=**토요일**(주말,
launchd 원래 안 돎). 다음 거래일=월 6/15.

**P4 마무리(2026-06-13 토): 비-게이트 항목 전부 완료 — 잔여=월요일 통합 attended 세션 1개**:
**B-1-6① 거래일 캘린더 근본수정(`4e8f858`)**=KIS 휴장일 API(CTCA0903R) 기반 `common/kis/holiday_calendar.py`
(KrTradingCalendar, 모든 답 bool|None=모름→기존 동작 fallback). probe 실측(`scripts/probe_kis_holiday.py`):
**prod quote 키(P2-6)에서만 작동**(paper=EGW02006)·개장 권위 필드=**opnd_yn**(tr_day_yn은 주말에도 Y=실측
함정)·20260613(토)N/20260615(월)Y 검증. 배선=⑴KospiRegimeFeed stale 거래일-인지(놓친 개장일>1=stale,
dead-feed 11일 침묵 통과 갭 폐쇄·None=11일 근사 fallback) ⑵order_loop 휴장일 session_open 차단(진입만·
**배치=보호청산 섹션 F 뒤·게이트 G 직전**=Codex HIGH 수정[캘린더 네트워크 read가 첫 틱 보호청산 스톨 가능
했던 sequencing]·holiday_closed 관측). Codex /codex-safety 2R GO(HIGH·MEDIUM[stale alert 거짓사유]·LOW×2
전건 수정)·+20 테스트·**3,242 passed**. **B-1-6②=SCAN-7이 이미 해소 확정**(activation_policy archetype별
rvol_confirm 집행, 실코드 증거 종결). **B-3-3 ✅**=운영 cadence 맵(runbook §7). **런북 갱신**=월요일(6/15)
통합 attended 세션 플랜(B-1-3 양성경로+L3 probe 2종+B-1-1+B-3-2 한 세션, ⚠️launchd 09:00 자동기동과 수동
점화 동시 가동 금지 절차 포함)+stale 문구 정정(P3-1 env 배선 반영·"상승장 전제" 삭제).

**P5 착수 — P5-1(RG-M3) KOSPI 3-state 라벨 코어 완료(2026-06-13, `22c3c60`, measure-first·trade-inert)**:
시장 regime을 BULL/SIDEWAYS/BEAR + dwell 히스테리시스로 라벨링(`kospi_regime.py`: classify_kospi_state·
_raw_state 밴드[BULL price>ma20∧20d>1.0=kospi_trend_min 정합·BEAR price<ma20 strict∧<-1.0·dead-zone
SIDEWAYS]·_most_recent_dwell_run 고정 lookback 후방탐색). **행동 무변경 계약**: kospi_trend_ok 이진 게이트·
family_scores·activation 무접촉(라벨/관측만, 게이팅=RG-G 측정 후). feed가 state 부착(window 강제·예외 가드·
b.date<td 미래봉 제외)·리포트 노출. **검증=Codex /codex-quant 3R + deep-review 29-agent**: 실결함 다수 적발·
근본수정(특히 **determinism MAJOR**: 전방 fold-from-seed가 진동 시 oldest-day seed 영속→라벨이 payload
길이 의존[production params 재현]→고정 lookback 최근 dwell-run 후방탐색으로 교체=결정론, Codex 5만케이스
검증)+대칭 dead-zone·params 검증·window 분기 강제·미래봉 제외·예외 가드·비유한 검증. **3,281 passed**·
+40 테스트·ruff clean. **잔여**: P5-1b scanner-side provenance 측정축 스탬프(KOSPI index scanner fetch=새
경로)·RG-G 게이팅(측정 통과 후). **다음**: 월 6/15 10:00 attended 통합 세션(P4 라이브, 런북 §플랜) →
L3 본구현(probe 입력) → P5-2(regime vote 2겹 해소, scanner-side 즉시) → RG-M1/P5-4 consumer(데이터 누적 후).

**시장 레짐 게이트 제거(P5-2 완료) + 지지선 '선→구간' 진입(2026-06-13, 대표님 지침 "동적이지 못한 전역
차단=쓰레기 자동매매·차단은 진짜 쓰레기 주식만, 나머지는 가중치/느낌")**: **P5-2(`b1bbb73`)**=kospi_trend_ok
전역 hard 게이트 **3겹 전부 제거**(①activation_policy.universal→spread_ok만 ②_regime_engine vote-only
③Codex 적발 숨은 3번째=SWING_TREND RVOL SOFT_ZONE corroborator kospi_trend_ok→level_respect). 레짐은 이제
소프트 가중치(REGIME_WEAK risk_score)+P5-1 코호트로만. Codex /codex-safety=안전경계 무변경(RiskEngine hard
체인·setup-trigger·watcher trigger·stop 사이징 그대로, 변경=전략 공격성뿐). RiskEngine 전수감사=hard block
14종 전부 SAFETY/쓰레기·전략신호(RSI/MTF/volume/sector/regime)는 이미 soft. **지지zone(설계 SSOT=
`docs/support_zone_design.md`, Codex GPT Pro 조사+14에이전트 워크플로 적대검증)**: 단일 지지선=lo==hi degenerate
zone, zone 승격=리스크 기하(alpha 아님·measure-first). **W(`a167cbf`, 스캐너 trade-inert)**=KeyLevels
+support_zone_lo/hi/count·_opt_zone(적대검증 적발 lo<=support<=hi 자가-DoS·±30% category error 실측 재현 후
드롭)·ranker stamp. **L1·L2(`03194b1`, order-path, Codex /codex-safety GO)**=watcher target=zone_hi·stop
floor=zone_lo(thesis-safe 게이트: flat 앵커 ∧ trigger∈zone)·**risk_sizer per_share_risk=entry-stop 재계산**(이전
stop_distance 고정=zone 깊은 stop이 qty 미축소 실버그 수정). **L3(`bd06b84`)**=level_respect 활성화 게이트가
지지 zone 인지(signals_assembler support_zone_lo/hi emit·support hold-test 기준을 zone이 .support 포함 시
zone 하단으로=watcher 진입 게이트와 동일 조건 → 활성화↔진입 정합). Codex /codex-safety safety-neutral·적발 MINOR
비정합을 watcher 미러로 해소. **Slice0 un-block(`bacdb7b`·`18721b8`·`036e2f5`)**=KR 호가단위(BLOCKED 사유였던
권위표 미확보를 2023-01-25 개편공지 2출처 수렴으로 검증)→`common/utils/kr_tick.py`(round_to_kr_tick 매수down·
매도up)+order-path 통합(`_submit` 송신점·order_loop PULLBACK_LIMIT sizing前 정렬=**Codex MAJOR naked 윈도우
해소**·OSM/commit/wire 단일소스)+`scripts/probe_kis_tick.py`(호가사다리 실측대조, owner 장중). 지지선 선→구간
W·L1·L2·L3·Slice0 **전부 완료**. **3,330 passed**. **잔여(전부 게이트)**: ⓐowner 장중 `probe_kis_tick` 표 확정·
±30% fail-loud(후속) ⓑM(zone-vs-line forward=per-trade 추적+데이터 누적 후) ⓒ**P4 라이브 점화**(레짐 차단 제거+
지지 구간 진입으로 하락장서도 실진입·attended+소액+kill-switch, 월 6/15 통합 세션).

**P8 잔여 자율 마무리(2026-06-14, 대표님 선택=게이트 없는 스캐너 P8 remainder 자율 완료)**: 두 슬라이스
완료. **A-2-6 돌파 저항 confluence 측정축 완료(`e4dadb3`, scanner-side·measure-first·trade-inert)**: support
confluence와 대칭으로 "돌파해야 할 벽의 두께"(현재가 위 저항 밀집)를 측정 cohort 축으로 추가. `level_confluence.
nearest_resistance_zone`(zone 전체가 price 이상=`z.lo>=price`)+`KeyLevels.resistance_zone_lo/hi/count`(additive·
구파일 byte-동일·_opt_zone(prefix) 일반화)+ranker `_RESISTANCE_CONFLUENCE_KEYS`(=_LEVEL_MAX_KEYS-{vwap}) 수집→
`RESISTANCE_CONFLUENCE_n` 태그+key_levels stamp+writer 전파(누락 갭 수정=support_zone만 전파하던 버그로 측정축이
파일서 소실됐음). 차트패턴 16종 adapter가 'resistance' 키로 정규화한 돌파 기준 밀집도. 랭킹/activation/playbook/
order 무접촉(family={}, 원칙 G). **Codex /codex-review 2R(gpt-5.5 xhigh)**: MAJOR 1 적발·수정 — straddle
zone([99,101]@100, center==price)이 support·resistance 동시 분류로 측정축 오염(99=이미 돌파된 레벨) →
판정을 zone 전체 기준(support `hi<=price`·resistance `lo>=price`)으로 변경, straddle 양쪽 제외. 재검수 CLEAN.
+19 테스트. **P8-6 대시보드 stWatch SL/TP/RR 컬럼 완료(`9593d10`)**: DASH-3 백엔드(JSON 계약 sl/tp1/rr)는
이미 흐르고 있었고 동시세션 index.html 점유로 보류였던 표시 3컬럼(예상손절 neg·예상익절 pos·R:R) 추가. **라이브
browser preview 검증**(임시 state 9378): 헤더 3컬럼·005930=70,000/80,000/4.00·미triggering=honest "—"·색상클래스·
console error 0. **3792 passed**·ruff clean·git clean. **P8 가게이트 remainder 판정**: A-2-5 scanner-side=이미
완료(intraday_signals 토글 엔진 등록됨)·`/engines` 비전=완료(role 그룹+pattern+on/off)·A-3-2 scan-time brief=
소비자 부재(`/brief` on-demand 생성)→A-4-5 예약브리핑 게이트 뒤 dangling 회피로 보류(원칙 D). **잔여 P8(전부
게이트 or 저가치)**: DART from-scratch·BOK(post-shakeout)·VKOSPI(데이터 dead)·NXT_PRE probe·intraday-entry
order-path·/chart·/mtf·/compare 표시 커맨드(저가치, 미착수). **다음 우선순위(변동없음·자율불가)**: P4 라이브 점화
(상승장+attended, 월 6/15 통합세션)·P7 측정→가중(데이터 누적 후)·RG-M1 consumer.

## backlog 요약
> generated by `aibrain_validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | T4 KR 미시구조/수급 신호 (체결강도·OFI·dual-bu | backlog | P2 |
| AB-0003 | T5 청산/리스크 거버너 (chandelier·time-sto | backlog | P1 |
| AB-0004 | T6 DART 펀더멘털 + BOK 매크로 (Piotroski  | backlog | P2 |
| AB-0005 | T7 운영 표면 (Discord ops 커맨드·예약 브리핑·d | backlog | P3 |
| AB-0006 | §6.3 aibrain 자가강제 강화 (pytest attes | backlog | P2 |
| AB-0007 | T-env Discord 채널 ID 이관 (GUILD/SCAN | backlog | P3 |

> done: AB-0001

## 다음 시드
- 고정 우선순위(LOOP ④): owner-pinned > safety/실거래 > failing checks > blocker > impact backlog.
- 현 우선순위: **뼈대 통합 12단계**(`flow/00_OVERVIEW.md §3` 순서) — 첫 타깃 `03_market_context`.
- 각 stage = 자료조사(무기고 총동원)→구현계획→갈아엎기→검수(Codex+자체 둘 다)→보완→재검수. 봇 가동·실자본은 뼈대 완성 후.

## 승인 대기
- (없음)
