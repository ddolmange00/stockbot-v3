# STOCKBOT V3 — 완료·폐기 기록 압축 인덱스

> 이 파일은 **현재 계획이 아니다.** 제품 순서는 [PHASES.md](../PHASES.md), Phase 1 실행 큐는
> [flow_V2/PLAN.md](../flow_V2/PLAN.md), 구현 사실은 계층별 README가 우선한다.

## 원문 복구

2026-07-19 이전 3,157줄·약 468KB의 verbatim 로그는 Git에 보존돼 있다.

```bash
git show ae6ea9e:docs/phases_archive.md
git log --follow -- docs/phases_archive.md
```

과거 로그의 경로·모델명·완료 수치·작업 우선순위는 당시 스냅샷이다. 현재 코드에서 다시 확인하지
않고 작업 근거로 사용하지 않는다.

## 문서 체계 변천

| 시기 | 당시 구조 | 현재 판정 |
|---|---|---|
| 2026-05~06 | `v3_discord`·`v3_trader`·`engine` 중심 Phase 0~5 | 패키지와 계획 체계 모두 폐기 |
| 2026-06 | SCAN·Track A/B·R-track·P1~P9 캠페인 | 완료·부분완료가 섞인 역사 기록 |
| 2026-07 초 | `trade/` 단일 KR 코어로 이주 | 현재 코드 경계의 출발점 |
| 2026-07-17 | UPGRADE_CAMPAIGN W1~W7 | 구현 로그는 Git/계층 README, 열린 일만 현행 plan으로 이관 |
| 2026-07-19 | Shadow 중심 제품 로드맵 재정의 | `PHASES.md → flow_V2/PLAN.md → layer plan/README` 확정 |

## 2026-07-17 캠페인 결과 요약

아래는 완료 로그의 압축 색인이다. 세부 diff·테스트 결과는 Git 커밋과 현재 코드를 직접 확인한다.

- **W1 Entry:** retest 상태, setup invalidation, 확정 사건, re-intake와 watchlist lane 배선 보강
- **W2 Strategy:** situation·target·leg2·tranche split·style별 stop floor 계약 보강
- **W3 Observe:** provider·coverage·시장 컨텍스트 관측 보강
- **W4 Manage:** stop/partial/time-stop/rescenario와 상황 bias 보강
- **W5 Execute/Infra/Learn:** 파일명 정리, scan runner 분리, deny/attribution 측정 보강
- **W6 Surface:** Shadow R/MFE/MAE·시나리오·퍼널·cohort 표시 보강
- **W7 Runtime:** 부팅·주기 re-intake와 2-lane scenario 흐름 보강

이 캠페인에서 `[x]`였다는 사실은 현재 Phase 1 전체 완료를 뜻하지 않는다. 필수 전략 전체의
producer→consumer→runtime 관통, 평일 실측, 장기 운영, 승격 기준은 `flow_V2/PLAN.md`에서 다시 판정한다.

## 2026-07-19 종결 확인

- AB-0001: OOS 학습·측정 하니스 구 계획 종결
- AB-0008: portfolio allocator 런타임 소비 확인 후 종결
- AB-0009: conviction·watcher intent 차별화 소비 확인 후 종결
- Discord 기능·채널 구성은 제품 Phase 5로 보류
- 과거 intake 10건은 삭제된 패키지 경로를 전제로 해 `superseded` 처리

## 2026-07-19 문서 통합

다음 파일의 현재 유효 내용은 새 SSOT에 병합하고 원본은 삭제했다.

| 삭제한 문서군 | 병합 위치 |
|---|---|
| `flow_V2/00_MASTER_PLAN.md`, `BACKLOG.md`, `UPGRADE_CAMPAIGN.md` | `PHASES.md`, `flow_V2/PLAN.md`, 이 압축 인덱스 |
| 계층별 빈 `goal.md`, `research.md` | 계층 `plan.md`의 목표·근거·완료 조건 |
| strategy 세부 plan 3개 | `flow_V2/strategy/plan.md` |
| entry `design_C1.md` | `flow_V2/entry/plan.md`, `entry/README.md` |
| manage 세부 plan 2개 | `flow_V2/manage/plan.md`, `manage/README.md` |
| `plan_desk_report.md` | observe/entry/manage/learn/surface plan·README |
| `02_external_ideas.md` | 채택 전 후보만 관련 계층 plan의 보류 후보로 압축 |

## 현재로 승계한 미완 영역

정확한 체크박스와 순서는 [flow_V2/PLAN.md](../flow_V2/PLAN.md)가 소유한다.

- SH-1 필수 전략·관리·청산 범위 잠금과 1:1 런타임 추적
- SH-2 provider·limiter·NXT·provenance·호출 예산
- SH-3 시나리오 완전성·사건 발화·평일 실측·미진입 이유·parity
- SH-4 체결 충실도·risk·계획 추가매수·동적 관리·복구
- SH-5 비용 차감 성과·귀인·거절 코호트·prior 환류·정책 경계
- SH-6 장기 무인운영·watchdog·복구·알림·환경·품질 게이트
- SH-7 사전 고정 표본·성과·안정성 승격 기준

## 폐기된 규칙

- 특정 외부 모델이나 특정 명령을 완료의 필수 조건으로 삼는 규칙
- 삭제된 패키지 경로를 현재 구현 대상으로 사용하는 규칙
- Dashboard·Telegram·Discord가 매매 코어와 별도 판단을 만드는 구조
- 코드 존재·정적 등록·테스트 전용 배선을 실제 런타임 완료로 간주하는 판정
- 과거 완료 로그를 현재 backlog로 자동 재등재하는 운영

## archive 유지 규칙

- 새 장문 완료 로그를 이 파일에 verbatim으로 붙이지 않는다.
- 현재 결과는 계층 README, 열린 후속은 계층 plan, 전체 순서는 `PHASES.md`에만 기록한다.
- 세부 실행 증거는 Git diff·테스트 결과·aibrain journal에 남긴다.
- archive는 월별 압축 인덱스 수준만 유지한다.

---

# 이관(2026-08-23, STATUS cursor-cap): 직전 커서 2026-08-17·2026-08-16 verbatim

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

# 이관(2026-09-06, STATUS cursor-cap): 직전 커서 2026-08-04 verbatim

## 직전 커서(2026-08-04)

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

## STATUS 커서 이관 — 2026-09-07 02:0x KST(verbatim, 커서 상한 20,000자 초과로 이관)

> 아래는 `aibrain/state/STATUS.md` '과거 누적 상태'에 있던 2026-09-03·2026-08-27 커서 블록의 원문이다. 당시 스냅샷이며 현재 근거로 쓰지 않는다.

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
