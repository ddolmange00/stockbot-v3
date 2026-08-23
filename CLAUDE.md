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

현재: **[2026-08-23 — 전수 검수 캠페인(5팀) + 확정 결함 일괄 수리·DK-8 배선 완주·뉴스 2축 보강(수리 13팀 + lead 통합) — DK-10 신설.]**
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
shadow deny 스탬프 파리티 갭·PARTIAL→전역 배지 미전파(판정 사유 있음). 커밋은 owner 지시 대기.

## 직전 커서(2026-08-17)

**[2026-08-17 — 세션 인계 + DK 잔여 일괄 마감(coder 6팀) + 휴장일 세션 오인 실사고 적발·핵심 수리(DK-7 신설).]**
**세션 인계(2026-08-17)**: 전 세션 CLI 가 2026-08-16 23:11 KST PowerShell 도구 호출에서 스톨(결과 미회수
·11h46m 무응답·회생 불가 판정) — 큐에 삼켜진 owner 지시("설계문서 전부 구현·헤지펀드급 완성까지 진행")를
본 세션이 인계. 끊긴 probe 재실행(FHPTJ04040000 = 300행·투자자 전 필드)으로 복구 완료.
**오늘 = 광복절(토) 대체공휴일 = KRX 휴장**(XKRX 실측) — STATUS 의 "월요일 실데이터 실행 커서"는
**8/18(화)로 순연**. 휴장 인지 이원화 실사고(휴장일에 브리핑 4건 오발행·스캔 재스폰 루프)를 적발해
핵심 수리 완료 — 상세 = `flow_V2/PLAN.md` **DK-7**(잔여 인스턴스 열거 포함).
**DK 잔여 일괄 마감(2026-08-17, coder 6팀 병렬 + lead 재검증·실화면 스모크)**: ①DK-1 EVALUATE_SCENARIOS
폐회로 서버측(`POST /api/stock/evaluate_scenarios` 정본 각인·멱등 + 워커 300s 드레인 슬롯·무네트워크 —
잔여 UI 배선) ②DK-2⑤ 분봉 심도(기존 FHKST03010230 페이저 재사용·결측 세션만 백필로 5→20세션 누적·
25콜 상한/분석·TR SSOT 승격·액면분할 기준검사 — probe 실측 120봉/콜) ③DK-4 슬라이스4(고정헤더·게이지는
표기-실물 드리프트로 판명 → 회귀 16건 잠금·계획축 색 4곳 정정 — 실화면 판독 실증) ④DK-5ⓐ 섹터 조인 +
단가 사다리 SSOT 2건 승격(`portfolio_ledger` 표면판독 절·항등 20,016케이스 mismatch 0) ⑤DK-5ⓑ 토스
합산 보류 판정(실보유 ATOM 1주 — 실익 없음) ⑥공시 다이제스트 화면 폐회로 실증(088350 AI 요약 배지
3건 실렌더). 검증 = **전수 pytest 15,191 노드 · 코드 원인 실패 0**(유일 5건 = test_scan_runner 의
실 lock 미격리 — 살아있는 scan_runner 점유가 원인, 격리 CWD 재실행 73건 전건 통과로 확증·SC-0 동형
격리 결함으로 별건 등재) · ruff 전체 클린.
**2차·3차 마감(2026-08-17 밤~08-18 새벽 — 잔여 큐 전량 종결)**: ⑦EVALUATE_SCENARIOS 화면 UI
(평가 버튼·결과 카드·오류 정직 표기 — 실화면 404 경로 실증) ⑧휴장일 잔여 일괄(quote_poll 휴장
폴 0·직전 개장일 산출·강등 산출 수용으로 재스폰 봉합·RVOL dead 게이트 해소·브리핑 non_trading
additive+화면 배지·XKRX 어댑터 trade/shared/kr_calendar 기저 이관) ⑨chart_series by_id retention
스윕(실 dry-run 7,137 중 삭제 0 = 전부 참조/최근 정직 — `--apply` 편입은 owner 판단) ⑩test_scan_runner
실 lock 격리 + conftest tripwire(전수 pytest 환경 5건 소멸) ⑪매매복기 코칭 1차(P3-C C5 — 체결 71건
× 계획 identity 조인 3분류·행동 증거 2종·UNKNOWN 강등 금지 실측 각인). 커밋 = bfedfbd4·5f43bab3·
7a6e1ff1·57b82b16(+docs 4건). KRX 백필 = 00:30 가용 창에서 +102(281→381/세션 415·결측 132는
2025-09~2026-03 연속 구간 — KRX 부분 가용, 결측-0 게이트 루프 재장전 가동 중).
**신 코드 재기동 확인 + 의도적 종료(2026-08-18 01:2x — owner 지시)**: 공식 ensure 로 재기동해
신 코드 스모크 전 항목 통과 — ①`POST /api/stock/evaluate_scenarios` 실 job 생성(정본 identity
각인) → **워커 드레인 terminal(REJECTED — 후보 pin 없는 요청의 설계된 정직 기각) 실증 = 폐회로
전 구간 실가동 관통** ②`plan_review` 실데이터 투영(0/1/70 — 실측 일치) ③brief `non_trading` 키
실존(개장일 False 정확). 확인 후 **owner 지시로 데스크 서버·워커·토스 폴러 전부 종료**(크립토
작업 리소스 우선 — stockbot pythonw 0·포트 9101 해제). retention `--apply` 는 owner 승인으로
워커 데일리 슬롯 편입(desk-retention-apply — 다음 데스크 기동부터 자동).
**KRX 백필 세션-독립화(2026-08-18 낮)**: 24h 감시 루프가 로그인 실패로 소진 — raw probe 로
**KRX 서버측 장애 확정**(로그인 엔드포인트가 자체 에러페이지 HTML 반환·간헐 회복형). owner 지시
("세션 감시 없이")로 감시 루프 제거, 워커 데일리 슬롯 `desk-kr-ohlcv-backfill` 로 이관 — 데스크
기동 시 KST 날짜당 1회 성공까지 재시도(미복구면 콜 1회 비용 exit 1), KRX 복구되는 날 결측
132세션(2025-09~2026-03) 자동 완주. 대체 판정: 스캔·분석의 종목별 봉은 이미 KIS/Naver 폴백으로
KRX 무관 가동, 이 벌크 캐시(횡단면 factor 과거 구간)만 KRX 날짜축 벌크 의존 — KIS 종목축
백필(FHKST03010100 ~2,700종목×2콜≈5,400콜 배치)은 장애 장기화 시 예비 카드로 PLAN 각인.
**잔여 = 장중 실가동 실측 1건**(다음 데스크 기동 시 — 신 코드는 검증 완료 상태로 대기).

## 직전 커서(2026-08-16)

**[2026-08-16 — 대표님 방향 재정의: 데스크 단독 완결(DK 트랙) 최우선 + 전수 진단 5팀 완료 + index.html 은퇴 집행.]**
방향(owner 발화 기준): 러너를 켜지 않아도 데스크 앱 기동만으로 브리핑·종목분석·포폴 등 전 축이 자동
최신화되는 "증권데스크 완벽 구현"이 목표다. 자동매매는 백테스트·스캔전략·시나리오 검증 완전 통과 후
별도 트랙으로만 진행한다. 실행 큐 = `flow_V2/PLAN.md` §2 **DK-1~DK-6**(단독 데이터 플레인 ∥ 봉 정합·깊이
→ 공시·LLM → UI 위계 → 포폴 구성 축 → Windows exe 셸).
진단 확정 사실(5팀 전수 + lead 실코드 재검증): ①봉 부족의 근본 = 스캔이 latest ChartSeries를 283봉
KRX 시리즈로 덮어씀(분석 10종목 중 8종목 회귀·adjusted 무수정/수정 이원화 동반) ②DART 원문 캐시
2,100파일 118MB의 LLM 소비 0(원문→LLM 한 구간만 미배선) ③LLM 프롬프트 헤드룸 실측 216토큰·출력 스키마
강제 비대칭(리서치/포지션=Schema vs 트레이더 플랜=json 모드) ④desk.html 7,836줄 위계 붕괴(카드 제목
11px<본문 13px·`toFixed` 직접 호출 197건·색 문법 모순) ⑤포트폴리오 구성 축(섹터 캡·상관·조합 제안)
미구현 — `portfolio_allocator`가 스스로 "후속" 각인 ⑥`market_ohlcv_history` 실물 14거래일뿐(과거 "620일
백필 완료" 기록과 불일치·삭제 주체 미확인) ⑦2026 거래세 0.20%는 이미 코드 반영 확인(`cost_model.py:56`).
집행: 체크포인트 커밋 `0045d943`(미커밋 142파일 +15.5k줄 전량 보존) → index.html·사문 proto 2종 삭제
커밋, `/` 데스크 셸 컷오버(영향 pytest exit 0·ruff 통과·활성 참조 0). KRX 벌크 백필은 승인대로
재실행했으나 KRX 정보데이터시스템 자체 장애(일요일·로그인 API 비-JSON)로 대기 — 2시간 간격 자동 재시도
(최대 6회) 백그라운드 가동 중, 종목별 Naver 백엔드는 정상. 러너/env/실주문은 변경하지 않았다.
**DK-1·DK-2 1차 슬라이스 구현(2026-08-16)**: DK-2 = latest downgrade 가드 + FHKST03010100
"0:수정주가" 1차출처 확정에 따른 adjusted 라벨 정정(이원화는 라벨 버그였음) + 스캔 차트 deep 재조회
(funnel 420일 불변·랭킹 후보만 1,100일 override — §G 신호 드리프트 금지) + US 일봉 1,000봉.
DK-1 = 전제 정정(enrichment·브리핑 발행은 이미 워커 소유 — SU-5 실측) 후 실결함 수리: 비-enrich
one-shot export(분석 job 6개 호출부)가 시장판 축을 blank 로 되돌리던 것을 직전 관측 승계로 봉합
(`_prior_network_axes`, 네트워크 0 계약 불변). 후속 2건 같은 날 수리: 브리핑 오발행 게이트
(후보 거래일 ≠ 세션 날짜면 skip) + **수급 근본수리**(FHPTJ04040000 = 앵커 TR 인데 구간 호출로
1행만 남던 것 — 공식 명세 확정·양쪽 end 앵커 정정·probe 실측 42행/board, 20일 z-score 창 충족).
잔여 = 분봉 심도(콜예산 재설계 동반)·EVALUATE_SCENARIOS 드레인(inert). 상세 = `flow_V2/PLAN.md` DK 항.
**DK-3① 공시 LLM 다이제스트 코드 완료(2026-08-16, coder 구현 + lead 재검수)**: 원문 캐시→로컬 LLM
요약·키워드 생산자(`filing_digest.py` — Schema 강제·finding_id enum 바인딩·절단 검출·오염 전체폐기·
멱등 캐시·전송 실패 비캐시 재시도), `DisclosureFact.llm_digest` additive 계약, 로더 캐시-only 부착
(분석 경로 LLM 0), capsule 투영(소비자 7곳 수혜), 워커 300s 슬롯(3건/사이클·DART/KIS 무접촉).
전수 pytest(15,085 nodeids) exit 0·ruff 클린. 미검증 = 실 Ollama 가동(실모델 통과율·대형 원문 토큰
실측 — 다음 워커 실가동에서 `filing digest produced/rejected` 로그 확인)·데스크 화면 노출(DK-4).
**DK-3②③④ 완료(2026-08-16, coder 2팀 병렬 + lead 클래스 완결·재검수)**: ②공시 본문 예산 위험도
우선 선별(시간순 절단 폐지·총 시도 ≤12 확정) ③LLM 출력 Schema 강제 전 호출부 통일(trader 계열
enum 바인딩·건수 고정 + brief/report/전략추출/논지초안까지 클래스 전수 — 사후 검증 2중 방어 유지·
prompt revision bump desk v3/us v4·실 Ollama 6스키마 수용 probe) ④투영 재배분(서술형 360자·US
_compact 520자/3행·desk 시트 중요필드 우선 직렬화·fingerprint canonical 불변 테스트 고정).
잔여 실측 = 헤드룸 타이트 배치 fail-closed 빈도·US 배치 수·revision bump 후 첫 캐시 재생성.
**DK-4 슬라이스 1 완료(2026-08-16)**: 카드 제목 위계 복구(88카드+수기 13곳 heading化)·색 3축 분리
(계획선/레벨 토큰 신설·`_theme()` 토큰 판독기·차트 hex 전면 토큰화·범례 색비의존)·단축키 0/- 수리·
sticky 표 헤더(긴 표 자체 스크롤)·스캔 깔때기 스트립·공시 LLM 다이제스트 화면 노출(AI 요약 배지·
키워드 pill — DK-3 "볼 수 있도록" 폐회로). **실화면 브라우저 스모크 통과**(콘솔 에러 0·깔때기
실데이터 2,590→390→163→116 렌더·heading 접근성 트리 확인). **슬라이스 2 완료**(포맷터 SSOT `toFixed` 214→12·의도외 변화 0 스냅숏 증명·`+`부호 통일·NaN 35조합
정직화 + US funnel evidence 영속·데스크 US 깔때기 배선 — 실화면 스모크로 signed 표기 실효 확인).
**슬라이스 3 완료**(Ctrl+K 커맨드 팔레트·최근 종목 칩·수급 사용자 표면 렌더러 신설[결손 발견 —
health 전용이던 market_flows 를 상황판·브리핑에 배선]·집계 기준 정직 라벨·cum 라벨 결함 표시 차단).
**DK-5 슬라이스 1 완료(2026-08-16)**: trader 사실시트에 서버 확정 집중도 블록(INVESTED_ONLY 분모
각인·위반 단정 금지·계약 임계 직접 import·PROMPT_REVISION v4 — 지시-입력 불일치 실재 확인·수리) +
구성 제안 카드(ADVISORY_ONLY·등가중 1/N 근거 각인·주문/원장 쓰기 0 테스트 잠금·구 API 하위호환
실화면 확인). allocator 사이징 캡은 자동매매 트랙으로 명시 분리(§G).
**DK-6 = 이미 구현 완료로 판명(체크박스 드리프트 정정)**: `STOCK-DESK.exe`(13.9MB·8/9 빌드)·
pywebview 셸·StockDesk.bat·Setup/Build 스크립트·WINDOWS.md 실존 — lead 중복 구현 시도분은 발견
즉시 원복. **데스크 재기동 완료(공식 ensure — stale 서버·워커 자동 교체)**: 오늘 DK-1~5 서버측
코드 전부 실가동 진입. 실가동 실측 = `composition_advice` API 탑재(ADVISORY_ONLY·원장 부재 MISSING
정직) · **공시 LLM 다이제스트 66건 전건 PRODUCED·REJECTED 0**(실 qwen2.5:14b 스키마·enum 인용
100% 통과·300s 주기 생산 지속 — DK-3 "실 Ollama 미검증" 잔여 해소). 화면 다이제스트 노출은 신규
분석 revision 부터(로더 부착 설계대로). ⚠ 데스크 서버는 구 코드로 가동 중(화면 자체
경고 배너 표시) — 재기동 시 신 코드 반영(재기동은 owner 앱 재실행 또는 승인).

**(보류 — 러너 재기동 승인 시 유효) 월요일 실데이터 실행 커서(코드 통과와 분리, 실측 전 미확인):**

- **06:30** — scan funnel의 universe→bar→quality→typed→ranked→candidate 수, family별 채택 수,
  `realtime_seed`/coverage/reliability와 자동 분석 준비의 exact/pending/reject 사유를 기록한다.
- **08:30** — `premarket_trader_plan`과 승인 manifest의 active 여부, selected 수, comparison eligible/excluded 수,
  universe fingerprint, 두 arm 멤버십, model·prompt revision·fact/plan fingerprint, prompt bytes,
  candidate/scenario exact join 실패 사유를 대조한다.
- **09:06** — 첫 5분 provider 발화, fresh realtime 승격 수, FULL/PARTIAL/NO_FILL 시도 수, quote age/fidelity,
  승인 없는 entry 0건과 order call 0건을 확인한다. 실제 opening gap·same-clock RVOL·지속 수급은 producer가
  없으면 계속 `UNSUPPORTED`로 기록한다.
- **장마감** — selected/baseline/non-selected 각 book의 청산/미청산 수, gross/net-R, 비용·implementation
  shortfall, MFE/MAE, exit reason, strategy/regime/LLM lineage cohort와 multiple-trial 경고를 확인한다.
  세 arm 구현 여부와 무관하게 적격 청산 표본이 부족해 `comparison_ready=false`인 동안 LLM 증분가치
  판정·promotion은 금지한다.
- **US 다음 세션** — US plan의 pending/evaluated/selected 수와 12개 batch coverage, 세 book의 독립
  state/journal/capital, candidate당 quote 1회 fan-out, last-only fill fidelity를 대조한다. EOD 후보가
  GAP_FOLLOW/INTRADAY_MOMENTUM으로 승격되지 않는지도 별도 확인한다.

## 과거 누적 상태

현재: **[2026-08-04 — ✅ KP-3 관리 루프 완주 + RETARGET 경로 + ✅ 모델-독립 교차검수(대표님 지시 — codex+grok 양 채널, 자체 5회 포함 총 7검수·S0 0건·세 채널이 서로 다른 결함 적중으로 독립성 실증): 합동 수리 22항목 전원 반영(집행 flock+fill_id·심볼 단위 저널 가드·거버너 전축 UNKNOWN fail-closed·단타 gross 게이트 core 합산[보수화 전용 증명]·1주 트림 overshoot 차단·곡선 로드 항등식·XKRX 캘린더·버킷 실보유 스트립). 전수 13,962 통과·데스크 재시작 스모크 OK. 폐회로 = 편입 클릭→목표 원장→드리프트→제안→봇 ON 장중 core shadow 체결→equity→익일 수렴. ✅ sell-down 기각 종결·운용 철학 재정의(공격적 회전) + **SC 선별력 트랙 진행(owner 우선순위 1)**: SC-0 표면 state 결손 수리(관심종목 19건 화면 복구·producer_roots 각인) · SC-1 데이터 기반 완료(일봉 620일 백필 621파일·KIS 마스터 벌크 밸류 provider — 콜 0·2,716종목·오프셋 항등식 확정·NI절단 정직 결측) · SC-2 횡단면 1층 완료+quant 감사 수리 13항목(F1 CA가드 비대칭[-30% 하한가를 분할 오판·패자 소멸 편향] 교정·B/P≡E/P÷ROE 무정보 각인·판정 계약 사전 등록[primary=+21d NEXT_OPEN rank-IC·월 12관측 t≥2]·추정량 rank-IC/5분위 교체·vintage 관통·forward 증발 차단 — 상위 20 중 19개 의심 태그[연환산 외삽·연결매출]로 정직 가시화) · ✅ SC-3 DART 2층 완료(TTM·지배주주 B/P·GP/A 정본 — 상위 100 중 97 등재·콜 117·아티팩트 실해소[다우데이타 E/P 2.70→0.354·B/P 16.9→2.36]·§KP② 정본 가중 1.00·분석 자동 트리거 10건 관통·L2 정본 1위 일동홀딩스·데스크 재기동 반영 확인) · ✅ SC-4 분석 심화(z분해 1층+2층 병기·동종 시총순위·분기 8기 시계열[basis 수리+분기 YoY 전건 None 근본수리]·섹터/테마 흐름) · ✅ SC-5 선별 화면(classification 부활·스크린→분석→편입 2클릭 동선·forward 진행 표시 — 14,176 통과) · ✅ **SC-0 미제 종결**: 스냅샷 오염 범인 = `test_runner._env_file`의 DATA_OBSERVE_DIR 미격리(pytest 전수가 실 스냅샷 덮어씀 — producer_roots 각인이 특정) → env 격리 수리+conftest tripwire(실 스냅샷 바이트 변경 시 해당 테스트 즉시 실패)+스냅샷 복구(관심종목 19건 정상). **SC 선별력 트랙 완주** + ✅ 일일 스크린 launchd(`core.screen` 평일 16:25 one-shot 스모크 관통) + ✅ **KP-5 회전 루프 완주(2026-08-05)**: 5a exit thesis 의무화(편입 폼 목표가·행동·논지·무효화 필수·저널 사건 동봉·rebuild 보존) · 5b 도달 익절 집행(러너 장중 — 절반/전량·**계획 1회 실행+갱신 재무장**[승자 녹임 자가 적발]·상한가 밴드 미적용 증명·회전율 분자 계상·같은 틱 되사기 차단·crash 센서 관통 15케이스) · 5c 성과 리뷰 카드(편입 근거 대비 현재·z-score 재순위 화살표·기한 경과 경고·수익률 표시=사람용[집행 미소비 판정 등재]) · 5d 시드 충전 조언(목표 부족분 산출 3경로). 14,247 통과·데스크 재기동 반영. 잔여 = KP-5⑥ 적립 가속(측정 후)·2-writer TOCTOU(이연 ② 지속) · ✅ **KP-4 잔여 마감(2026-08-05)**: 미장 레일 신설(단축키 9 — 시황 공유카드·US 색 관례 교정·봇 축은 사유 있는 빈 카드)·관측 이력("왜 못 샀나" 한글 통역)·알림 확장(실발화 5건)·**신선도 4단**(276분 stale이 "live"로 뜨던 거짓 정상 수리 — LIVE/FALLBACK/DEGRADED/STALE)·분석 결손 사유 투영·TR지수 서술 정정(막힌 건 TR_ID 아니라 ISCD)·이벤트 캘린더는 소스 부재 실측→3단계 소요 등재. 14,263 통과·데스크 재기동 반영(STALE 4.7h+알림 5건 실표시) · ✅ **SU-1 미장 종목분석 경로 개방(2026-08-05)**: 유니버스 9,688종목 검색(KR/US 배지)·AAPL 실분석 관통(일봉 750봉 BYMD 페이징·15분봉 KEYB·시총 $4.5T USD 슬롯·기술지표·PIT 미완료봉 실증)·미배선 11축 = SU-2/3/4 소유 사유 정직 표시·계정없는 quote 클라이언트 가드 잠금·KR 무회귀(33건 재파싱 OK)·14,344 통과·데스크 재기동 검색 확인 · 잔여 = SU-2 Finnhub(밸류·뉴스)·SU-3 SEC 정본 재무·SU-4 수급·통화 분기 · ✅ **KN AI 지식·두뇌 트랙 완주(2026-08-05)**: KN-0 리포트 인박스(PDF→종목매칭·목표가·Ollama 요약·실물 스모크 KB증권 삼성전자 92,000원)·KN-1 전략 추출+카탈로그 대조(돌파→SWING_BREAKOUT 지목·야간반전→NOVEL·제안 카드)·KN-2 지식베이스+advisor 주입(권한 불변 AST 잠금)·KN-3 두뇌 시각화(SVG 구조도 실배선만·성장곡선·자료실 재배치)·**KN-4 codex+grok 교차검수(S0 0건=주문권한 돌파 없음·오염방어 S1 4건 근본수리: 유니코드 정규화+한글 패러프레이즈+전경로 대칭·우회 10종 검출 과탐 0)** · ✅ QL 시세 2단 폴(관심 60s+활성조회 7s·실가동 20종목)·QP 편입 프리필(목표가 칩·AI 초안) · 실가동이 결함 다수 자가 적발(중국어 자기지시문 오염·백테스트→테스 오매칭·포지션id 폴 거절) · 14,515 통과·데스크 재기동 반영 · 잔여 = 자료실 US·조언 집계원·틱 예산 · ✅ **SU-2 Finnhub + SU-3 SEC 정본 재무 완주(2026-08-05·병렬)**: AAPL 미장 7탭 국장급 — SEC companyfacts 정본(FY2025 매출 $416.2B·순이익 $112B·EPS $7.46·PER 28.6·분기 8기+연간 3기·현금흐름 누적→3개월 차분·F-Score 7·무키 1콜/종목)·Finnhub 무료(PER/PBR/뉴스 12건/투자의견 집계 — probe로 목표가 403 프리미엄 확정·UNSUPPORTED 정직)·producer 소스 우선순위 통합(SEC 정본>Finnhub 폴백)·durable US_AAPL 재무 11기 실적재. 전수 통과·데스크 재기동. 잔여 = SU-4(PBR 정본화[SEC 자기자본]·통화 게이트 일반화·데스크 USD 분기·수급 FINRA/13F/Form4)·SU-3b(공시·사업) · 다음 = SU-4 또는 owner 우선순위 · **회전 루프 실가동 = 대표님 첫 편입(계획 폼) + 봇 ON** · 🔴 owner: 디스크 정리 시급(테스트 중 0바이트 실도달·현 1.6Gi/89%)·data.go.kr 키 재발급·DART 키 교체 → KP-5 회전 루프 → KP-4 잔여 · 🔴 live 게이트: 현금 예약·kill 연동 · 편입 개시는 데스크 클릭 · 🔴 owner 액션: data.go.kr 키 재발급·DART 키 교체·디스크 정리 — Phase 승격은 계속 승인 대기]**

검증 정정(2026-08-06): **SU-5 데스크 시장 데이터 운영 폐쇄** — 러너·데스크 워커의 pre-refresh를
`refresh_desk_market_data` 한 진입점으로 통합하고, 신선한 `quote_poll` mark를 surface에 overlay했다.
KR 시장 투자자 flow·2,470종목/43업종 EOD 수급·종목 공매도, US PRE/CLOSE 자동 스캔, SEC 13F 전체
인덱스(CUSIP 24,790·holding 2,565,189행·submission 9,716건), KR/US 1·5·15분 exact ChartSeries를
실제 생산자→API→화면 경로로 확인했다. CLOSE 후보 당일 20:00 즉시만료 결함은 다음 NYSE 거래일
20:00 만료로 분리하고, 만료된 done marker도 복구 스캔하게 수리했다. 실스캔은 6,164→봉 6,160→
quality 5,933→liquidity 2,570→typed 1,175→후보 25, yfinance stale 196·누락 4로 WARN이다.
005930 `analysis_25e8dd9512cb9c102ecfb6be`는 PER 36.1847085541·BPS 74,632.1491·PBR
3.2023732768·이자보상배율 92.8215166159와 기존 section health를 보존했고, AAPL
`analysis_704abc009d92c1b1ad7fe15c`는 13F/FINRA 등 실축 LIVE·주문 호출 0이다. 분봉은 005930
1,550/313/109, AAPL 1,920/385/129이며 exact API 모두 200·revision 일치다. 세션 표시는 현재 phase
가격 하나와 최근 완료 정규장 종가만 내고 확장장 변화율은 종가 대비다. 2026-08-06 10:25 KST 실측
AAPL은 DAY $312.61, 정규장 종가 $310.99, +0.5209%였다. 전수 pytest는 **14,677 passed·2 skipped·
fail/error 0**, Ruff·compile·JS parse·diff green. 테스트가 실제 워커 daemon 네 개를 띄워 surface와 US
캐시를 오염하던 근본도 daemon starter 격리로 수리해 동일 수집순서와 전수에서 실제 surface 무변경을
증명했다. 데스크 PID 2998·분석 워커 PID 35738, `/desk`·`/api/ops`·`/api/surface`·`/api/us/scan`·
`/api/quotes` 200, 자동매매 runner off다.

검증 정정(2026-08-05): **SU-4/SU-4b 코드·실데이터 폐쇄** — KRW/USD 통화 게이트와 SEC PBR,
FINRA short-interest/RegSHO, raw Form 4 P/S, structured Schedule 13D/G, SEC 실제 자사주·EPS 분모 희석
proxy, 공식 13F bulk CUSIP 집계를 provider→producer→CLI→화면까지 배선했다. 005930/005380 경제값
무회귀 gate와 영향 테스트 605건 통과. AAPL `analysis_3f4aaa3ae60061aa4b2c3998` 실산출은 governance/
short/short_flow/institutional_ownership LIVE, 주문 호출 0이다. 미국 종목별 신용잔고와 KR식 일별
투자자 순매수는 공개 정본 부재로 UNSUPPORTED가 완료 상태이며, 13F를 flow로 가장하지 않는다.
**SU-3b도 폐쇄**: 공용 submissions PIT 정본, SEC 공시 20건, 10-K Item 1 원문 발췌 4건, NASDAQ 동일
산업 USD 시총 `CAP_ONLY` 1/11을 배선했다. 최신 AAPL `analysis_9ac6d105e684864fec35c33d`, 주문 호출 0.
잔여 심화축은 actual/proxy와 등가가 아닌 filing-native 이사회 승인 이벤트와 CB·워런트·RSU 전량
잠재희석이며, 확인 없는 값은 산출하지 않는다.
검증: 14,587 tests collected 중 14,585 passed·2 skipped, ruff/diff/aibrain green. 데스크 PID
72491→5824 재기동, `/desk`·`/api/ops`·`/api/surface` 200, code stale=false, runner off.

- 제품 전체 순서·승격 조건: `PHASES.md`
- Phase 1 열린 작업·검증 게이트: `flow_V2/PLAN.md`
- 상세 근거·작업계약·구현 사실: `flow_V2/<layer>/{plan,README}.md`
- 미장·토스 조회·외부 표면과 자동매매는 별도 후속 트랙이며 현재 Phase를 앞당기지 않는다.
- 구현 전용 상세계획은 `docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md`지만,
  상태와 실행 순서의 권위는 계속 `PHASES.md`와 `flow_V2/PLAN.md`다.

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
