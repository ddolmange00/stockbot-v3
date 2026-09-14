---
type: research
status: final
date: 2026-09-15
owner_id: CHANGELOG 2026-09-14
source: session 8517b372 scratchpad/research/carryover.md
---

# carryover — 열린 항목 전량 승계표 (2026-09-14)

> 조사자 = researcher. 읽기 전용. **유지/종결/폐기 판정은 하지 않는다(lead 몫).**
> 원문 열 규약: 체크박스 줄의 원문을 그대로 싣되, 항목 본문이 여러 줄이면 `⏎` 로 이어 붙이고
> 6줄을 넘는 장문 항목은 **출처 열의 줄 범위가 원문 전량을 소유**한다(`PLAN.md:681-694` 처럼).
> 이 규약은 축약이 아니라 포인터이며, 범위 안 한 줄도 버리지 않았다.
> 현재 상태 근거 열 = 이 세션에서 코드/문서로 확인한 것만. 미확인은 `미확인` 으로 적었다.

| # | 출처(파일:줄) | 항목 원문 | 종류 | 현재 상태 근거 |
|---|---|---|---|---|
| 1 | flow_V2/PLAN.md:161-162 | `- [ ] 대표님 승인 아래 전용 OAuth env·등록 IP를 확인하고 제한 holdings probe, stale 전환, 주문 endpoint 0건, 스케줄 설치·운영 채택을 실증한다. 이 항목 전에는 Phase 3 완료나 live 연결로 판정하지 않는다.` | 체크박스/owner결정 | PHASES.md:117 Phase 3 게이트와 같은 축. 2026-07-30 owner 승인 probe 1회는 완료(holdings 0개·주문 0건) — CLAUDE.md 승인대기 절 |
| 2 | flow_V2/PLAN.md:276-280 | `- [ ] **RD-8.11 다음 데이터 축 후보 (KIS 카탈로그 334 API 전수 수색 2026-08-02 — 전부 보유 키·실존 확인)**: ①신용잔고 일별추이(daily_credit_balance) ②ETF NAV·괴리율 ③배당일정(ksdinfo_dividend)·배당률 상위 ④체결강도 상위(volume_power) ⑤우선주 괴리율 상위 공식 TR. 부재 확정 = 공매도 잔고·외국인 보유율/소진율` | 체크박스 | 5종 미배선(문서상). ⑤ 자체계산은 SC-4 에서 구현 — flow_V2/PLAN.md:244-245 |
| 3 | flow_V2/PLAN.md:681-694 | `- [ ] **KP-3 관리 루프 (착수 2026-08-04)**: 주기 재평가→비중 조정 제안→shadow 집행·단타 sleeve 편입. 13F/ARK 보유종목 비교(EDGAR·ARK CSV)는 이 단계. …` (전문 = 줄 681-694) | 체크박스 | 하위 KP-3a~3d 는 전부 `[x]`(695-741). 부모만 열림 = 13F/ARK 비교 미구현 — flow_V2/strategy/README.md:258 |
| 4 | flow_V2/PLAN.md:742-750 | `- [ ] **SC 선별력 트랙 (owner 우선순위 1 확정 2026-08-04 — "제일 중요한게 스캔·미친 깊이 분석")**: 스캔 품질 + 종목 분석 심화 = 수익 원천. …` (전문 = 줄 742-750, 경계 = 871-872) | 체크박스/owner우선순위 | 하위 SC-0/3/4/5 = `[x]`, SC-1·SC-2 열림(아래 5·6) |
| 5 | flow_V2/PLAN.md:765-774 | `- [ ] **SC-1 데이터 기반**: ①일봉 620일 KRX 벌크 백필 실행(UNADJUSTED 한계 = corporate-action gap omit 정직 유지·표본 편향 표기) ②✅ 벌크 밸류 provider 완료 … ③**장기 forward 측정 계약 동반 신설**(주/월 지평·거래일 캘린더 — 제약 ⑤: 측정 없이 축적하면 영원히 검증 불가)` | 체크박스 | ② 완료. ① 백필 = DK-5 에서 381/415 세션(KRX 서버측 장애) — flow_V2/PLAN.md:1447-1449 |
| 6 | flow_V2/PLAN.md:775-791 | `- [ ] **SC-2 횡단면 1층(전 유니버스)**: 밸류+모멘텀(12-7 — 백필 후)+섹터 상대 → 산업내(중분류) percentile → **core 편입 후보 랭킹 producer** … 죽은 momentum 3키 부활.` (잔여 3건 = 789-791) | 체크박스 | producer·forward·데스크 소비자 완료(778-788). 잔여 = raw_factors momentum 3키 부활·스냅샷 1.7MB/일 retention 미등록·forward 표본 오늘부터 |
| 7 | flow_V2/PLAN.md:873-879 | `- [ ] **KN AI 지식·두뇌 트랙 (owner 지시 2026-08-05 …)**: 조사 = grok 실접근 … 역할 분담 확정: 로컬(Ollama)=읽기·추출·제안 생성만 · owner=채택 판정 · Claude=채택분 정식 게이트 구현` | 체크박스 | 하위 KN-0~KN-4·QL·QP 전부 `[x]`. 부모만 열림 |
| 8 | flow_V2/PLAN.md:1143-1204 | `- [ ] **KP-5 성과 기반 회전 루프 (owner 운용 철학 재정의 2026-08-04)**: "무조건 홀딩 기각 — 공격적 회전". …` (전문 = 줄 1143-1204, 🔴 live 승격 게이트 = 1193-1197, KP-2b 검수 이연 승계 6건 = 1198-1204) | 체크박스/잔여위험 | KP-5a~5d 완료. 잔여 = ⑥적립 가속(트랜치 12 재조정)·🔴 현금 예약 2건·거버너 sell-down owner 판정·실적일 강제 재평가 트리거 |
| 9 | flow_V2/PLAN.md:1205-1207 | `- [ ] **KP-4 데스크 헤지펀드급 완성 (owner 지시 2026-08-03 — "시작·홈·로딩·탭 디자인·콘텐츠 보완, 진짜 증권사·헤지펀드급 시스템")**: 조사 근거 = 데스크 실물 전수 인벤토리(미소비 18라우트·15섹션 실측) + 플랫폼 표준 조사` | 체크박스 | 하위 KP-4.1·4.4·4.4c·4.5 열림(아래 10~13), 4.2·4.3·4.6 = `[x]` |
| 10 | flow_V2/PLAN.md:1208-1221 | `- [ ] **KP-4.1 벤치마크 레이스 정직화(최우선 — 화면 숫자 편향 수리)**: ①~~미장 자산 환율 미환산~~ 완료 … ②코스피/코스닥 배당 제외 가격지수 … 다음 행동 = ISCD 후보 probe(네트워크·owner 게이트) 후 교체, 불가 시 basis 정직 라벨 유지` | 체크박스/owner결정 | ① 완료. ② 미해결(KRX TR 지수에 대응하는 KIS ISCD 미확인, 저장소 grep 0건). 잔여 = 미장 축 blank_reason 미렌더·`test_surface_export.py:3592` stub basis 어긋남 |
| 11 | flow_V2/PLAN.md:1242-1265 | `- [ ] **KP-4.4 잔여 데이터 배선(생산자 실존·화면 0)**: …` (전문 = 줄 1242-1265) | 체크박스 | 본문 대부분 완료 기록. 잔여 = `UsShadowPerfReader` blank_reason 미탑재 · 개선 루프 `/api/improvement` 미소비(1265) |
| 12 | flow_V2/PLAN.md:1266-1280 | `- [ ] **KP-4.4c `kr_index_live` 등락률 타당성 가드(2026-08-03 — 의심 제기→실측으로 반증→가드 존치)**: …` (전문 = 줄 1266-1280) | 체크박스 | 잔여 = ②KOSPI200·업종 38행 교차 영구 UNKNOWN ③index.html 미배선(DK-0 으로 index.html 은 은퇴 — PLAN:1461) ④LLM 프롬프트 suspect 지시 없음 |
| 13 | flow_V2/PLAN.md:1281-1317 | `- [ ] **KP-4.5 정직성·UX 수리**: ①~~브리핑 카드 사유 없는 소멸 7경로~~ 완료 … ②스플래시 HIG 정합 검토 … ④INTRADAY/POSTMARKET 브리핑 producer 부재 검토 ⑤보유종목 이벤트 캘린더(배당락·관리종목·거래정지) — 데이터 소스 부재로 미배선` | 체크박스 | ①③⑥ 완료. 열림 = ②스플래시 HIG · ④브리핑 producer 검토 · ⑤ 3소요(ⓐ종목상태 일1회 영속 producer ⓑ배당 일정 소스 probe ⓒ데스크 카드) |
| 14 | flow_V2/PLAN.md:2102 | `- [ ] **W11-B(진행)**: Alpha Vantage 무료 키 provider(NEWS_SENTIMENT·EARNINGS_CALENDAR 후보 — 예산 원장·키 마스킹 락).` | 체크박스 | 워커 슬롯 e6f866ba 로 일부 배선(PLAN:2169). 25/일 하드캡 — CLAUDE.md 상태블록 |
| 15 | flow_V2/PLAN.md:2114-2119 | `- [ ] **W13 데스크 재정립(owner 2026-09-06 06:2x 원문)**: "국장탭이랑 미장탭 나뉘어져있는데 한 페이지 안에서 탭구분 … 모바일에서 사이드바를 아래로 가로로 … ai티나지않게, 30년차 전문 트레이더 관점"` | 체크박스/owner지시 | ①인벤토리 ②명세서 ③구현(C1·C2·C3·S1·S2) ④실브라우저 전부 `[x]`(2124-2144). 부모 체크박스만 열림 |
| 16 | flow_V2/PLAN.md:2120-2123 | `- [ ] **데스크 헤더 DEGRADED 사유(실브라우저 실측 05:5x)** — `instrument_workspaces` PARTIAL(SCENARIO_CANDIDATE_MISMATCH 47·SCENARIO_EVIDENCE_MISMATCH 6·CANDIDATE_NOT_PINNED 41) · `trading_scenario_views` PARTIAL(ANALYSIS_IDENTITY_MISSING 53) · `sector_rs` 낡음(8/28, 주말). 오늘 스캔 0 이라 9/4 이전 산출의 identity 드리프트로 추정(**미확인**)` | 체크박스/잔여위험 | L2(05969ff5)가 근본 수리 → 두 구획 BROKEN→LIVE(47/6/53→0) — PLAN:2146. `sector_rs` STALE 만 잔존 |
| 17 | flow_V2/PLAN.md:2147 | `- [ ] **L1 safety 감사(opus, 17928f28)** — … **accepted S2 3건**: ①사다리 경로 참여율 clip 우회 ②X-1 발화 게이트도 −44% 동반 완화 ③롤백 노트(`git revert 17928f28` 단독은 러너 부팅 불가) · S3 다수` (전문 = 줄 2147) | 잔여위험/게이트 | ①은 L1-fix(3b74761d)로 수리 — PLAN:2146. ②③ 및 S3 목록은 열림 |
| 18 | flow_V2/PLAN.md:2626 | `- [ ] **SH-1.1 전략 인벤토리:** 모든 스캔 전략·진입 playbook·관리·청산을 `필수/보류/제외`로 분류` | 체크박스 | strategy/plan.md:20 은 "**완료**(배선 실측) → owner 결정 없음"으로 표기 — **두 문서 상태 불일치** |
| 19 | flow_V2/PLAN.md:2627 | `- [ ] **SH-1.2 1:1 추적:** 필수 전략마다 detector → scenario/plan → watcher → trigger → risk → shadow consumer 연결표 작성` | 체크박스 | strategy/plan.md:21 "완료(orphan 0·근거 file:line)" — 상태 불일치 |
| 20 | flow_V2/PLAN.md:2628 | `- [ ] **SH-1.3 불완전 기능 판정:** `NOT_IMPLEMENTED`, placeholder, unwired producer를 구현/제외/삭제 중 하나로 귀속` | 체크박스 | strategy/plan.md:22 "완료(계층 A~D·미소유 0)" — 상태 불일치 |
| 21 | flow_V2/PLAN.md:2629 | `- [ ] **SH-1.4 대표님 승인:** "원하는 매매 시스템"의 필수 범위와 제외 범위를 문서로 확정` | owner결정 | strategy/plan.md:86-90 "owner 결정 없음(전부 유지·구현)" 결론. 승인 문서 자체는 미확인 |
| 22 | flow_V2/PLAN.md:2650-2654 | `- [ ] **F3 ASOF 태그 카디널리티(적대검수 S3)**: `SUPPLY_DATA_ASOF_*`·`SHORT_DATA_ASOF_*` 가 engine_votes 의 첫 무한-카디널리티 태그다(거래일마다 새 태그 2개). … as-of 는 votes 가 아니라 provenance 필드로 옮기는 것이 옳다. 소유 = quant-reviewer` | 잔여위험 | 미확인(코드 대조 안 함) |
| 23 | flow_V2/PLAN.md:2656 | `- [ ] **SH-2.4 데이터 품질:** 완료봉·watermark·stale·provider provenance를 후보와 판단 기록에 유지` | 체크박스 | observe/plan.md:24 = 신선도 나이 영속 배선 완료·실분포 수집/임계 보정/live 경로 잔여 |
| 24 | flow_V2/PLAN.md:2657 | `- [ ] **SH-2.5 호출 예산:** 벌크 시세 probe 후 실제 앱키 단위 calls/sec·tick 예산을 고정` | 체크박스 | observe/plan.md:25 = prod 콜지연 probe 완료(p50 0.128s·p95 0.132s → DOWNGRADABLE), 벌크 다중종목 구분 검증 미완 |
| 25 | flow_V2/PLAN.md:2658 | `- [ ] **SH-2.6 매크로 오버레이:** BOK 금리·환율 1차(전면 부재축) — 설계 후 owner 1회 승인` | 체크박스/owner결정 | ECOS 매크로 9지표는 RD-8.14 로 배선(PLAN:308-312) — SH-2.6 의 "신호/브리핑 소비" 축과 동일한지 **미확인** |
| 26 | flow_V2/PLAN.md:2659 | `- [ ] **SH-2.7 유동성 임계 재교정 주기:** 코스닥 일평균 거래대금이 2026 상반기에 반토막(01월 14.9조 → 07월 6.9조)이다. `KR_MIN_TURNOVER_KRW` 류 임계를 고정값이 아니라 월별 재교정 대상으로 승격` | 체크박스 | **구현 확인** — krx_universe.py:332-333 분위 재교정 + 클램프. 체크박스만 미갱신 |
| 27 | flow_V2/PLAN.md:2685-2689 | `- [ ] **SH-3.0c conviction A등급 도달률 소유:** `grade_a_min=3`(5축 중 3점) 미만이면 IMMEDIATE→QUEUE 강등. rvol 축이 막히면 B/C 가 기본값이 되고 IMMEDIATE 가 구조적으로 소멸한다. **선행 = SH-3.0b 표본 축적**` | 체크박스 | SH-3.0b(RVOL 적응형 부활)는 `[x]`(2679). 도달률 실측은 미확인 |
| 28 | flow_V2/PLAN.md:2690-2692 | `- [ ] **SH-3.0d 강등·loose 사유 영속:** `intent_demoted_by` 가 EntryEvalRow 에만 있고 **디스크로 안 내려간다**(프로덕션 소비자 0) → 07-20 강등 305건을 durable 산출물에서 재구성 불가. shadow 경로엔 강등 로그조차 없다` | 체크박스 | S2 band_transitions 원장(90842f29)이 일부 흡수 가능 — PLAN:2254. 직접 대조 미확인 |
| 29 | flow_V2/PLAN.md:2694 | `- [ ] **SH-3.1 시나리오 완전성:** 필수 전략의 entry/stop/target/invalidation/wait/expiry가 진입 전에 결정 가능` | 체크박스 | FLOW_MAP §3-B 11 playbook 전부 PARTIAL(2026-07-14 실측) |
| 30 | flow_V2/PLAN.md:2703 | `- [ ] **SH-3.2 사건 기반 발화:** 단순 점수 임계가 아니라 전략별 확인 사건과 무효화로 YES/WATCH/DISCARD 결정` | 체크박스 | SYSTEM_CHECKLIST §③ "YES/WATCH/DISCARD 분기 = **P**" |
| 31 | flow_V2/PLAN.md:2705 | `- [ ] **SH-3.4 미진입 정직성:** block/reject/wait/expire 이유를 누락 없이 영속하고 Dashboard에서 재생 가능` | 체크박스 | deny_ledger·observation_history·band_transitions 3원장 존재 — learn/README.md:93-94 · PLAN:2254 |
| 32 | flow_V2/PLAN.md:2706-2709 | `- [ ] **SH-3.5 parity:** Shadow와 향후 Live가 동일 입력에서 같은 진입 intent를 생성하는 계약 테스트` + `[~] 11전략 Shadow 관통 완료(2026-07-21)… 잔여 parity 1건 = loose 사다리 조립 실패 시 Shadow 는 PULLBACK_LIMIT 복원·live 는 no_submit` | 체크박스/잔여위험 | 잔여 1건 명시 |
| 33 | flow_V2/PLAN.md:2715 | `- [ ] **SH-4.1 체결 모델:** 호가/분봉 기반 touch, gap-through, 지연, 부분체결과 거래비용의 보수적 Shadow 모델 확정` | 체크박스 | 하위 SH-4.1-partial `[x]`. DK-18 S1 이 `kr_l1_counterfactual.v3` 로 대폭 진전 — learn/README.md:180-182 |
| 34 | flow_V2/PLAN.md:2721 | `- [ ] ~~SH-4.1b(구)~~: 당일 상·하한가·기준가 권위 소스. KIS 필드명 미검증 → 발견 probe 스크립트 배치 완료…` (**취소선 = 이미 대체됨**) | 체크박스(취소선) | 상위 SH-4.1b `[x]`(2720)가 필드 확정(`stck_mxpr`/`stck_llam`/`stck_sdpr`) |
| 35 | flow_V2/PLAN.md:2722 | `- [ ] **SH-4.1a 체결 defer 상태머신:** SH-4.1b 데이터 후. lock 시 no-fill/defer, 첫 tradable에서 `min(반등가,최초block가)` fill(개선 금지), D7 영속·재시작 복원` | 체크박스 | shadow_lifecycle 이 lock 분류·pending 영속·불리한 값 체결 구현 보고 — infra/README.md:91. 완전 일치 여부 미확인 |
| 36 | flow_V2/PLAN.md:2723 | `- [ ] **SH-4.1c KONEX ±15%:** 현재 universe(KOSPI/KOSDAQ) 밖 — KONEX 편입 시 board 계약 + 밴드 소스 동반` | 체크박스 | 현재 유니버스 밖(설계상 비활성) |
| 37 | flow_V2/PLAN.md:2724 | `- [ ] **SH-4.2 리스크 불변식:** 1R·gross·heat·동시 포지션·daily/DD would-halt를 모든 진입/추가매수에 적용` | 체크박스 | risk_engine 17종 hard block 구현 확인(risk_engine.py:46-83) |
| 38 | flow_V2/PLAN.md:2725 | `- [ ] **SH-4.2b 표본 수집기 분리:** … 잔여=①episodes 대시보드 노출 ②heat/max_positions 거절의 deny_ledger 흐름 검증` (전문 = 줄 2725) | 체크박스 | risk/plan.md:59-65 는 "SH-4.2b 완료(2026-07-20)" 로 표기 — **두 문서 상태 불일치** |
| 39 | flow_V2/PLAN.md:2726 | `- [ ] **SH-4.2c 누적 DD 서킷 재검증:** `cumulative_drawdown_limit_pct=8.0`(risk_engine.py:51)은 E[MDD]=1.2533·σ·√T 기준 σ연20% 가정 시 3개월이면 12.5%로, 참 엣지가 있는 전략도 조기 차단한다. **owner 결정 = 실측 σ̂ 재측정 후 상향**` | 체크박스/owner결정 | 값 8.0 코드 확인 — risk_engine.py:51. σ̂ 재측정 미수행(표본 부족) |
| 40 | flow_V2/PLAN.md:2727 | `- [ ] **SH-4.3 계획 추가매수:** 사전 계획된 사다리와 수익 중 증량만 허용하고 `pyramid_add_unwired` 제거` | 체크박스 | manage/README.md:119 = "명시적으로 닫힌 경로로 유지" |
| 41 | flow_V2/PLAN.md:2728 | `- [ ] **SH-4.3-plan-sizing(2026-07-20 발견):** EB-1 worst-case 1R 계획 사이징이 미배선이다. `scenario_intake.py:209` 의 사이징 블록은 … `scan_orchestrator.py:837-840` 이 그 인자를 넘기지 않는다 …` (전문 = 줄 2728) | 체크박스 | **배선 완료 확인** — `trade/infra/scan_orchestration.py:1328` 이 `plan_sizing.risk_budget_krw` 전달, lead 가 2026-09-06 대조 종결(PLAN:2145 끝) |
| 42 | flow_V2/PLAN.md:2729 | `- [ ] **SH-4.3-net-denom(quant-review F7):** net_r(영속 denom=`pos.per_share_risk`)과 gross_r(재계산 denom=leg1)이 나란히 표시된다 … 피라미딩 배선 시 denominator parity 테스트 동반` | 체크박스 | U7-i(2026-08-27)가 R 분모를 실제 `entry_price−initial_stop` 으로 통일 — us_flow/plan.md:238-243. 잔여 여부 미확인 |
| 43 | flow_V2/PLAN.md:2730 | `- [ ] **SH-4.4 동적 관리:** stop 단조상승·부분익절·time-stop·뉴스/패턴 무효화·EOD 정책 관통` | 체크박스 | manage 전 분기 구현 확인(models.py:75-129) · SYSTEM_CHECKLIST §④ "대부분 D" |
| 44 | flow_V2/PLAN.md:2740 | `- [ ] **SH-5.1 net 성과:** 세금·수수료·슬리피지·갭 손실을 반영한 trade/strategy/regime별 net-R` | 체크박스 | shadow_trade_summary 가 net 공급, 구 레코드만 `net_available=False` — learn/README.md:95 |
| 45 | flow_V2/PLAN.md:2741 | `- [ ] **SH-5.2 귀인:** 진입 당시 데이터·전략·상황·관리 결정과 MFE/MAE·청산 사유 연결` | 체크박스 | `PnlAttribution`·excursions 구현. 슬리피지 분해 미영속 이월(ⓐ) — PLAN:1237-1241 |
| 46 | flow_V2/PLAN.md:2753 | `- [ ] **SH-5.6 공매도 레짐 단절 표기:** 공매도가 2025-03-31에 전면 재개됐다. 2020-03~2025-03 구간은 공매도 부재 레짐이라 그 데이터 기반 하방꼬리·MDD는 현 레짐에서 과소추정 — 측정 산출물에 레짐 단절을 명시` | 체크박스 | 미확인 |
| 47 | flow_V2/PLAN.md:2799-2800 | `- [ ] **⑥ (owner 정책) shadow would-halt 알림**: 현재 `capital_halt_episodes` 는 record+표면 노출만이고 텔레그램 fan-out 없음. 폰에서 would-halt 를 받고 싶은지 owner 판단 후 배선.` | owner결정 | 열림 |
| 48 | flow_V2/PLAN.md:2807-2809 | `- [ ] **SH-6.6 품질 게이트:** 2026-07-22 pytest 12,387 collected/full run exit 0(2 skip), 변경파일 Ruff·import smoke·문서/상태 게이트는 통과. 전체 Ruff는 기존 probe unused-noqa 7건, mypy는 100파일 556건으로 실패하므로 본항은 열어 둔다.` | 체크박스/게이트 | 최신 전수 = 16,012 collected·100%·exit 0(PLAN:1716). mypy 556건 상태는 미확인 |
| 49 | flow_V2/PLAN.md:2854-2858 | `- [ ] **상태손상 카운트 = SH-4.5**. heartbeat 스케줄+availability 누적과 supervisor HALT 영속·alert는 2026-07-21 운영 실증으로 종결. builder ENTRY-없는-EXIT typed diagnostics = SH-5.2 …` | 체크박스 | 부분 종결 기록 동반 |
| 50 | flow_V2/PLAN.md:2901-2905 | `- [ ] **SH-8.3 로컬 LLM 장마감 브리핑:** 실시간성을 포기하고 로컬 14b 를 **장마감 후 배치**로 한정한다 … ①당일 매매 복기 ②자가 회고 ③owner 브리핑. **모델 하한 = 14b**(실측: 7b 1/8 vs 14b 7/8, Fisher p=0.0101)` | 체크박스 | EOD review 배치는 워커 슬롯으로 배선(16:10) — worker:416. 브리핑 3축 구현 여부 미확인 |
| 51 | flow_V2/PLAN.md:2906-2909 | `- [ ] **SH-8.4 LLM 판단 계층 (하드웨어 선행):** 진입 파라미터 산출·시나리오 구체화. RTX 3090 24GB 도착 후 착수. 출력 계약 = **2단계** … 코드가 받을 때 **교차 불변식 검증 필수**` | 체크박스/게이트 | 하드웨어 도착 여부 미확인 |
| 52 | flow_V2/PLAN.md:2946-2948 | `- [ ] **SH-8.8 KR 지수선물 실시간:** 코스피200·코스닥150 선물. **신규 기능**(사라진 게 아니라 미구현 — 코드 심볼 참조 0건 확인). KIS 선물 시세 가용성은 `scripts/probe_kis_futures.py` 계열로 먼저 판정한 뒤 착수.` | 체크박스 | SH-8.14 절이 "국내 지수선물도 불가(`FHMIF10000000`+`101W09` output1 빔)" 로 판정 — PLAN:3003-3004 |
| 53 | flow_V2/PLAN.md:2987-3004 | `- [ ] **SH-8.14 실시간 축 전면 정직화 (owner 2026-07-22 지시):** "봇이 실시간으로 보는게 뭔지 제대로 확실히 하고 … 진짜 좀 제대로 실시간으로 하라고"` (전문 = 줄 2987-3004, ⛔ 해외 지수선물 KIS 불가 확정 = 2992-3002) | 체크박스/owner결정 | 8.14-A·8.14-B 는 `[x]`(3161-3192). **owner 만 해결 가능** = KIS 계정 해외선물 실시간시세 신청 |
| 54 | flow_V2/PLAN.md:3014-3020 | `- [ ] **② 두 목록이 다른 종목 = 다른 시스템(정상 설계 + 좀비 1건)**: … **잔여**: 화면이 두 목록을 나란히 놓아 "같은 것의 안 맞는 두 목록"으로 오독됨 — UX 구분 라벨 필요(체결/미체결)` | 체크박스 | 열림 |
| 55 | flow_V2/PLAN.md:3021-3028 | `- [ ] **③ 워치리스트 "감시상태 개판" = 로테이션 5시간 밀림**: 95종목 중 현재가 값있음 71·None 24 … **미수리 — 로테이션 속도 로직 수리 필요**` | 체크박스 | SH-8.20③ 수정(3095-3102)이 321분→60분 시뮬 확인 = **이 항목의 중복/후속** |
| 56 | flow_V2/PLAN.md:3213-3236 | `- [ ] **SH-8.12 KRX → KIS 전면 전환 (owner 2026-07-22 지시):** "krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로 파악가능하게"` (역할 7종 표 = 3223-3232) | 체크박스/owner지시 | 8.12-A/B/C/D·8.15 전부 `[x]`. S8 purge(4e3d9d36)로 KRX 코드 전면 제거 — PLAN:2598-2606. 잔여 = 섹터 RS 수치축 |
| 57 | flow_V2/PLAN.md:3376-3381 | `- [ ] **SH-9.1 틱 오더플로 신호층 (CVD·OBI·absorption·sweep+흡수 컨펌):** 진입 정밀도 최대 엣지 … 최중량 인프라(실시간 틱 파이프)라 **콜예산·지연 실측 선행**` | 체크박스/owner결정 | owner 결정 ②(틱 파이프 인프라 투자 여부) — PLAN:3401-3402 |
| 58 | flow_V2/PLAN.md:3382-3388 | `- [ ] **SH-9.2 저비용 메타패턴 묶음 (기존 엔진 위 얇은 층):** ①Al Brooks Second Entry ②TD Sequential 9-13 ③divergence+failure-swing ④anchored-VWAP ⑤naked-POC magnet/LVN ⑥event-blackout 게이트 ⑦일목 가격론 V/N/E+Fib 1.618` | 체크박스 | ⑥ 은 DK-16/L4 이벤트 창으로 부분 구현 — PLAN:1802-1813 · 2146. 나머지 미확인 |
| 59 | flow_V2/PLAN.md:3389-3394 | `- [ ] **SH-9.3 MOTIE 수출입 동향 선행 데이터:** 산업부 월간 품목별 수출액 … 검증 게이트 = 24개월 보도자료 ↔ 섹터지수 상관 백테스트(release-date PIT)` | 체크박스 | 관세청 순별 수출 축이 RD-8.14 에서 배선됨(PLAN:313-320) — MOTIE 와 동일 축인지 **미확인** |
| 60 | flow_V2/PLAN.md:3395-3400 | `- [ ] **SH-9.4 tech-debt 위생 툴 게이트 (S7 청산 게이트):** deep-review `audit` focus 렌즈는 배선 완료. 잔여 = 툴 기반 인벤토리(`vulture`·`pip-audit`·`madge`) — **의존성 설치는 owner 승인 게이트**` | 체크박스/owner결정 | owner 결정 ③ — PLAN:3402 |
| 61 | flow_V2/PLAN.md:3446-3466 | `- [ ] **SH-10.5 잔여**: ①live order_loop 관리루프 전면 세션 게이트 ②332570(7/28 오청산) 측정 오염 표기 ③~~439960 실관측 미확증~~ 종결 ④전 테스트 기준일 이동 ⑤operator 마커 TTL 부재 ⑥bars_held 과소계상 ⑦close-confirm 스킵 무마커 ⑧KP-2 자본곡선 producer 장외 기록 ⑨KIS 휴장 달력 prod 실작동 미확인` (전문 = 줄 3446-3466) | 체크박스/잔여위험 | ③ 종결. ①⑤⑥ 은 owner 확인 대상 명시 |
| 62 | flow_V2/entry/plan.md:100-101 | `- [ ] 밴드 값은 archetype 기존 파라미터를 재사용하되, **실측 표본으로 재교정**(SH-3.0b RVOL 표본이 쌓인 뒤 진입 빈도·체결 품질로). 현 값은 prior 이며 하드코딩 확정이 아니다.` | 체크박스 | 밴드 prior = BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0% — entry/plan.md:66-68 |
| 63 | flow_V2/entry/plan.md:102 | `- [ ] `support_floor` live/shadow 이원 리터럴 통일(safety-audit U-1 — 눌림 loose 로 이제 도달 가능).` | 체크박스 | 같은 파일 :131 은 C5 를 "✅ `select_pullback_support_zone` 단일 SSOT" 로 종결 표기 — **문서 내 상태 불일치** |
| 64 | us_flow/observe/plan.md:581 | `- [ ] SU-6b (별도 승인/우선순위)` | 체크박스/owner결정 | β = surprise 이력·peer 밸류·sector 상대·FRED/AV 매크로 1줄·키 유효성 probe(보유 키 소비) — PLAN:1139 |
| 65 | us_flow/observe/plan.md:582 | `- [ ] SU-6c γ 게이트 (owner)` | owner결정 | γ = stock-loan·options·SIP/목표가 premium(유료) — PLAN:1140 |
| 66 | us_flow/observe/plan.md:583 | `- [ ] SU-6d 스캔 WARN (분리 큐)` | 체크박스 | yfinance WARN 은 G1 에서 "advisor WARN 수용"으로 우회 — us_flow/plan.md:160-161 |
| 67 | us_flow/observe/plan.md:679 | `- [ ] Grok 독립 검수·반례 보완` | 게이트 | us_flow/plan.md:74 "Grok 외부검수만 Browser Bridge 연결 대기" |
| 68 | flow_V2/SYSTEM_CHECKLIST.md:242 | `- [ ] shadow 기간 납득` (실자본 전 체크) | 게이트 | 열림 |
| 69 | flow_V2/SYSTEM_CHECKLIST.md:243 | `- [ ] safety-auditor` (실자본 전) | 게이트 | DK-19 기간 다회 수행(S0/S1 0건) — PLAN:2049,2149. "점화 직전 필수"는 별도 |
| 70 | flow_V2/SYSTEM_CHECKLIST.md:244 | `- [ ] Grok 교차` (실자본 전) | 게이트 | KN-4·KP-3d 에서 codex+grok 수행 — PLAN:732,984. 점화 직전분은 미수행 |
| 71 | flow_V2/SYSTEM_CHECKLIST.md:245 | `- [ ] ENABLE 삼중 게이트 의도적 ON` | owner결정 | 기본 잠김 유지 확인 — infra/README.md:54-56 |
| 72 | flow_V2/SYSTEM_CHECKLIST.md:204 | `TR_ID / rate / regime probe — **발주 TR_ID 구세대 확정(`TTTC0802U` 잔존): 현행 `TTTC0012U` + `EXCG_ID_DVSN_CD` 전송 여부 KIS 문서 대조 후 현행화** — 점화 직전 필수` | 게이트/잔여위험 | 건의사항.md:31 에도 동일 등재 |
| 73 | PHASES.md:116 | `- [ ] `us_flow/plan.md` 소유 미장 세션·달력·시세·비용·데이터 adapter` (Phase 3 게이트) | 게이트 | U1·U2 `✅`, U3~U5 코드 존재·운영 잔여 — us_flow/plan.md:67-72 |
| 74 | PHASES.md:117 | `- [ ] 토스 공식 Open API의 accounts/holdings GET-only 격리 snapshot과 `MANUAL_EXTERNAL` ownership` | 게이트 | 오프라인 계약 완료·실 probe 1회 완료, 스케줄/운영 채택 미승인 |
| 75 | PHASES.md:118 | `- [ ] Web·Telegram·Discord가 동일 analysis/scenario/briefing identity를 읽는 renderer 구조` | 게이트 | Web(dashboard)·discord 배선. Telegram = in-process 알림 sink 뿐 — architecture.md:27-28 |
| 76 | PHASES.md:119 | `- [ ] 계좌·토큰·내부 경로 redaction과 주문·취소·kill 해제 경로 구조적 금지` | 게이트 | SurfaceEnvGuard·process_boundary 테스트로 일부 강제 |
| 77 | PHASES.md:132 | `- [ ] `ApprovedScenarioManifest`가 scan run, scenario revisions, evidence identity와 expiry를 pin` (Phase 4) | 게이트 | RD-8.17 로 `approved_shadow_scenario_manifest.v1` 구현 — PLAN:356-363 |
| 78 | PHASES.md:133 | `- [ ] 같은 종목 복수 시나리오의 `FIRST_VALID_WINS` 원자적 claim과 결정적 tie-break` | 게이트 | `shadow_scenario_claims.v1` 구현 — PLAN:364-368 |
| 79 | PHASES.md:134 | `- [ ] 포지션은 하나의 `originating_scenario_id/revision`에 귀속하고 형제 좌표로 관리하지 않음` | 게이트 | 미확인 |
| 80 | PHASES.md:135 | `- [ ] confirmation 부족·execution block·invalidation·expiry를 분리해 fail-closed` | 게이트 | 미확인 |
| 81 | PHASES.md:136 | `- [ ] 봇 OFF가 신규진입 DISARM과 기존 포지션 MANAGE_ONLY를 분리` | 게이트 | entry_pause = 진입 스위치, EXIT 무조건 허용 — execute/README.md:108 |
| 82 | PHASES.md:137 | `- [ ] 재기동·손상·stale·hard-death 복구와 판단·거부·effect 영속` | 게이트 | SH-6.1~6.4 `[x]` |
| 83 | PHASES.md:138 | `- [ ] 대표님이 cohort를 명시 승인하기 전 주문 없는 상태 유지` | owner결정/게이트 | shadow 주문 0 불변식 유지 |
| 84 | PHASES.md:148 | `- [ ] `shadow / live_dry_run / live` 모드·쓰기 파티션·부트 가드 계약` (Phase 5) | 게이트 | run_mode 파티션 = live/counterfactual 2종. `live_dry_run` 모드 존재 여부 미확인 |
| 85 | PHASES.md:149 | `- [ ] 실잔고·주문가능현금·보유·미체결·체결·취소 조회와 would-submit intent 영속` | 게이트 | execute/plan.md:24-27 "Phase 4로 넘김" |
| 86 | PHASES.md:150 | `- [ ] 주문 제출 client 부재와 Shadow/would-submit 입력·수량·가격·거절 사유 parity` | 게이트 | 미확인 |
| 87 | PHASES.md:151 | `- [ ] 부분체결·응답유실·중복응답·재시작·unknown 주문 fail-closed` | 게이트 | OSM `BLOCKING_STATES` 구현 — execute/README.md:85 |
| 88 | PHASES.md:152 | `- [ ] env 전환 전 자동 preflight와 명확한 rollback` | 게이트 | 미확인 |
| 89 | PHASES.md:160 | `- [ ] Phase 1–5 전부 완료` (Micro-live 진입) | 게이트 | Phase 2 승격 승인 대기 |
| 90 | PHASES.md:161 | `- [ ] 사전에 고정한 Shadow 표본·시장 국면·net 성과·MDD 기준 통과` | 게이트 | 계약은 risk/plan.md §승격 판정으로 고정됨 |
| 91 | PHASES.md:162 | `- [ ] 장기 무인운영·복구·알림·reconcile 기준 통과` | 게이트 | SH-7.3 안정성 지표 6 미완 |
| 92 | PHASES.md:163 | `- [ ] live-dry-run parity 기준 통과` | 게이트 | 열림 |
| 93 | PHASES.md:164 | `- [ ] 최소 시드·종목당 한도·일손실·DD·동시 포지션 제한 확정` | owner결정/게이트 | 열림 |
| 94 | PHASES.md:165 | `- [ ] 대표님 명시 승인` | owner결정 | 열림 |
| 95 | aibrain/state/STATUS.md:11 | `**잔여(개장 후 슬라이스, PLAN 등재)**: S3-B 정책 계보 지문 부팅 1회 vs 장중 하한 변경 · S3-C fixed 모드 재판독 경로 · S3-A typed verdict · match-set 인테이크 파일 동결 어휘(417/427, safety 동반) · US perf reader 팔 파티션 실원장 대조 · 이벤트 창 코호트 데스크 카드 · KR 보유/why-not 참여율 표시(저널↔표면 조인) · `stock_analysis_worker.log.1` 3.99GB 삭제 여부(owner).` | 잔여위험/owner결정 | 로그 3.99GB 는 owner 승인으로 삭제 완료 — PLAN:2150 |
| 96 | aibrain/state/STATUS.md:10 | `**월요일 lead 확인**: 06:30 premarket 스캔 → `kr_liquidity_floor.json` 실값·`liquidity_floor_applied` · 첫 진입 `entry_meta.liquidity` · 사다리 `capped_by` · 첫 INTRADAY 후 헤더 건강 · `invalidation_tokens_empty` 빈도 · 15:55 세션 감사 FAIL 항목 · 정책 계보 새 지문 · 워커 텔레그램 sink 실발송. 화 22:30 US → 수 05:2x `US_2026-09-08.json`(us_plan_registration·us_runner_regular_exposure·FILL_GATE 행·US event_window 스탬프).` | 게이트(실측 대기) | 하한 실값 28.07억 확인(PLAN:2150). 나머지 실측 항목 미확인 |
| 97 | aibrain/state/STATUS.md:9 | `**owner 알림**: C-D 코더 테스트가 실 텔레그램 자격증명으로 알림기를 조립해 요청 문구(MDC 재수집·AAII 약관) 최대 4건이 대표님 텔레그램에 갔을 수 있음(배달 미확인·토큰 노출 0) → 조립을 main 전용으로 이관해 재발 구조적 차단.` | owner결정(고지) | 구조적 차단 완료 보고 |
| 98 | aibrain/state/STATUS.md:23(과거 블록) | `**owner 결정 항목(남은 것)**: 참여율 상한 클램프 비대칭(뜨거운 장에서 50억보다 엄해지지 않음 — 대칭 원하면 clamp_high 제거) · MSCI 발효일 규칙(RULE_PRIOR) 실일자 1건 확인 · `ENTERED` 2건도 expired_lineage 로 내린 분류.` | owner결정 | lead 결정으로 ① 유지 ② MSCI 공표 표로 교체 ③ 유지 — PLAN:2148 |
| 99 | aibrain/state/STATUS.md:33·42(과거 블록) | `**owner 결정 항목**: mods.go.kr KOGL 유형 · BEA GDP/PCE 이벤트 게이트 편입 · SPDR/AAII 약관 · US 섹터 소속 잣대 · Yahoo/BEA robots 노출 등급 · CORE 자본 정책 · discord 표면 상시 가동 · 루트 구 shared kill_switch 잔재 삭제 · W13 명세 기본값 뒤집을지` | owner결정 | 9건 전부 lead 결정으로 종결 기록 — PLAN:2145 ①~⑨ |
| 100 | aibrain/state/STATUS.md:32(과거 블록) | `**잔여(등재)**: 방향 등급 카드 2자리 표시 중복 · 계좌 UNKNOWN 버킷 실계좌 발생 미확인 · 종목분석 입구 폴링 재렌더 깜빡임 · W2-8 토큰축 소유(83/427) safety 슬라이스 · W12-A 텔레그램 sink(토큰 스코프)` | 잔여위험 | W2-8 83/427→0 종결(C-E 4b04ae74) · 등급 카드 한 자리 수리(C-C aa95a566) — PLAN:2149 |
| 101 | aibrain/state/STATUS.md:22(과거 블록) | `**잔여(등재 PLAN)**: 비교 팔 RPRX LOST_TO_CRASH 판독 분류·US 북 저널 리플레이 도구·R3 pinned_analysis 동결·warnings 94건 데스크 미노출·participation 스탬프 원장 미영속·정책 계보에 적용 하한 미편입·이벤트 창 측정 소비자·US 대칭·루트 shared/ 테스트 누출 생산자 미특정·3.8GB 워커 로그 회전·`broker_report_intake` tmp→replace fsync` | 잔여위험 | C-A~C-D 로 대부분 종결 — PLAN:2149. shared/ 누출 생산자 = 현 트리 미재현(미특정 잔존) |
| 102 | aibrain/state/backlog/AB-0002.md | `KR 미시구조·수급 신호 후보` (status: backlog · P2) — "Phase 1의 SH-2·SH-5 범위에서 현재 데이터 가용성과 런타임 소비 경로를 먼저 확인한다. … 비용 차감 forward edge가 확인되기 전에는 주문 판단 가중을 부여하지 않는다." | backlog | S12-c(수급 연속 강도·공매도 체결 비중, 가중 0)로 일부 진행 — PLAN:2515-2520 |
| 103 | aibrain/state/backlog/AB-0003.md | `청산·리스크 거버너 완성` (status: backlog · P1 · approval_required: true) — "Phase 1 SH-4에 귀속한다. 청산·리스크 규칙은 섀도우 주문 수명주기와 상태 복구까지 실제 런타임에서 소비되는지 검증해야 한다." | backlog | SH-4 큐가 소유(#33~#43) |
| 104 | aibrain/state/backlog/AB-0004.md | `DART·ECOS 외부 데이터 후보` (status: backlog · P2 · approval_required: true) — "Phase 1 SH-1의 범위 확정 후 SH-2 데이터 계약으로 편입할지 결정한다. API 키나 외부 호출을 먼저 추가하지 않는다." | backlog | DART 17/85 op·ECOS 9지표 실배선(PLAN:404-413·308-312) — backlog 상태 표기와 **불일치** |
| 105 | aibrain/state/backlog/AB-0005.md | `Discord 운영·분석 표면` (status: deferred · P3) — "Discord는 제품 로드맵 Phase 5다. Phase 1~4가 끝나기 전에는 자동 선택하거나 구현하지 않는다." | deferred | discord 표면은 무키로 상시 가동 중(lead 결정 ⑦) — PLAN:2145 |
| 106 | aibrain/state/backlog/AB-0006.md | `aibrain forward-evidence 강제 고도화` (status: deferred · P2 · approval_required: true) — "추가 학습 증거 강제는 Phase 1 측정 계약이 확정된 뒤 별도 설계한다. 자율 루프는 `aibrain/engine/*`를 수정하지 않는다." | deferred | 열림 |
| 107 | aibrain/state/backlog/AB-0007.md | `Discord 채널 환경 구성` (status: deferred · P3 · depends_on AB-0005) — "Discord는 Phase 5다. 대표님이 해당 단계를 승인하기 전에는 채널 ID·토큰을 이관하거나 활성화하지 않는다." | deferred | 열림 |
| 108 | HANDOFF-sb4-audit-freeze.md:11-13 | `1. **검수 대상 고정**: 미커밋 135엔트리(+11,511줄, 미추적 프로덕션 코드 6개 포함). 편한 시점에 커밋해 주시면 그 커밋을 SB-4 기준으로 고정합니다.` | 미이행요청 | 2026-09-02 요청. 이후 커밋 다수 진행 — 고정 여부 미확인 |
| 109 | HANDOFF-sb4-audit-freeze.md:14-17 | `2. **README 문구 3건 정정** (flow_V2/infra/README.md:89 계열): ①"order client import 없음"(참)과 "order-path import 없음"(거짓) 분리 ②shadow는 KIS read-only 키 보유 명시 ③runner.py:988 지연 import로 정적 도달성 존재 명시.` | 미이행요청 | **이행 확인** — flow_V2/infra/README.md:89 에 3건 전부 반영됨 |
| 110 | HANDOFF-sb4-audit-freeze.md:18-19 | `3. **improvement_loop.py:904 도움말의 죽은 경로** `shared/improvement/` → `data/learning/improvement` 정정` | 미이행요청 | 미확인 |
| 111 | HANDOFF-sb4-audit-freeze.md:20-22 | `4. **kill 파일 경로 split-brain 봉쇄**: DATA_STATE_DIR(러너)·DASHBOARD_STATE_DIR(대시보드) 둘 다 미설정+cwd 상대라 cwd 다르면 서로 다른 kill 파일을 봅니다. env/trade.env에 절대경로 명시 또는 KILL_SWITCH_PATH 고정 권고` | 미이행요청/owner결정 | PLAN:2090 에서 "실 kill = `data/state/kill_switch.json`, DATA_STATE_DIR 절대경로 실측" 언급 — 고정 여부 미확인 |
| 112 | HANDOFF-sb4-audit-freeze.md:36-38 | `1. [MAJOR] historical_replay.py:304-379 — replay 산출이 라이브와 같은 파일명으로 data/observe/candidates 에 덮어쓸 수 있음(가드 부재 — 형제 scan_orchestration.py:568 엔 있음). 동일 leak guard 이식.` | 잔여위험 | 미확인 |
| 113 | HANDOFF-sb4-audit-freeze.md:39-41 | `2. [MAJOR] manage_resim_replay.py:248-254 — 코호트 0건이 mean_net_r=0.0 등 실수 지표로 위장돼 COMPLETED 영수증 + 대시보드 노출. n==0 이면 통계 None + status NO_EVIDENCE 로.` | 잔여위험 | 미확인 |
| 114 | HANDOFF-sb4-audit-freeze.md:42-44 | `3. [MAJOR] historical_replay.py 독스트링 "LIVE scanner funnel" — 실제는 provider 25종 미주입 축소 펀넬. 라벨 정직화 + improvement 승격 기록에 "축소 펀넬" 스탬프.` | 잔여위험 | HANDOFF-sb6:44-45 가 같은 낙인 승계 요구 |
| 115 | HANDOFF-sb4-audit-freeze.md:45-46 | `4. [MAJOR] /api/shadow 소비자 0 (dashboard/app.py:1157) — shadow 측정 표면 영구 미렌더. desk.html 실렌더 또는 라우트 제거 + atlas.html:270 배선도 정정.` | 잔여위험 | 미확인 |
| 116 | HANDOFF-sb4-audit-freeze.md:48-49 | `배선 후 무방(티켓): reader unreadable↔offline 축약 · created_at_utc 에 KST 오프셋 · shared/improvement 죽은 경로 3곳 · broker qty 0 날조(KIS 실응답 확정 후) · _pfFetch r.ok 미검사.` | 잔여위험 | 미확인(5건) |
| 117 | HANDOFF-sb4-audit-freeze.md:24-25 | `참고 실측: data/state/entry_pause.json 이 active=true(2026-08-09 운영자 OFF)로 남아 있습니다 — shadow 재점화 시 이걸 판정하지 않으면 "배선했는데 진입 0"으로 오판됩니다.` | 잔여위험 | `--boot` 가 토글 ON(active=False)일 때만 러너 기동 — PLAN:2150 |
| 118 | HANDOFF-sb6-full-chain-replay.md:1-65 | `HANDOFF SB-6 — 전 체인 리플레이(진짜 전략 백테스트) 설계 인계` · owner 승인 완료("ㄱㄱ" 2026-09-04) · 상태 = SB-5 MAJOR 4건 마무리 후 착수 · 산출 = `full_chain_trades.json` + `full_chain_summary.json` · 제약 = 재구현 금지·look-ahead 금지·trade-inert·마크 해상도 5m 근사 명시 · 회신 = 이 파일에 `## 회신` 절 추가 | 미이행요청/owner승인완료 | 회신 절 부재 = **미착수**. PLAN 에 SB-6 SH-ID 등재 여부 미확인 |
| 119 | 건의사항.md:31 | `- 발주 TR_ID 구세대 의심(TTTC0802U vs 현행 TTTC0012U) — **라이브 점화 前 필수 확인**(PLAN 등재).` | 미이행요청/게이트 | SYSTEM_CHECKLIST:204 와 중복 등재 |
| 120 | 건의사항.md:32 | `- 주/시세 앱키 분리(신규 실전 앱키) — 월요일 owner 작업 예정이었음.` | 미이행요청/owner결정 | quote-split 예외는 security.md 에 명문화(P2-6). 신규 앱키 발급 여부 미확인 |
| 121 | flow_V2/PLAN.md:2202 | `- [~] **W7 CORE 슬리브 US 체결 장부(coder, owner 승인)** — us_core_screen 발굴층 → CORE 편입·체결·정산 장부(KR core_book 대응).` (진행 표기) | 진행중 | W7 완료(e7358ba3) — PLAN:2007-2012. 잔여 = 실가동 표본 0·동일 발행사 이중 클래스·데스크 CORE 필드 |
| 122 | flow_V2/PLAN.md:2203-2204 | `- [~] **W8 잔여 위험 해소(coder)** — PREMARKET 슬롯 expiry 0900·플랜 연속 실패 alert·env 노브·US 시트 `_MAX_ROWS`·데스크 US 태그/등급·tag_edge 카드(W5 와 조율).` | 진행중 | W8 완료(fd7bafa2·cd41c7a2) — PLAN:1909. `/api/tag_edge` 데스크 카드는 미배선 — PLAN:2514 |
| 123 | flow_V2/PLAN.md:2254-2260 | `- [~] **S2 관측 배선(수리 효과를 볼 눈)** — ① 완료 · ②~⑤ 진행: ②US `approval_gaps`/`scenario_gaps` 러너 stdout+surface 출력 ③비교장부 손익·포지션 노출 ④`analysis_job_submit_failed` 예외 사유 보존 ⑤`candidate_file_expired` 과거일 노이즈 제거` | 진행중 | ②~⑤ 열림 |
| 124 | flow_V2/PLAN.md:2359-2424 | `- [~] **S10 실가동 실측 환류** — S10-a/b/c/d 완료. 잔여 = ①`nominate_candidate.py:202` 면제 적용 완료 ②salt 원천 보류(blast radius by_id 8,843) · runner `_PremarketPlanPublisher` 연속 실패 통지 · surface snapshot 다이어트(S13)` | 진행중 | S13 S-1/S-2/S-3 완료(171.6→22.0MB) — PLAN:2486-2505 |
| 125 | flow_V2/PLAN.md:2425-2439 | `- [~] **S11 US 스캔 다양화·역행 리더 이식** — U-A/U-B/U-C/U-D·S11-f/S11-g 완료. 미확인 = U-A 효과 크기(분봉 재수신 후)·US 역행 강도 발화 분포·`min_symbols/min_down_days` US 적정성` | 진행중 | 열림 |
| 126 | flow_V2/PLAN.md:2440-2457 | `- [~] **S12 데이터 소스 결정 경로 배선** — S12-a/a2/b/c/e 완료. 후순위 = 거시 국면 DAY_LEVEL 계약·13F/Form4 US 가중 0 family·FINRA/FTD·뉴스 스탠스 필드·KR 승인 시트 supply/short/governance 축. 가중 부여는 전부 forward 유의 후` | 진행중 | 열림 |
| 127 | flow_V2/PLAN.md:2564-2580 | `- [~] **S7 owner 신규 요구(정밀 봇)** — A1~A7·D1/D3/D4·S7(b) 완료. 대기 = D5(LLM overlay 기본 OFF·owner 승인 시만)·narrative_coverage 분자·등급/영수증 표면 투영·정산기·COUNTER_TREND signal_unit_registry 등록. **owner 결정 항목** = DAY:SWING 1:2 prior · KR/US 자본 분할(통합 NAV 선결) · 월 적립 원장 사건 · 슬리브 예산의 사이징 바인딩` | 진행중/owner결정 | owner 결정 4건 열림 |
| 128 | flow_V2/PLAN.md:2593-2616 | `- [~] **S8 KRX 완전 제거** — a~e 완료. **미해결(등재)**: ①섹터 RS 수치축 이관(항상 omit) ②공매도 잔고 대체 소스 부재 실측 확인 상태 ③`data/state/krx_auth_lockout.json` 실 파일 잔존(코드 소비자 0 — 삭제는 owner 소관)` | 진행중/owner결정 | ② 는 W11-C 인박스 수집으로 해소(PLAN:2092-2101). ①③ 열림 |
| 129 | flow_V2/PLAN.md:1343-1365 | `- [~] **DK-1 데스크 단독 데이터 플레인** — 수리 완료 다수. 잔여 = 요청 직후 1회 즉시 드레인(선택 개선)·실 job 렌더 실측(서버 재기동+실가동)` | 진행중 | 열림 |
| 130 | flow_V2/PLAN.md:1366-1385 | `- [~] **DK-2 봉 정합·깊이** — ①~⑤ 완료. 잔여 = 실가동 심도 도달 확인(동일 종목 6회 분석)·US 분봉(일자지정 해외 TR 명세 미확정·별건)·`--apply` 상시 실행 편입은 owner 판단` | 진행중/owner결정 | 열림 |
| 131 | flow_V2/PLAN.md:1386-1404 | `- [~] **DK-3 공시·LLM 최적화** — ①~④ 완료. 잔여 = 실 Ollama 가동 검증(스키마 통과율·대형 원문 `prompt_eval_count` 실측)·데스크 화면 노출(DK-4)·헤드룸 타이트 배치의 PromptBudgetExceeded 빈도·US 배치 수 증가 실측` | 진행중 | LLM 계획 실패 3·4차 근본 수리 진행(PLAN:2153,2155) |
| 132 | flow_V2/PLAN.md:1433-1453 | `- [~] **DK-5 포트폴리오 구성 축** — ①②ⓐ 완료 · ⓑ 토스 lane 합산 보류 판정(owner 확인 항목·규모 확대 시 재검토) · ⓒ실 LLM 응답 실측(잔여) · ⓓallocator 사이징 캡은 자동매매 트랙 재개 시 forward 측정과 함께. 전제 = 벌크 백필 복원(381/415 세션)` | 진행중/owner결정 | 열림 |
| 133 | flow_V2/PLAN.md:1463-1486 | `- [~] **DK-7 휴장일 세션 오인 클래스** — 핵심·잔여 인스턴스 수리 완료. 미수리 각인 = toss_position_poller 주말 판정 · `sessionChip` 상단 칩 무표시 · inert 판정 3곳 제외` | 진행중 | 열림 |
| 134 | flow_V2/PLAN.md:1488-1576 | `- [~] **DK-8 외부 컨텍스트 신호층** — 배선 완주·실가동 실측 완료. 남은 잔여 = ①스코어카드 표본 지평 5세션 뒤부터(n=0)+어댑터 상수 6종 미측정 prior ②open_gap_forecast 모델·야간 피처 스냅샷 생산자 부재(선택지 ⓐⓑⓒ) ③shadow deny 원장 스탬프 미탑재 ④macro actual/reactions 생산자 ⑤us_shadow_book 무배선 ⑥실가동 실측 + safety 채택 잔여 3건(⑦측정 해석 주의 ⑧order 사다리 진입 스탬프 누락 S3-1 ⑨번들 문서 2-writer TOCTOU S3-3)` | 진행중/잔여위험 | ⑥ 실측 완료(PLAN:1555-1565). ④ = U7-e 로 BLS actual 해소(us_flow/plan.md:217-219) |
| 135 | flow_V2/PLAN.md:1630-1647 | `- [~] **DK-11 미장 완성 캠페인 포인터** — 상세·소유 = `us_flow/plan.md` §U7. 실가동 실측 = 다음 US 스캔 슬롯·다음 워커 데일리·러너 기동 시 3단` | 진행중 | U7-a~n 전부 `[x]`(us_flow/plan.md:193-265) |
| 136 | flow_V2/PLAN.md:1649-1726 | `- [~] **DK-12 거시 발표 해석 완결** — 잔여 전건 종결 보고 + `**남은 잔여**: 공급자 승인 범위 안에서 현재 서버 IP의 HTTP 451 해제 또는 공급자가 제공한 exact market identity 명세를 확보한 뒤 레지스트리를 등록하고, owner가 두 env 게이트를 명시적으로 여는 운영 절차.` | 진행중/owner결정 | Polymarket 레지스트리 의도적 0건 |
| 137 | flow_V2/PLAN.md:1672-1727 | `- [~] **DK-13 마감 후 시세 정직화 + 브리핑 밀도 재설계** — ①②③ 완료·후속 종결 ⓑⓒⓓ 완료` | 진행중 | 잔여 명시 없음(체크박스만 `[~]`) |
| 138 | flow_V2/PLAN.md:1728-1782 | `- [~] **DK-14 인물·기관 레이더 원문 실독** — **잔여(정직)**: ⓓ연준 외 발신자 추가 등록 시 category 별 axis plan 확장(현 레지스트리는 Federal Reserve 1개뿐) ⓔ반응 관측치는 표시·판정 전용(family score·진입 무배선 유지)` | 진행중 | 열림 |
| 139 | flow_V2/PLAN.md:1802-1813 | `- [~] **DK-16 이벤트 게이트 완화 — 리스크 사이징 다이얼** — 잔여 = 다음 지표일 실가동 실측(축소 등록 실물)과 event-window 진입의 forward 성과 비교(다이얼 값 조정은 측정 후)` | 진행중 | 열림 |
| 140 | flow_V2/PLAN.md:1814-1843 | `- [~] **DK-17 국면(레짐) 포트폴리오 플랜** — 1차 완료·ⓑ 수리. **잔여** = ⓐ판정 정산기(+5/+21 세션 방향 적중) ⓒUS 축(SPY 레짐)·플레이북 배치 forward 성과 측정은 표본 축적 후` | 진행중 | 열림 |
| 141 | flow_V2/PLAN.md:1880-1881 | `- [~] **W2 스캔별 시나리오 알고리즘 감사·재설계(researcher→coder)** — KR `scenario_template`/US `us_scenario` 의 구간·사다리·스톱·목표·무효화·time-stop 을 검색식/셋업별로 설계 감사(멀티TF 구조 기반), 관습해(단일 ATR 배수) 기각 근거` | 진행중 | W2-1~W2-8 전부 `[x]`. 부모만 `[~]` |

**총 열린 항목 = 141건**
- flow_V2/PLAN.md `- [ ]` = **61건**(legend 2줄 제외 · 취소선 1건 #34 포함). 원 예상치 59와 차이 = legend 2줄을 뺀 실제 항목 수.
- flow_V2/PLAN.md `- [~]`(진행/실측 대기) 중 잔여가 명시된 것 = **21건**(#121~#141).
- flow_V2/entry/plan.md 2 · us_flow/observe/plan.md 4 · SYSTEM_CHECKLIST 4+1 · PHASES.md 22 · STATUS.md 7 · backlog 6 · HANDOFF 11 · 건의사항 2.

## 훑은 파일 목록 (전량 통독 = ●, 부분/grep = ○)

| 파일 | 범위 |
|---|---|
| ● flow_V2/PLAN.md | 1–3520 전량 |
| ● flow_V2/FLOW_MAP.md | 1–228 |
| ● flow_V2/SYSTEM_CHECKLIST.md | 1–259 |
| ● flow_V2/strategy/plan.md | 1–471 |
| ● flow_V2/strategy/README.md | 1–704 |
| ● flow_V2/entry/plan.md | 1–353 |
| ● flow_V2/entry/README.md | 1–177 |
| ● flow_V2/risk/plan.md | 1–151 |
| ● flow_V2/risk/README.md | 1–145 |
| ● flow_V2/manage/plan.md | 1–37 |
| ● flow_V2/manage/README.md | 1–138 |
| ● flow_V2/execute/plan.md | 1–41 |
| ● flow_V2/execute/README.md | 1–158 |
| ● flow_V2/learn/plan.md | 1–78 |
| ● flow_V2/learn/README.md | 1–223 |
| ● flow_V2/observe/plan.md | 1–49 |
| ● flow_V2/observe/README.md | 1–283 |
| ● flow_V2/infra/plan.md | 1–148 |
| ● flow_V2/infra/README.md | 1–269 |
| ● flow_V2/levels/plan.md | 1–31 |
| ● flow_V2/shared/plan.md | 1–34 |
| ○ flow_V2/surface/plan.md | 1–40 통독 · 41–157(W13 데스크 UI 명세) 미통독 |
| ○ flow_V2/levels/README.md · shared/README.md · surface/README.md | 잔여·미해결 절 grep |
| ● us_flow/plan.md | 1–556 |
| ○ us_flow/observe/plan.md | 1–120 · 500–680 통독, 121–499(U3 스캐너 계약) 미통독 |
| ○ us_flow/README.md · entry/plan.md · execute/plan.md · shared/plan.md | 잔여·owner grep |
| ● PHASES.md | 1–179 |
| ● AGENTS.md | 1–74 |
| ● 건의사항.md | 1–69 |
| ● HANDOFF-sb4-audit-freeze.md | 1–50 |
| ● HANDOFF-sb6-full-chain-replay.md | 1–65 |
| ○ aibrain/state/STATUS.md | 잔여·owner 결정 줄 grep(6–42) + CLAUDE.md 자동생성 블록 전량 |
| ● aibrain/state/backlog/AB-0001~0009 | 9파일 전량 |
| ○ 코드 대조 | trade/observe/providers/krx_universe.py · trade/observe/gates/cheap_scout_runner.py · trade/risk/risk_engine.py · trade/shared/quant/risk_sizer.py · trade/manage/models.py · trade/shared/quant/cost_model.py · trade/shared/quant/us_cost_model.py · trade/infra/runner.py(_SCAN_SLOTS) · scripts/ops/stock_analysis_worker.py(슬롯) · us_trade/infra/us_shadow_runner.py(env 기본값) |

## 미통독 고지 (lead 판단 필요)

1. `flow_V2/surface/plan.md:41-157` = W13 데스크 개발명세서 — 매매 파이프라인이 아니라 화면 IA/탭 명세라 본 조사 범위에서 제외했다. 문서 재작성 시 **화면 명세 승계가 필요하면 이 절을 별도로 훑어야 한다**.
2. `us_flow/observe/plan.md:121-499` = U3 스캐너 v1 구현 계약(유니버스 빌더·게이트·pagination 상세) — 열린 체크박스 0건이라 제외했으나 US 스캔 설계 사실이 여기 집중돼 있다.
3. `docs/phases_archive.md`·`docs/phases_detail.md` = 역사 자료(CLAUDE.md 지정). 열린 항목 확인을 하지 않았다 — **미확인**.
4. `flow_V2/levels/README.md`·`shared/README.md`·`surface/README.md` 본문 미통독(잔여 절만 grep). levels §4·surface §5 에 제품 단계 귀속 잔여가 있다.
