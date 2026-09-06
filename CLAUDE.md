# STOCKBOT V3 — Claude 프로젝트 지침

> 마지막 재기준: 2026-07-19. 코드·문서의 현재 경로를 직접 확인한 뒤 작업한다.

## 0. 기본 규율

공통 에이전트 계약은 `AGENTS.md`가 우선하며, 이 파일은 Claude 전용 세부 규칙을 추가한다.

- 호칭은 **대표님**으로 통일한다.
- 대표님 의견도 자동 동의하지 않고 코드·런타임·테스트 근거로 판단한다.
- 경로·식별자·구현 여부를 추정하지 않는다. `rg`와 실제 파일을 확인한다.
- 오류는 발생 환경과 호출 흐름을 추적해 근본 원인을 해결한다.
- 기존 dirty worktree와 다른 작업자의 변경을 보존한다.
- 실주문, prod 점화, env/비밀 수정, kill 해제, launchd 활성화는 대표님 명시 승인 없이는 수행하지 않는다.

상세 규칙:

- 원칙: `.claude/rules/principles.md`
- 아키텍처: `.claude/rules/architecture.md`
- 작업 흐름: `.claude/rules/workflow.md`
- 보안·실거래: `.claude/rules/security.md`
- 검수: `.claude/rules/internal_review.md`
- 서브에이전트: `.claude/agents/README.md`

## 1. 현행 문서 권위

```text
PHASES.md
  제품 전체 순서와 Phase 승격 조건

└─ flow_V2/PLAN.md
   현재 Phase 1 Shadow 실행 큐

   └─ flow_V2/<layer>/plan.md      조사·내부 실사 근거와 세부 작업계약
   └─ flow_V2/<layer>/README.md    구현 사실
```

- 현재 실행 커서: `aibrain/state/STATUS.md`
- 끝→끝 지도: `flow_V2/FLOW_MAP.md`
- 완전성 판정: `flow_V2/SYSTEM_CHECKLIST.md`
- 완료·폐기 기록: `docs/phases_archive.md`와 git 이력
- 미장: `us_flow/plan.md`의 별도 보류 트랙
- `docs/phases_detail.md`, 구 skeleton/audit/refactor 문서는 역사 자료다.
- `docs/module_map.md`는 구 경로가 혼재한 역사 카탈로그다. 현재 존재 여부는 실제 파일로 확인한다.

## 2. 현재 단계

> 아래 블록은 `aibrain/state/STATUS.md`에서 자동 생성된다. 직접 편집하지 않는다.

<!-- AIBRAIN-CURSOR:BEGIN -->
<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->

현재: **[2026-09-07 03:35 KST — owner "남은 위험 전부 해결" 집행 종결: 잔여 5팀 + safety 2차 + lead 수리 → 6차 재기동 완료(HEAD 3490c5cf 계열) · 월 06:30 KST premarket 실가동 대기]**
전수 게이트(49f1dae4): a–k(1건 red = 정산 데몬 슬롯 등록부 → 4af1af04 종결) · l–z+integration exit 0. 이후 커밋(af667b2b·38ee08ff 데스크 낱말, 3490c5cf safety 2차 수리)은 영향 테스트 exit 0. 러너 31904·대시보드 41004·워커 41348·discord 14868 — diagnosis OK·stale 0·스냅샷 18:31Z fresh·BROKEN 0(낡음 = `sector_rs` 주말).
**닫은 위험(전부, 상세 PLAN)**: 유동성/참여율 6건(발화 하한 재판독·ADV 공식 거래대금·스탬프 원장 영속·정책 계보·bypass 파생·잣대 라벨) · US(북 저널 리플레이 도구·비교 팔 RPRX LOST_TO_CRASH 명시 분류·체결 게이트 거절 원장·이벤트 창 US) · 데스크(계보 warning/expired 노출·등급 카드 한 자리·폴링 깜빡임·참여율 문장·계좌 미상 행·신선도 낱말) · 측정/인프라(이벤트 창 코호트 비교기·pinned_analysis 동결·루트 오염 트립와이어·워커 로그 회전 3.99GB→.log.1·owner 요청 텔레그램 sink) · W2-8 토큰 축 83/427→0 · MSCI 발효일 = MSCI 공표 표(규칙 폐기) · PDF 업로드 fsync · safety 2차 S2 3건(bypass 50억 바닥·일봉 negative cache·--apply 백업/러너 생존 거부).
**owner 알림**: C-D 코더 테스트가 실 텔레그램 자격증명으로 알림기를 조립해 요청 문구(MDC 재수집·AAII 약관) 최대 4건이 대표님 텔레그램에 갔을 수 있음(배달 미확인·토큰 노출 0) → 조립을 main 전용으로 이관해 재발 구조적 차단.
**월요일 lead 확인**: 06:30 premarket 스캔 → `data/state/kr_liquidity_floor.json` 실값(예상 ~28억)·`liquidity_floor_applied` · 09:00 이후 첫 진입의 `entry_meta.liquidity`(participation_pct·adv_basis)·사다리 `capped_by` · 첫 INTRADAY 스캔 후 헤더 건강(두 구획 LIVE 유지 예측) · `invalidation_tokens_empty` 로그 빈도 · 15:55 KST 세션 감사 `KR_2026-09-07.json` FAIL 항목 · 정책 계보 `active_policy_lineage.json` 새 지문(의도) · 워커 텔레그램 sink 실발송(첫 신규 요청 시). 화 22:30 US → 수 05:2x `US_2026-09-08.json`(`us_plan_registration`·`us_runner_regular_exposure`·FILL_GATE 행·US event_window 스탬프).
**잔여(개장 후 슬라이스, PLAN 등재)**: S3-B 정책 계보 지문 부팅 1회 vs 장중 하한 변경 · S3-C fixed 모드 재판독 경로 · S3-A typed verdict · match-set 인테이크 파일 동결 어휘(417/427, safety 동반) · US perf reader 팔 파티션 실원장 대조 · 이벤트 창 코호트 데스크 카드 · KR 보유/why-not 참여율 표시(저널↔표면 조인) · `stock_analysis_worker.log.1` 3.99GB 삭제 여부(owner).

## 과거 누적 상태

현재: **[2026-09-07 02:00 KST — owner 전부승인 위임(9/6 23:2x) 집행: 정전 실사고 복구 + 수익 지렛대 4팀 + safety 수리 — 5차 재기동 완료(HEAD 기준)·월 06:30 KST premarket 실가동 대기]**
전수 unit+integration **2분할 게이트 exit 0 ×2**(HEAD 3b74761d; 이후 f6b6d71f 는 데스크 배지 문구·영향 테스트 exit 0). 커밋 = 20503f85(fsync)·ba7d71e9(결정 9건)·05969ff5(L2)·de97a25c(L3)·41c79268(L4)·17928f28(L1)·3b74761d(L1-fix)·docs.
**실사고(2026-09-06 20:28:03 KST 정전성 재부팅)**: 프로세스 5종 전멸 + `write_json` 이 fsync 없이 rename → 20:27 에 쓰인 JSON 8개 전량 0x00(surface 스냅샷 2·heartbeat·quote_poll·owner_requests·**US shadow book 3**). 수리 = fsync→replace 락(20503f85). US 북 3개 빈 v2 복원(main 손실 0 — 크래시 직전 open 0·pending 0·$0; 비교 팔 2개의 RPRX 잔여 레그 유실 = 영수증 `data/us/state/us_shadow_book.incident-20260906.json`, 저널에 TRADE_CLOSED 영구 부재 → 판독기 LOST_TO_CRASH 분류 잔여). 나머지 5개는 재기동으로 자가 복구 확인. owner 가 00:41 KST 데스크 토글로 러너를 먼저 올렸고(구 트리) lead 가 01:53 HEAD 로 재기동.
**owner 위임 → lead 결정 9건(ba7d71e9)**: 소스 플래그 3종 ON 유지·BEA 게이트 ON·US 섹터 NASDAQ SSOT·CORE 배분 현행(15/30/35/20)·discord 상시·W13 기본값 유지·kill_switch 루트 잔재 = 실물 부재로 소멸·계획 사이징 미배선 등재는 이미 배선됨(대조 종결).
**수익 지렛대 4팀**: L1 SH-2.7 유동성 하한 월별 재교정(20세션 공식 거래대금 분위 anchor 0.6513·클램프[10억,50억] 넓히기만·소비자 3곳 동일값 — 8월 50억→28.1억 = 통과 +22%, 1~5월 구 동작 동일; **X-1 발화 게이트도 −44% 동반 완화**) + 참여율 상한 1% ADV(휴면 primitive 배선; safety S2 = 사다리 경로 우회 → 3b74761d 로 tranche_plan 레그 비례 축소·order/shadow 파리티·shadow 무진입 사유 승계) · L2 identity 드리프트 근본(candidate_id 매 스캔 재발급·분석 1파일 덮어쓰기 = 정상 시간 공존인데 health 가 시나리오 링크만 error) → warning 이식·종결∧만료 `expired_lineage` → 실물 두 구획 BROKEN→LIVE(헤더 잔여 DEGRADED 원인 = `sector_rs` STALE 뿐, 배지 '일부 낡음') · L3 실가동 세션 자동 감사(KR 9·US 6 → 워커 15:40 KST/16:10 ET → `/api/live_session_audit` → 시스템 화면 ③ 카드, 실브라우저 확인) · L4 이벤트 창 태그 14종(DAY_LEVEL·would_block 기록만·행동 변화 0 락).
**5차 재기동(01:53~02:00 KST)**: 러너 40808(3b74761d)·대시보드 35780·워커 39016·토스 폴러·discord 40860 — diagnosis OK·stale 0·스냅샷 fresh·`kr_liquidity_floor.json` 은 첫 라이브 스캔(06:30)이 생성.
**월요일 확인(lead)**: 06:30 premarket_early 스캔 → `liquidity_floor_applied`·하한 실값 · 09:00 개장 후 사다리 `capped_by=participation` 첫 실물 · 첫 INTRADAY 스캔 후 section_health 재판독(L2 예측: 두 구획 LIVE 유지) · 15:55 KST `data/observe/live_session_audit/KR_2026-09-07.json` 생성·FAIL 항목 · `entry_meta.event_window` 실물(9/10 목 동시만기 첫 KR_QUAD_WITCHING). 화 22:30 US 정규장 → 수 05:2x `US_2026-09-08.json`(`us_plan_registration`·`us_runner_regular_exposure`).
**잔여(등재 PLAN)**: 비교 팔 RPRX LOST_TO_CRASH 판독 분류·US 북 저널 리플레이 도구·R3 pinned_analysis 동결·warnings 94건 데스크 미노출·participation 스탬프 원장 미영속·정책 계보에 적용 하한 미편입·이벤트 창 측정 소비자(창 안/밖 net R)·US 대칭·루트 shared/ 테스트 누출 생산자 미특정·3.8GB 워커 로그 회전·`broker_report_intake` tmp→replace fsync.
**owner 결정 항목(남은 것)**: 참여율 상한 클램프 비대칭(뜨거운 장에서 50억보다 엄해지지 않음 — 대칭 원하면 clamp_high 제거) · MSCI 발효일 규칙(RULE_PRIOR) 실일자 1건 확인 · `ENTERED` 2건도 expired_lineage 로 내린 분류.


현재: **[2026-09-06 15:10 KST — DK-19 캠페인 + W13 데스크 재정립 종결(owner 06:2x 지시 → 명세→C1/S1/C2/S2/C3 6커밋) — 4차 재기동 완료·월요일 실가동 실측 대기]**
전수 unit+integration **2분할 게이트 통과**(HEAD d6316ec3 기준: a–k 실패 0 · l–z+integration pytest exit 0 재실행; 그 전 1회차에서 owner 요청 배지 링크 락 1건 red → C3 이관 반영으로 종결 d6316ec3). 이후 258d97b8 은 문구·표시 수리(영향 테스트 exit 0).
**W13 데스크 재정립(owner 원문: 한 페이지 KR/US 탭·자동매매에 어울리는 화면·개발명세서·모바일 사이드바 하단·빈공간 정리·30년차 트레이더 관점)**: 명세 = `flow_V2/surface/plan.md` §W13 + owner 아티팩트 → C1 셸(11→8화면·<820px 하단 탭바·`marketTabs`) · S1 서버(`?sections=` 분할·`/api/auto` 8블록·ops 캐시·계좌 `by_market`) · C2 자동매매 8블록·`us` 화면 폐기→브리핑/포트폴리오 US 탭·시장 후보 서브탭·섹션 폴링(자동매매 14.3MB→413KB→메타 4KB) · S2 `market_sentiment.v1`(AAII+SPY put/call, 생산자 실존·소비자 0 이던 갭) · C3 포트폴리오 3탭·계좌 시장별·시스템(요청사항 최상단)·지도 서브탭 3·운영 문구 사용자 문장화. 실브라우저 390/1440 실측: 7화면 overflow 0·콘솔 에러 0(lead 후속 = 탭바 불투명·표 카드화 min-width·KPI 2열).
**4차 재기동(15:0x KST, 포괄 승인 범위)**: 대시보드 31412·분석 워커 57096·토스 폴러(GET-only)·러너 48548(258d97b8)·discord 50704 — `/api/ops` diagnosis OK·code stale 0·워치독 `skip_no_window`. 심리 섹션 실물 = put/call LIVE(9/4 세션 1.21·33만기)·AAII MISSING(첫 슬롯 KST 목) → DEGRADED 정직.
**앞선 DK-19 산출(요약 — 상세 PLAN DK-19)**: W1~W12 + 포괄 승인 집행(소스 플래그 3종·Alpha Vantage·KRX MDC 공매도 1년치 241세션·US 10년 일봉 2,514파일·W6-g US 등급 FAIL·W6-h usdg.r2 $300M·W12-A owner 요청 채널).
**실가동 실측 대기(정직)**: 월 06:30 KST premarket_early → 09:00 개장 = KR 셋업 1축·구조 stop·무결성 보류·공매도 잔고 태그·새 자동매매 화면 LIVE 경로(timeline/watching/positions 실물 0건 상태로만 확인됨) · 화 22:30 KST US 정규장 = CLOSE→REGULAR·ATR 게이트·CORE 첫 리밸런스·US breadth. 데스크 DEGRADED 사유 = identity 드리프트 PARTIAL 2구획(월요일 재측정).
**잔여(등재)**: 방향 등급 카드 2자리 표시 중복(같은 로더) · 계좌 UNKNOWN 버킷 실계좌 발생 미확인 · 종목분석 입구 폴링 재렌더 깜빡임 관찰 · W2-8 토큰축 소유(83/427) safety 슬라이스 · W12-A 텔레그램 sink(토큰 스코프).
**owner 결정 항목**(각 "내가 못 하는 이유" = 법적/약관/노출 등급 판단): mods.go.kr KOGL 유형 · BEA GDP/PCE 이벤트 게이트 편입(현재 ON) · SPDR/AAII 약관(플래그 ON 상태) · US 섹터 소속 잣대(NASDAQ SSOT·SPDR 불일치 23.3%) · Yahoo/BEA robots 노출 등급 · CORE 자본 정책 · discord 표면 상시 가동 여부 · 루트 구 shared 디렉터리 kill_switch 사본 잔재 삭제 · W13 명세 기본값(하단 탭바 5칸·`us` 화면 폐기·서브탭 명 "지식 회로")을 뒤집을지.


현재: **[2026-09-06 04:30 KST — DK-19 100점 트레이딩 데스크 + 국장/미장 완성형 자동매매 캠페인(owner 위임 9/5 13시 + 포괄 승인 9/6 02:40 · lead 지휘 · 코더 ~27팀 · 커밋 ~125건[13f01e13 이후]) — 2차 재기동 완료·실가동 실측 개시]**
전수 unit+integration **18,731 collected · fail/error 0 · 2분할 게이트 exit 0 ×2**(최종 HEAD a827c0e4 계열, 06:0x KST; 앞선 게이트 = 727cc6cd·625b32f3/2e91e4b7).
**재기동 완료(02:30 KST, owner 승인)**: 대시보드(PID 39704)·분석 워커(55356)·러너(25316, counterfactual·observe heartbeat 3s·`idle_mode all_closed`)·discord 표면(51844 — 공식 런처 start_all 이 함께 기동, 무키). `/api/ops` diagnosis OK·code stale 0·러너 워치독 `skip_no_window`(정답).
**DK-19 완료 슬라이스(상세 = `flow_V2/PLAN.md` DK-19)**: W1 US 리허설(9/7 Labor Day·cap 아님 = 러너 사망)·W1-fix CLOSE 후보 다음 세션 등록 · W2 감사 + W2-1(구조 트레일 소스·MFE arm)·W2-2(ATR 하한 계획 동결+체결 재판정)·W2-3/4/5(셋업 1축: 지평 파생 107건 SWING→DAY·무효화 셋업 소유 11행 분기표·돌파 base_low 구조 stop 76/264건 해소) · W3 봉 무결성(T5 MinuteSeries·T2/3/6 커널 단일 소유·gap_count 5지점·US envelope v2 실적용 511·T4a 주문 경로 보류·T1 KR 일봉 계보 재계보화 실집행 425/426·KR 휴장 2일 실측) · W4 무료 소스(P0a VIX 기간구조·BEA·ForexFactory·P0b KR 지표 캘린더[KOGL OFF]·P0c US breadth 커널·P1 EDGAR FTS 8-K/SPDR/AAII) · W5 데스크 UI/UX + W10-A/B 소비자 배선 18종 · W6 방향성(조사→quant 적대검수: 롱온리 net 알파 0 → 확률 표시 금지·W6-a 스코어카드 기준선[41.3% = 세션쌍 6개·판정 불가]·W6-b/c 종목 등급 2팔 계약 sdg.r1[17/24 UNDETECTABLE]·W6-e KR breadth 생산자) · W7 CORE US 장부(owner 승인) · W8 PREMARKET 슬롯 개장 파생 · W9 러너 워치독(Windows 0회 실행 근본) · safety-auditor 감사 → A1 큐 lost-update(선재)·A2/A3 deny 정직화·A5 관리 seam·U4 CORE alert 수리 · 텔레그램 다이제스트 재개·gemma4:12b·타 세션 WIP 수용.
**포괄 승인 후 추가 집행(9/6 02:40~04:30)**: 소스 플래그 3종 ON(KR 지표 캘린더·SPDR·AAII) · W11-A 소비자 배선(EDGAR 8-K provenance·SPDR 불일치 리포트·AAII 사실시트·**BEA GDP/PCE 이벤트 게이트 ON** = 유일한 거래 동작 변경·ForexFactory 다통화) · W11-B Alpha Vantage(뉴스 감성·SPY put/call, 25/일 하드캡) · **KRX MDC 공매도 순보유잔고**: 크롬 페어링 후 owner 로그인 세션으로 1년치(241세션) 루프백 수신기 수집 → W11-C 임포터·provider → 실 원장 241파일 LIVE(2,769종목, 스캔 번들 주입) · **US 10년 일봉 백필 실적용**(W6-f: 원장 511→2,514파일 1.03GB·adjusted 2,514/2,514·AAPL/MSFT 10년 COMPLETE·OHLC ULP 허용오차 선적용) · W2-6/7 좌표 안정+기하 커널·W2-8 무효화 기준선 단일화(사다리 경로 152/427→0) · 전수 게이트 2분할 exit 0 ×2(HEAD 727cc6cd) → **04:2x 재기동**(대시보드 48100·워커 56812·러너 38864·discord 30128, diagnosis OK). W6-g US 종목 방향 등급 = 10년 116관측 **FAIL**(IC +0.002·net 초과 −0.32%p/월 — 미장엔 KR 식 역행 정렬 없음) + W6-d 데스크 카드(실브라우저 확인) + Alpha Vantage 슬롯 + 3차 재기동(05:5x). 데스크 DEGRADED 사유 = identity 드리프트 PARTIAL 2구획(월요일 첫 스캔 후 재측정).
**실가동 실측 대기(정직)**: 월 06:30 KST premarket_early → 09:00 개장 = KR 셋업 1축·구조 stop·무결성 보류의 첫 실물(`band_transitions`·`entry_deny-<date>.jsonl` stage 축·`bar_integrity_verdicts-<date>.jsonl`·`market_context.breadth_internals`) · 화 22:30 KST US 정규장 = CLOSE→REGULAR 등록·ATR 체결 게이트·CORE 레인 첫 리밸런스·US breadth provenance. 표본 의존 판정(스코어카드 12 세션쌍·등급 24관측·breadth 250관측)은 축적 후.
**owner 결정 항목**(각 "내가 못 하는 이유" = 법적/약관/노출 등급 판단): mods.go.kr KOGL 유형 → `KR_MACRO_CALENDAR_ENABLED` · BEA GDP/PCE 이벤트 게이트 편입 · SPDR/AAII 약관 → `SPDR_SECTOR_HOLDINGS_ENABLED`/`AAII_SENTIMENT_ENABLED` · US 섹터 소속 잣대(NASDAQ vs SPDR 불일치 23.3%) · Yahoo/BEA robots 노출 등급 · CORE 자본 정책 · discord 표면 상시 가동 여부 · 루트 구 shared 디렉터리 kill_switch 사본 잔재({"active": false}, 테스트/프로브 누출 추정) 삭제.


## backlog 요약
> generated by `scripts/aibrain/validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | KR 미시구조·수급 신호 후보 | backlog | P2 |
| AB-0003 | 청산·리스크 거버너 완성 | backlog | P1 |
| AB-0004 | DART·ECOS 외부 데이터 후보 | backlog | P2 |
| AB-0005 | Discord 운영·분석 표면 | deferred | P3 |
| AB-0006 | aibrain forward-evidence 강제 고도화 | deferred | P2 |
| AB-0007 | Discord 채널 환경 구성 | deferred | P3 |

> done: AB-0001, AB-0008, AB-0009

## 다음 시드

- **RD-0:** Desk process boundary 가드는 완료했다. 기존 surface export 전체 diff 검증을 마저 닫는다.
- **RD-1:** evidence 타입, scan→candidate file→scenario→surface/Desk identity 보존, 동일 run 재현과
  provider 부분 실패 격리 fixture까지 완료했다.
- **RD-2:** 후보×playbook `ScenarioMatchSet`, supported/rejected 전수 receipt, machine predicate와
  scenario queue·surface·Desk 동일 identity projection까지 완료했다.
- **RD-3:** `AUTOMATION OFF` 단일 fixture와 품질 게이트를 통과해 Phase 1을 인수했다.
- **RD-4.1~4.4:** `CompanyAnalysis` per-symbol atomic store, KIS·DART·Naver source 정규화, 같은 revision의
  Quick/Full 6-tab 분석, exact `ChartSeries`, `Enter/D/S/P/C` 화면 의미와 Esc 복귀 경계를 완료했다.
- **RD-4.5:** 전체 종목분석의 `[A]`가 exact analysis와 선택적 candidate identity를 고정한
  `EVALUATE_SCENARIOS` job을 저장한다. 필수 근거가 없으면 좌표를 만들지 않고 `REJECTED`를 영속하며,
  worker의 무네트워크 surface refresh와 HOME 결과 조회까지 연결했다.
- **RD-5:** 워치리스트 등록·제거·메모·분류 receipt와 membership effect를 분리했고, 비후보 분석에서도
  analysis-only provenance로 등록할 수 있다. 자동·수동 등록과 stale/제거의 저장 날짜·사유·provenance를
  Surface lifecycle 사건으로 보존하고 해당 거래일 장중·장마감 브리핑이 소비한다.
- **RD-6:** candidate/scenario transition·result와 watchlist 등록·제거 사건의 kind-specific 브리핑 배선을
  완료했다. 장중 수급은 보드별 실제 provider와 마지막 완료 수급 거래일을 함께 영속하고, 결손·stale을
  별도 health로 유지한다.
- **통합 fixture:** AUTO OFF에서 durable candidate→CompanyAnalysis→복수 scenario→watchlist→one-shot
  PREMARKET brief→Desk reader가 한 경로로 통과한다. brief archive는 같은 atomic surface에 즉시 반영되며
  embedded archive를 source digest에 재귀 포함하지 않는다.
- **Position Review 통합 인수:** 동일 종목의 `BOT_SHADOW`와 `MANUAL_EXTERNAL`을 독립 position ID·현재가·
  실제 평균진입가·원 시나리오·execution authority로 Surface→Desk까지 관통했다. bot 상세는 pin된 원
  시나리오를 표시하고 manual 상세는 시나리오를 합성하지 않은 `MISSING`과 operator thesis 및
  `ADVISORY_ONLY` 제안만 표시한다. 결정적 목록/상세 캡처와 source digest는
  `docs/superpowers/evidence/2026-07-30-position-review-acceptance/`에 있다.
- **토스 수동포지션 오프라인 계약:** 공식 OpenAPI 1.2.5 accounts/holdings fixture, GET-only allowlist,
  Decimal 무손실 파서, 원계좌번호 HMAC pseudonym, receipt-first crash-safe diff,
  `external_broker_snapshot.v1`→Surface `MANUAL_EXTERNAL/ADVISORY_ONLY` lane, 로컬 annotation과 비실행
  PositionReview까지 무네트워크 테스트를 완료했다. 전용 `0600` env·salt만 허용하는 별도 one-shot producer,
  성공/실패 attempt receipt, credential-free Surface refresh와 `[M]` annotation audit도 구현했다. 실제 OAuth
  env 구성·holdings probe·스케줄 설치·운영 채택은 미승인/미검증이다. 최신 Grok 읽기 전용 검수는
  CRITICAL/HIGH 0건이었고, LOW 2건은 `ANNOTATION_STORE_BROKEN` 가시화와 typed isolation failure로 수정했다.
  canonical Desk launcher는 bot-off `[M]` 저장 직후 network·brief 부작용 없는 local projection을 수행하고
  stale snapshot 대신 공용 writer lock 안의 현재 heartbeat로 active writer를 판정한다. Grok 1차 재검수
  `FAIL`의 영구 defer·TOCTOU를 수정한 뒤 재검수는 `PASS`, CRITICAL/HIGH 0건이었다.
  Toss producer preflight는 secret same-fd `O_NOFOLLOW`·mode/owner/size, output write probe와
  `STARTED → COMMITTING → terminal` attempt 원장으로 강화했다. 금지 endpoint는 snapshot/event commit 전에
  typed isolation으로 차단하며 Grok 수정 후 재검수는 `PASS`, CRITICAL/HIGH/MEDIUM 0건이다.
- 각 작업은 해당 계층 `plan.md → 구현/검증 → README.md` 순서로 사실을 갱신한다.
- 실자본은 Phase 1–5 완료, 사전 고정 성과 기준 통과, 대표님 승인 전까지 잠근다.

## 자동매매 상태 (2026-07-30 확인)

- 상주 runner는 관측되지 않았으며 대표님이 장세·성과·CPU 부하 때문에 의도적으로 중지한 상태다.
- `AUTOMATION OFF`는 Research Desk 장애가 아니다. 마지막 scan/snapshot은 기준시각과 stale 상태를 붙여
  과거 기록으로만 읽는다.
- 대표님 별도 승인 전 runner·launchd·kill·env·실주문 능력을 변경하거나 재기동하지 않는다.

## 승인 대기

- Phase 1 RD-3 인수 뒤 2026-07-30 기존 구현 승인 범위로 Phase 2 Research Desk를 진행했다.
  Phase 2 구현 게이트는 충족했지만 다음 Phase 진입은 대표님 승격 승인 전까지 대기한다.
- Phase 4 자동매매 consumer, runner 재기동과 cohort ARM은 각각 별도 승인 대상이다.
- 미장 공식 API 조회·외부 표면 착수는 `PHASES.md`의 별도 승인 트랙을 따른다.
- 토스 조회 전용 제한 probe는 대표님 승인 아래 완료했다. 전용 `0600` env와 salt, 등록 허용 IP,
  `accountSeq=1`을 실검증했고 OAuth → accounts → holdings만 호출해 `LIVE` snapshot을 발행했다.
  당시 반환 포지션은 0개이고 주문 endpoint 호출은 0건이다. 스케줄 설치·자동매매 소비는 계속 별도 승인 대상이다.
<!-- AIBRAIN-CURSOR:END -->

## 3. 현행 코드 경계

- 단일 KR 코어: `trade/`
- 운영 표면: `surface/discord`, `surface/telegram`, `dashboard/`
- US 별도 코어: `us_trade/`
- 영속 데이터: `data/{state,ledger,learning,observe}`
- 테스트: `tests/`
- 운영/검증 스크립트: `scripts/`

삭제된 `engine/`, `v3_trader/`, `v3_discord/`, `out_discord/`, `out_telegram/`, 구 `shared/`, 구 `flow/`
경로를 현재 구현 대상으로 사용하지 않는다. 코드 주석이나 역사 문서에서 발견하면 현재 경로를 직접 추적한다.

`.claude/worktrees/`는 별도 Git 작업트리다. 현재 루트 작업의 권위·검색·참조 대상에서 제외한다.
그 안의 파일은 해당 작업트리 담당 작업에서만 읽거나 수정하며 루트의 최신 지침으로 사용하지 않는다.

## 4. 현재 제품 순서

1. Shadow 자동매매 완성
2. 증권사급 Dashboard
3. Telegram 모바일 관제
4. Live 환경 무발주 검증
5. Discord 외부 사용자 표면
6. Micro-live
7. 검증 기반 증액

일부 코드가 있다는 이유로 뒤 Phase를 앞당기지 않는다. Phase 승격은 `PHASES.md`의 게이트 전부 통과와
대표님 승인으로만 한다.

## 5. 검증과 완료 선언

- 저장소 Python: `.venv/bin/python` 3.11 이상. 시스템 `/usr/bin/python3`를 테스트 기준으로 쓰지 않는다.
- 코드 변경: 영향 테스트 + ruff + import/경계 검사. 고위험이면 해당 감사 에이전트를 추가한다.
- 문서 변경: 링크, 삭제 문서 참조, 권위 드리프트, `git diff --check`를 확인한다.
- 실행하지 않은 검증은 통과했다고 말하지 않는다.
- 실제 runtime composition, 테스트 wiring, 정적 registry, 문서 의도를 구분해 보고한다.

기본 명령:

```bash
.venv/bin/python -m pytest tests/ -q
.venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/
python3 scripts/aibrain/validate_state.py
python3 scripts/aibrain/sync_claude_cursor.py --check
```

## 6. 세션 종료

- 현재 커서가 바뀐 경우 `aibrain/state/STATUS.md` 한 곳만 갱신하고 cursor sync를 실행한다.
- 전체 순서 변경은 `PHASES.md`, Phase 1 열린 작업은 `flow_V2/PLAN.md`, 구현 사실은 계층 README에 반영한다.
- 완료 로그는 `docs/phases_archive.md`로 이관한다.
- 대표님 요청 없이 커밋·push·PR·실행환경 활성화를 하지 않는다.
