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

현재: **[2026-09-06 15:10 KST — DK-19 캠페인 + W13 데스크 재정립 종결(owner 06:2x 지시 → 명세→C1/S1/C2/S2/C3 6커밋) — 4차 재기동 완료·월요일 실가동 실측 대기]**
전수 unit+integration **2분할 게이트 통과**(HEAD d6316ec3 기준: a–k 실패 0 · l–z+integration pytest exit 0 재실행; 그 전 1회차에서 owner 요청 배지 링크 락 1건 red → C3 이관 반영으로 종결 d6316ec3). 이후 258d97b8 은 문구·표시 수리(영향 테스트 exit 0).
**W13 데스크 재정립(owner 원문: 한 페이지 KR/US 탭·자동매매에 어울리는 화면·개발명세서·모바일 사이드바 하단·빈공간 정리·30년차 트레이더 관점)**: 명세 = `flow_V2/surface/plan.md` §W13 + owner 아티팩트 → C1 셸(11→8화면·<820px 하단 탭바·`marketTabs`) · S1 서버(`?sections=` 분할·`/api/auto` 8블록·ops 캐시·계좌 `by_market`) · C2 자동매매 8블록·`us` 화면 폐기→브리핑/포트폴리오 US 탭·시장 후보 서브탭·섹션 폴링(자동매매 14.3MB→413KB→메타 4KB) · S2 `market_sentiment.v1`(AAII+SPY put/call, 생산자 실존·소비자 0 이던 갭) · C3 포트폴리오 3탭·계좌 시장별·시스템(요청사항 최상단)·지도 서브탭 3·운영 문구 사용자 문장화. 실브라우저 390/1440 실측: 7화면 overflow 0·콘솔 에러 0(lead 후속 = 탭바 불투명·표 카드화 min-width·KPI 2열).
**4차 재기동(15:0x KST, 포괄 승인 범위)**: 대시보드 31412·분석 워커 57096·토스 폴러(GET-only)·러너 48548(258d97b8)·discord 50704 — `/api/ops` diagnosis OK·code stale 0·워치독 `skip_no_window`. 심리 섹션 실물 = put/call LIVE(9/4 세션 1.21·33만기)·AAII MISSING(첫 슬롯 KST 목) → DEGRADED 정직.
**앞선 DK-19 산출(요약 — 상세 PLAN DK-19)**: W1~W12 + 포괄 승인 집행(소스 플래그 3종·Alpha Vantage·KRX MDC 공매도 1년치 241세션·US 10년 일봉 2,514파일·W6-g US 등급 FAIL·W6-h usdg.r2 $300M·W12-A owner 요청 채널).
**실가동 실측 대기(정직)**: 월 06:30 KST premarket_early → 09:00 개장 = KR 셋업 1축·구조 stop·무결성 보류·공매도 잔고 태그·새 자동매매 화면 LIVE 경로(timeline/watching/positions 실물 0건 상태로만 확인됨) · 화 22:30 KST US 정규장 = CLOSE→REGULAR·ATR 게이트·CORE 첫 리밸런스·US breadth. 데스크 DEGRADED 사유 = identity 드리프트 PARTIAL 2구획(월요일 재측정).
**잔여(등재)**: 방향 등급 카드 2자리 표시 중복(같은 로더) · 계좌 UNKNOWN 버킷 실계좌 발생 미확인 · 종목분석 입구 폴링 재렌더 깜빡임 관찰 · W2-8 토큰축 소유(83/427) safety 슬라이스 · W12-A 텔레그램 sink(토큰 스코프).
**owner 결정 항목**(각 "내가 못 하는 이유" = 법적/약관/노출 등급 판단): mods.go.kr KOGL 유형 · BEA GDP/PCE 이벤트 게이트 편입(현재 ON) · SPDR/AAII 약관(플래그 ON 상태) · US 섹터 소속 잣대(NASDAQ SSOT·SPDR 불일치 23.3%) · Yahoo/BEA robots 노출 등급 · CORE 자본 정책 · discord 표면 상시 가동 여부 · 루트 구 shared 디렉터리 kill_switch 사본 잔재 삭제 · W13 명세 기본값(하단 탭바 5칸·`us` 화면 폐기·서브탭 명 "지식 회로")을 뒤집을지.

## 과거 누적 상태

현재: **[2026-09-06 04:30 KST — DK-19 100점 트레이딩 데스크 + 국장/미장 완성형 자동매매 캠페인(owner 위임 9/5 13시 + 포괄 승인 9/6 02:40 · lead 지휘 · 코더 ~27팀 · 커밋 ~125건[13f01e13 이후]) — 2차 재기동 완료·실가동 실측 개시]**
전수 unit+integration **18,731 collected · fail/error 0 · 2분할 게이트 exit 0 ×2**(최종 HEAD a827c0e4 계열, 06:0x KST; 앞선 게이트 = 727cc6cd·625b32f3/2e91e4b7).
**재기동 완료(02:30 KST, owner 승인)**: 대시보드(PID 39704)·분석 워커(55356)·러너(25316, counterfactual·observe heartbeat 3s·`idle_mode all_closed`)·discord 표면(51844 — 공식 런처 start_all 이 함께 기동, 무키). `/api/ops` diagnosis OK·code stale 0·러너 워치독 `skip_no_window`(정답).
**DK-19 완료 슬라이스(상세 = `flow_V2/PLAN.md` DK-19)**: W1 US 리허설(9/7 Labor Day·cap 아님 = 러너 사망)·W1-fix CLOSE 후보 다음 세션 등록 · W2 감사 + W2-1(구조 트레일 소스·MFE arm)·W2-2(ATR 하한 계획 동결+체결 재판정)·W2-3/4/5(셋업 1축: 지평 파생 107건 SWING→DAY·무효화 셋업 소유 11행 분기표·돌파 base_low 구조 stop 76/264건 해소) · W3 봉 무결성(T5 MinuteSeries·T2/3/6 커널 단일 소유·gap_count 5지점·US envelope v2 실적용 511·T4a 주문 경로 보류·T1 KR 일봉 계보 재계보화 실집행 425/426·KR 휴장 2일 실측) · W4 무료 소스(P0a VIX 기간구조·BEA·ForexFactory·P0b KR 지표 캘린더[KOGL OFF]·P0c US breadth 커널·P1 EDGAR FTS 8-K/SPDR/AAII) · W5 데스크 UI/UX + W10-A/B 소비자 배선 18종 · W6 방향성(조사→quant 적대검수: 롱온리 net 알파 0 → 확률 표시 금지·W6-a 스코어카드 기준선[41.3% = 세션쌍 6개·판정 불가]·W6-b/c 종목 등급 2팔 계약 sdg.r1[17/24 UNDETECTABLE]·W6-e KR breadth 생산자) · W7 CORE US 장부(owner 승인) · W8 PREMARKET 슬롯 개장 파생 · W9 러너 워치독(Windows 0회 실행 근본) · safety-auditor 감사 → A1 큐 lost-update(선재)·A2/A3 deny 정직화·A5 관리 seam·U4 CORE alert 수리 · 텔레그램 다이제스트 재개·gemma4:12b·타 세션 WIP 수용.
**포괄 승인 후 추가 집행(9/6 02:40~04:30)**: 소스 플래그 3종 ON(KR 지표 캘린더·SPDR·AAII) · W11-A 소비자 배선(EDGAR 8-K provenance·SPDR 불일치 리포트·AAII 사실시트·**BEA GDP/PCE 이벤트 게이트 ON** = 유일한 거래 동작 변경·ForexFactory 다통화) · W11-B Alpha Vantage(뉴스 감성·SPY put/call, 25/일 하드캡) · **KRX MDC 공매도 순보유잔고**: 크롬 페어링 후 owner 로그인 세션으로 1년치(241세션) 루프백 수신기 수집 → W11-C 임포터·provider → 실 원장 241파일 LIVE(2,769종목, 스캔 번들 주입) · **US 10년 일봉 백필 실적용**(W6-f: 원장 511→2,514파일 1.03GB·adjusted 2,514/2,514·AAPL/MSFT 10년 COMPLETE·OHLC ULP 허용오차 선적용) · W2-6/7 좌표 안정+기하 커널·W2-8 무효화 기준선 단일화(사다리 경로 152/427→0) · 전수 게이트 2분할 exit 0 ×2(HEAD 727cc6cd) → **04:2x 재기동**(대시보드 48100·워커 56812·러너 38864·discord 30128, diagnosis OK). W6-g US 종목 방향 등급 = 10년 116관측 **FAIL**(IC +0.002·net 초과 −0.32%p/월 — 미장엔 KR 식 역행 정렬 없음) + W6-d 데스크 카드(실브라우저 확인) + Alpha Vantage 슬롯 + 3차 재기동(05:5x). 데스크 DEGRADED 사유 = identity 드리프트 PARTIAL 2구획(월요일 첫 스캔 후 재측정).
**실가동 실측 대기(정직)**: 월 06:30 KST premarket_early → 09:00 개장 = KR 셋업 1축·구조 stop·무결성 보류의 첫 실물(`band_transitions`·`entry_deny-<date>.jsonl` stage 축·`bar_integrity_verdicts-<date>.jsonl`·`market_context.breadth_internals`) · 화 22:30 KST US 정규장 = CLOSE→REGULAR 등록·ATR 체결 게이트·CORE 레인 첫 리밸런스·US breadth provenance. 표본 의존 판정(스코어카드 12 세션쌍·등급 24관측·breadth 250관측)은 축적 후.
**owner 결정 항목**(각 "내가 못 하는 이유" = 법적/약관/노출 등급 판단): mods.go.kr KOGL 유형 → `KR_MACRO_CALENDAR_ENABLED` · BEA GDP/PCE 이벤트 게이트 편입 · SPDR/AAII 약관 → `SPDR_SECTOR_HOLDINGS_ENABLED`/`AAII_SENTIMENT_ENABLED` · US 섹터 소속 잣대(NASDAQ vs SPDR 불일치 23.3%) · Yahoo/BEA robots 노출 등급 · CORE 자본 정책 · discord 표면 상시 가동 여부 · 루트 구 shared 디렉터리 kill_switch 사본 잔재({"active": false}, 테스트/프로브 누출 추정) 삭제.


현재: **[2026-09-03 — DK-18 정밀 자동매매 완성 캠페인 1일차(owner /goal 위임 · lead 지휘 · 코더 20여 팀 병렬 · 커밋 46건)]**
전체 unit+integration **17,315 collected · 17,296 passed · 19 skipped · fail/error 0 · exit 0**(2분할 게이트, HEAD 13f01e13; 이후 S8-e 커밋 921c9039·a76bab59 는 영향 테스트 501건 exit 0).
**KRX 완전 제거**(owner 결정 — MDC 계정 CD007 잠금·해제 불가): pykrx import 0·실행 토큰 0(tokenize 가드), 라이브 = KIS 1차 ·
KRX Open API 벌크(키 방식) · `orca/data/bars/kr.sqlite3` 아카이브(Creon 수집·수동 EOD), 측정 도구 4종·EOD 래퍼·LAB 리플레이
아카이브 단일 경로, 공매도 잔고만 UNSUPPORTED 정직. RS/팩터 유니버스 주입으로 "꿀종목" 검색식 5종 0발화 근본(RS 맵 11일 중 9일
공백) 해소.
**KR 진입 0 의 3중 차단 해소**: ①개장 전 오발화 ABORT 68% → 셋업 국면 가드 SSOT(probe 103→0·−20% sanity 32 진짜 붕괴만)
②승인 평가행 만성 0 → 3중 LIVE 모순·제출 전건 실패(131)·큐↔평가행 join 구조적 서로소(탄생 이래) 수리 → join 100%·eligible
7~9 ③LLM 단일 실패점 → 결정론 baseline 독립 발행(LLM=가산, 무결성 실패는 fail-closed, KR/US). RVOL 결손 UNKNOWN 정직화.
**체결·청산 진실성 12건**(US 장외 스톱아웃 −8.95R·KR 계획가 체결·본전 스톱 위 잠금·leg2 팬텀 소비·등록 스냅샷 look-ahead·
stale 장외 mark·fill 모델 KR/US v3) + **US 진입 품질 계층 신설**(즉시/대기/무효 3분기 — KR 격자 파리티 802·JNJ 이중체결
근본=사다리 불변식·cost/R 상한·ATR rung 하한·섹터 캡·실현 cost/R 게이트 · 9/2 계획 12→7).
**owner 신규 요구 배선**: 3-슬리브(DAY/SWING/CORE — 새 enum 0·DK-17 attack 을 1:2 분해 UNMEASURED_PRIOR) 플랜·갭·시드 배분·
슬리브별 성과(KR/US)·구축 계획 브리핑 문장(수치 ⊂ 인용 facts 자기검증)·보유 포지션 6섹션 서술(날조 3중 차단·/api/
position_narrative)·꿀종목 선별층(역행 강도 = 잔차 모멘텀 하락일 파티션·검색식 15종 부정 영수증·결정론 등급 A/B/C, 가중 0) —
데스크까지 렌더(실브라우저 확인). DK-17 국면 플랜이 표면 키 경로 오류로 영구 DEGRADED 이던 결함 수리.
**검수**: 슬라이스마다 opus 독립 감사(safety/quant) + codex 1회(이후 사용량 한도 9/7 — grok headless 는 도구 미실행), accepted
전건 후속 코더로 종결·기각 근거 PLAN 각인. 정책 결정(owner 확인 가능): DAY:SWING 1:2 prior·KR/US 자본 분할 UNSUPPORTED·월 적립
원장 사건 없음·슬리브 예산 ADVISORY_ONLY·D5 LLM overlay OFF.
**미완료/승인 경계(정직)** = 오늘 산출 전부 **실가동 미실측**(러너·대시보드·분석 워커 재기동 = owner 승인 대기; 재기동 후 첫 세션의
`band_transitions-<date>.jsonl`·`scenario_evaluations/`·fallback 매니페스트 `selection_source`·Open API 1차 설치 후
`market_context` 실물 확인이 완료 조건) · S8-e 완료(데이터층 감사: 스윕 원주가/히스토리 수정주가 분리·캐시 envelope v2·빈 캐시 복구·history()
2.23s→0.8ms·spine 스테일 게이트·breadth 계보 후보파일 배선) · **S9 소비자 배선 완결(2026-09-05 새벽, 커밋 6건 — 섹터 RS 수치축 API 콜 0 복원 24섹터·COUNTER_TREND 태그 registry/
매트릭스 근거/렌즈 배선(가중 0 락)·등급 A/B/C+검색식 영수증 데스크 투영·포지션 서술 n/6·등급 forward 정산기 워커 슬롯+API)** ·
**S10 실가동 실측 환류(2026-09-05 오전, 커밋 8건)**: 9/4 세션 원장으로 결함 4클래스 특정·수리 — S10-a 돌파 셋업 밴드 기하(레벨
아래 loose_fill→즉시 무효화 205건 → EntryZone SSOT) · S10-b 봉 별칭(bar_set_id 벽시계 salt → 같은 봉 mismatch 76~80% → content
동일성 판정, 드라이런 공천 29→170·INTRADAY 0→155) · S10-c Windows 파일 경합 corrupt 오판(supervisor 크래시) → bounded 재시도 ·
S10-d LLM 플랜 사실시트 고정부 51KB>예산 48KB(연속 150회 조용한 실패) → 투영 축소·바이트 배치. US 진입 0 병목 = cap 0.35 아닌
러너 정규장 노출 0(quant 분석). 러너 부재(9/4 18:22 KST 마지막 로그, 외부 종료 추정) — 재기동 owner 승인 대기.
**S11~S13(2026-09-05 오전~정오, 커밋 ~30건)**: S11 US 스캔 다양화(shortlist 저변동→일중 잠재력 prior·S05 EVENT 시드·INTRADAY 슬롯
3회·역행 강도 US 이식+커널 승격+실배선·US 등급/정산) · S12 데이터 소스 결정 경로 배선(external_context KR flow 3→210·US book v2·
수급 연속 강도/공매도/거버넌스 태그 18종 registry 89→101 가중 0·EOD 배치 5종 워커 슬롯로 측정 계단 복원·정책 v2) · S13 surface
snapshot 다이어트(193MB→22MB 실측·`/api/surface` 5.06→2.3s 첫 파싱/0.30s·per-symbol 분석 API). 러너 부재 지속(owner 승인).
잔여 등재 = us_order_runner gates 미주입(LIVE·보수)·approval revision v4·S10-e PREMARKET 개장 후 생성(runner 슬롯 expiry, 타 세션
`runner.py` 편집 중)·CORE 슬리브 US 체결 장부(owner 자본 정책)·digest 텔레그램 재개(owner)·데스크 US 태그/등급·tag_edge 카드. ⚠️ 워킹트리에 **타 세션 미커밋 11파일**
(9/4~9/5: us_trader_advisor 축약·us_shadow_runner/approval·watchlist·stock_desk `--stop`) 보존 중 — 그 파일이 원인인
test_process_boundary 1건 red·ruff 7건은 해당 세션 소관. owner 액션 = `data/state/krx_auth_lockout.json` 삭제·`.venv` pykrx
제거·루트 리플레이 잔재 로그 9개. 상세 = `flow_V2/PLAN.md` **DK-18**.

현재: **[2026-08-27 — 중단 WIP 47경로 회수·DK-12~15 통합 + DK-13/14 후속 종결 + US U7
재감사·안전 잔여 3건 종결. stash·env·실주문 상태는 보존했고 Dashboard·분석 워커만 복구했다.]**
전체 unit **16,012 tests collected·100%·exit 0**.
DK-13은 00~08시 날짜귀속 NXT 종가(KRX raw daily+NX date-specific minute)와 US 전년 동기 EPS exact
비교를 생산자→surface→Desk까지 닫았다. 예측시장 공급자 심사 결과 Kalshi는 제외하고 Polymarket만
`macro_predictions` 독립 축으로 구현했다. Owner는 공급자 서면 권한 확보를 확인했다. 한국 서버의
Gamma/CLOB·현행 이벤트 페이지 HTTP 451을 우회하지 않고 공식 `ctf-exchange-v2` 이벤트를 Polygon
finalized 블록에서 직접 읽도록 교체했다. 기본 OFF·정확한 권한 확인값·빈 v2 exact 레지스트리의 3중
게이트는 유지한다. 온체인 condition/token·거래 calldata·블록/로그 identity를 모두 대조하고 값은
`LAST_CONFIRMED_ONCHAIN_FILL/PREDICTION_MARKET/CONTEXT_ONLY`로만 PIT 적재해 설문·나우캐스트·actual·
결정 피처와 분리한다. persistence-off 실 probe는 block 92,751,619의 최근 251체결 중 exact 1건,
확률 0.58·오류 0을 확인했고 영향 회귀 313건·Ruff·컴파일이 통과했다. 운영 레지스트리는 사람용 질문과
온체인 토큰을 추측 결합하지 않아 여전히 0건이다. Edge 1440×1000/390×844에서 예상 0.30%와 시장확률
63.0% 분리, 가로 overflow 0을 확인했다.
대표님 승인으로 2026-08-27 13:43 KST dashboard·분석 워커만 재기동했다. `/api/ops`에서 양쪽
`code.stale=false`, Desk·Atlas+주요 API 11개 200, 새 surface `2026-08-27T04:45:06Z`, 서버
GET 49·POST 0·4xx/5xx 0을 실측했다. runner·Toss poller는 0이고 upcoming 4건의 예측시장 배열도
전부 0건이다. 당시 Ollama 연결 거부의 근본은 12:58 자동 업데이트 설치기가 앱을 종료해 13:43 워커
재기동 때 11434 리스너가 없었던 것이다. 17:20 Ollama가 복구된 뒤 API 200·모델 12개·qwen2.5:14b
CUDA 추론을 확인했고, persistence-off 실 probe에서 새 다이제스트 1건(요약 178자·key point 6개·
stance 혼재)을 `PRODUCED`했다. 21:18 공식 `--ensure`로 Dashboard·분석 워커를 다시 기동했고
Desk·Atlas·surface·briefing·Ollama 5개 200, `/api/ops` 양쪽 `code.stale=false`, 새 워커 구간
connection refused/traceback 0을 확인했다. trade runner·Toss poller는 0이다.
DK-14는 문서종류+날짜 신원 exact followup과 공통 Ollama 단일 슬롯을 회귀 잠금했다. US §U7
재감사로 U7-e(BLS actual)·U7-g(테스트 실경로 tripwire)를 완료 상태로 정정했고, U7-k(스크린 실현
노출·family 수·자본/주식수 as-of·혼합 모집단 UI), U7-m(낡은 주석), U7-j(승인 manifest v2의
`degraded_cohort` 계보), U7-b(US 일봉 벌크 판독·60일 거래대금 중앙값 USD·저유동 표시축),
U7-d(US 관심종목의 지분 radar·HIP-3 프록시 등록), U7-l(KR 기준가 발행세션 일치 가드),
U7-h(실제 limit touch 기반 US `entry_deny.v1` 원장과 성과 표면), U7-n(모든 SEC 기본 전송의
프로세스간 합산 10 req/s 파일락 스로틀)을 구현·회귀 잠금했다.
**미완료/승인 경계** = Polymarket 서버 IP의 HTTP 451 해제 또는 공급자 exact market identity 명세 확보 후 레지스트리 등록과
env 게이트 개방, 연준 외 실등록 발신자가 생겼을 때만 category/axis 확장. 상세 = `flow_V2/PLAN.md`
DK-12~15.

**직전 기준선 — 미장 캠페인(2026-08-23 저녁~24 새벽)**: 정찰 전수로 확정한 핵심 = ①**US 섀도우 진입 0 의
근본원인 = advisor 의 `data_quality!="OK"` 전-파일 폐기**(yfinance 6,174 벌크는 구조적 상시
WARN — 8/10부터 조용한 0) ②테스트가 실 `data/us/ledger/live/` 에 가짜 체결 누적(SC-0 쌍둥이)
③횡단면 점수화가 가격축뿐 ④신호층·스탬프 US 무배선. 일괄 수리·배선(상세 = `us_flow/plan.md`
**§U7**): G1 해제(후보 0→21 실증)·오염 tripwire+격리·US 전종목 일봉 원장(write-through·콜 0)·
**US 횡단면 펀더멘털 스크린 신설**(SEC compact TTM 캐시 → E/P·B/P·GP/A·quality·momentum 섹터
percentile → +21d NEXT_OPEN rank-IC 사전 등재 → 워커 슬롯·API·데스크 카드)·신호층 US 대칭
(풀 178→204·시장별 발행/정산 캘린더·죽은 US 기준가 레인 배선)·counterfactual 스탬프 US(계층
경계상 DI+runner 합성 루트)·kill/이벤트 보류 게이트·관리 사다리 KR 파리티(TP1·본전 래칫·트레일
— 폴 제약은 보수 강등 판정표)·SPY 베타 6필드·관심종목 US 뉴스(Finnhub). 검수 = quant(A1 S1
모멘텀 조정기준 날조 포함 16건)·safety(S0/S1 0·S2 2) → **수리 2팀이 전건 [재현→수리→락]**
(사다리 emit-persist 원자성·R 실체결 통일·PIT filed 최초공개일·forward 계약 동결·조정기준 가드·
스코어카드 CORPORATE_ACTION_SUSPECT 격리 등 — US 원장·forward 가 0건인 시점에 수리해 오염
이력 0 출발). 검증 = 전수 pytest 15,783 exit 0 ×2회 + 종결 재실행·ruff 전체 클린.
2026-08-27 후속으로 US 스크린 forward 정산(U7-c)도 완료했다: 동결 계약 그대로 +5/+21/+63
NEXT_OPEN_TO_CLOSE를 도래 시 자동 계산하고, 원장 날짜 결손은 PENDING·종목 결손/조정기준 불연속은
drop으로 남기며 rank-IC·5분위·상위/중위 비교와 동일 축 월 관측 진행률을 API/Desk까지 관통했다.
같은 날 U7-f도 완료해 완료 일봉 ATR14·확정 swing-low를 승인 revision과 position에 동결하고,
RUNNER에서 fixed-R·Chandelier·일봉 higher-low 구조 후보를 raise-only max 결합한다. 스윙 탐지기는
shared kernel 단일 SSOT로 승격했고 US 원장 갱신 실패는 기존 보호 관리로 강등한다.
U7-i도 완료해 KR/US 청산 net·gross·excursion R을 실제 체결 평단−초기 스톱 분모로 통일하고 계획
분모와 basis를 별도 보존했다. US 성과 reader의 계획 R 재계산도 제거했다. cutover 전 KR 청산 원장은
0건이고 세 counterfactual book도 비어 있음을 read-only 해시 불변 probe로 확인했다.
U7-a도 완료해 일봉 상위 10종목만 KIS 완성 1분봉으로 보강하고 실제 시가 gap·시간보정 RVOL로
GAP_FOLLOW/INTRADAY_MOMENTUM을 생산한다. S01/S04는 Shadow 자격이며 worker는 10:00 ET 이후 하루
1회만 실행한다. provider 실패는 일봉 후보 보존, 시가/연속 opening window 결손은 무신호다.
UI 완료 감사에서는 Desk detector 0건을 재확인하고 Atlas의 잔여 side-stripe·좁은 헤더·긴 토큰·
다열 표 전역 overflow를 보완했다. 영향 375 tests exit 0, Edge CDP 390px·320px에서 document/main/header
가로 overflow 0이며 표 3개만 국소 스크롤을 소유한다.
**잔여(정직·등재 = §U7)**:
SEC 실수집/스크린 첫 산출/US 스캔 write-through 는 다음 워커 사이클 실측·러너 기동(섀도우
폐회로 실가동)은 owner 승인 대기.
**전수 검수(2026-08-23, owner 지시 "뼈대·기본 살·데이터 수집층 완벽 마무리")**: DK-8 86파일 +
8/18 ops 2건을 검수 5팀(코어·안전·배선·테스트·표면) + lead 실코드 재검증으로 적대 검수 — 핵심
적발 = ①**판단·채점 계층 전체가 프로덕션 호출부 0**(entry_decider 외부컨텍스트·정책 로더·scorecard
전부 TEST_ONLY) ②정직성 S1 다수(health LIVE 낙하·econ_calendar 게이트 소실·BLS TZID 전량 드롭 =
macro 0행 근본원인[실 probe 확정]·고래 delta 위조·자료실 BROKEN 강등) ③"shadow-only" 방화벽이
config 1줄 편집으로 승격되는 구조(회귀 락 0) ④시크릿 마스킹 `client_secret`류 미포착. 전 결함
목록·수리 = `flow_V2/PLAN.md` **DK-10**.
**일괄 수리 + 배선 완주(owner 지시 3건 집행)**: ①판단·채점 계층 실조립 — 정책 로드 1지점·심볼별
번들 생산(실물 178심볼/0.18s)·surface 섹션 2종·스코어카드 실발행(개장일 실측 10건)+정산 워커 슬롯·
LLM 판단 슬롯(`+llm` 분리 레인)·order/shadow 양 진입 경로 counterfactual 스탬프(행동 변화 0
뮤테이션 잠금)·trader 사실시트 편입(PROMPT_REVISION v5)·config authority 회귀 락 — 상세 = DK-8
"배선 완주" 절 ②뉴스 2축 보강(DK-9) — 시장 토픽 5→10종+별칭 매칭·관심종목별 뉴스
producer→surface→관심종목 옆 표시 폐회로 ③소스 헬스 관제 카드(renderSystem — lead 판정 배치) +
stalled 섹션 PARTIAL 승격. 포폴 구성 제안도 근거·섹터 캡·보류 사유 산출로 강화(등가중·ADVISORY_ONLY
불변·실데이터 2,422행 스모크). 검증 = 슬라이스별 영향 pytest 전건 + 종결 전수 pytest·ruff 클린
(수치는 PLAN DK-10)·safety-auditor 캠페인 감사.
**잔여(정직)**: 스코어카드 표본 n=0(지평 5세션 뒤부터)·실가동 실측 전체(다음 데스크·observe
기동에서 번들/판단/스탬프/정산/뉴스 실물 확인)·open_gap 모델·macro actual 생산자 계속 부재·
shadow deny 스탬프 파리티 갭·PARTIAL→전역 배지 미전파(판정 사유 있음). 커밋 = 0d25067b(feat)·234e1cec(docs). **실가동 실측 완료(owner 승인 --ensure 재기동)**: 번들 178심볼·LLM 판단 3건 실발화·관심종목 뉴스 라운드로빈 10/사이클 실증·BLS TZID 0행→71행·소스헬스/신호층 카드 실렌더·콘솔 에러 0·일요일 발행 게이트 NON_TRADING_SESSION 178 정직. 미실측 = shadow 스탬프(러너 별도 승인)·정산 표본(개장 5세션 후). 상세 = PLAN DK-8 실측 절.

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
