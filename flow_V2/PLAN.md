# flow_V2 — Phase 2 Research Desk 실행 계획

> **지위:** [`PHASES.md`](../PHASES.md) Phase 2의 유일 실행 큐.
> 이 파일은 열린 작업의 순서·완료 게이트·계층별 상세계약 포인터만 소유한다.
> 완료 과정의 장문 로그는 `docs/phases_archive.md`와 git 이력에 남기며 이 파일에 누적하지 않는다.
>
> 사실 대조: 2026-07-30 · `session/shadow-kis-dashboard-hardening-20260722`

## 0. 현재 목표

```text
원천 revision → ScanRunEvidence → CandidateEvidence
             → ScenarioMatchSet(supported/rejected receipt)
             → 동일 identity read projection
```

Phase 1 identity 폐회로 위에서 대표님이 후보를 찾고 종목을 분석해 시나리오와 워치리스트를 관리할 수
있는 Research Desk 구현 게이트를 충족했다. 현재 큐는 다음 Phase 진입 승인 전 인수 증거를 유지한다.
이 정본은 향후 자동매매가 UI 파싱이나 재계산 없이 소비할 machine-readable 계약을 가져야 한다. 자동매매
runner 재기동, Shadow 진입·성과 수집과 주문 경로는 Phase 2의 완료 조건이 아니다.

## 1. 현재 검증된 기준선

### 완료로 인정

- 단일 진입점 `trade.infra.runner`
- 기본 `TRADE_MODE=shadow`; Shadow 경로는 주문 client를 만들지 않음
- in-process 스캔 → candidate/scenario queue → observe loop 재적재
- Shadow 포지션·HWM·손익·trade event 영속
- live/shadow가 다수의 strategy/risk/manage 순수 계약을 공유
- surface snapshot과 Dashboard read-only consumer 기반
- 후보 순위 의미 교정(2026-08-01 curses terminal Desk는 은퇴 — Desk 표면은 웹 `dashboard/` 단일)

### 완료로 인정하지 않음

- 코드에만 존재하고 producer/consumer가 실제 조립되지 않은 provider·전략
- 평일 실데이터 응답을 확인하지 않은 KIS/시장 microstructure 기능
- 테스트 픽스처만 통과한 체결·관리 동작
- 비용·표본·시장 국면을 정의하지 않은 단기 수익
- Dashboard/Discord에만 존재하고 매매 코어가 소비하지 않는 설명
- UI가 별도 계산한 분석·시나리오 또는 candidate/scenario identity가 끊긴 projection

## 2. 현재 Research 데이터 작업 큐

상태: `[ ]` 미착수 · `[~]` 진행/실측 대기 · `[x]` 완료. 완료 여부는 코드·테스트·실런타임
증거를 함께 확인한 뒤 바꾼다.

### RD-0 — 실행 기준선과 경계 잠금

- [x] **RD-0.1 기존 Desk diff 검증:** 후보 `selection_rank/display_rank/candidate_origin`과 9-page
  read-only Desk 변경의 영향 테스트·경계 테스트·문서 게이트를 통과했다.
- [x] **RD-0.2 운영 경계:** 상주 runner 중지는 대표님이 의도한 상태다. Phase 1 인수는 one-shot 또는
  오프라인 fixture로 수행하며 env·launchd·kill·실주문·자동매매 재기동을 요구하지 않는다.
- [x] **RD-0.3 surface 역의존 금지:** Desk 표면이 scan orchestration, broker/order/risk/position mutation,
  runner를 import하지 못하는 기계적 경계 테스트를 고정한다. 2026-08-01 curses Desk(`surface/desk/`) 삭제로
  이 가드는 웹 Desk(`dashboard/`) 기준으로 재조준했다(코어↛표면·스냅샷 reader 단일 소유·프로세스
  시그널 금지). 2026-08-01 대표님 지시로 런처 계약을 재정의: 앱 실행 시 러너를 restart_bot.sh 위임
  1곳으로만 보장 기동하고(직접 spawn 0·종료 능력 0·자동매매 기본 OFF·주문 env 무접촉) 그 5항을
  `tests/unit/test_process_boundary.py`가 기계 검증한다.

### RD-1 — ScanRunEvidence와 CandidateEvidence 정본

- [x] **RD-1.1 타입 계약:** scan run ID, profile, PIT cutoff, universe/filter/scout/candidate count,
  provider source/as-of/health/coverage/latency/reject count를 갖는 immutable `ScanRunEvidence`를 정의한다.
- [x] **RD-1.2 후보 계약:** candidate ID, scan run ID, selection/display rank, origin, feature/bar/fundamental/
  disclosure revisions, missing capabilities와 reject provenance를 갖는 `CandidateEvidence`를 정의한다.
- [x] **RD-1.3 producer 배선:** `scan_orchestrator.py`와 `candidate_writer.py`가 identity를 생성해 파일,
  scenario `candidate_view`, surface와 Desk typed projection까지 같은 ID를 보존한다.
- [x] **RD-1.4 재현 fixture:** 같은 run을 재생하면 identity와 reject receipt가 같고 일부 provider 실패가
  정상 candidate를 빈 목록으로 덮지 않는 오프라인 끝→끝 테스트를 추가한다.

### RD-2 — CandidateEvidence에서 ScenarioMatchSet 전수 대응

- [x] **RD-2.1 복수 scenario 정규화:** 후보×지원 playbook마다 독립 `scenario_id/revision`과 strategy
  lineage를 만들고 primary 하나만 영속하는 현행 비대칭을 제거한다.
- [x] **RD-2.2 전수 receipt:** 모든 후보×지원 playbook이 `SUPPORTED` 또는 `REJECTED(reason/evidence)`
  정확히 하나로 귀결되며 conversion/skip 단순 집계만 남기지 않는다.
- [x] **RD-2.3 자동매매 호환 계약:** confirmation/invalidation/timeout predicate, entry/stop/target,
  leg plan, expiry와 freshness requirement를 machine-readable로 직렬화하고 round-trip·필수필드 결측 거부를
  검증한다. ARM·RiskGate·주문 실행은 Phase 4까지 하지 않는다.
- [x] **RD-2.4 read projection:** Desk는 같은 candidate/scenario/evidence identity와 탈락 근거를 읽으며
  자체 전략 판단·좌표·점수를 만들지 않는다.

### RD-3 — Phase 1 인수

- [x] **RD-3.1 AUTO OFF 폐회로:** one-shot 또는 fixture에서 scan→candidate→scenario match→Desk 조회가
  끝→끝 동작하고 child process·busy polling·order capability를 남기지 않는다.
- [x] **RD-3.2 품질 게이트:** 영향 테스트, `test_process_boundary`, 관련 aibrain gate, `git diff --check`를
  통과하고 실행하지 않은 live probe는 완료 증거로 쓰지 않는다.
- [x] **RD-3.3 Phase 2 승격:** 위 증거와 대표님 승인 뒤에만 종목분석·차트·워치리스트 구현을 현재 큐로
  승격한다.

### RD-4 — CompanyAnalysis와 차트 정본

- [x] **RD-4.1 분석 계약:** 기업 정체성·사업·재무 3표·공시·가격·수급·뉴스를 section별
  source/as-of/revision/health와 함께 갖는 immutable `CompanyAnalysis`를 실패 테스트로 정의한다.
- [x] **RD-4.2 provider 정규화:** 기존 KIS 재무 원본과 DART 회사·재무 원천을 기간·통화·연결/별도·coverage가
  보존되는 공통 계약으로 정규화하며, 원천 실패를 추정값으로 덮지 않는다. KIS 연간 5종과 DART
  `company.json`/전체재무 parser·cache, 자본금·coverage·proxy 명시, provider 예외를 섹션별 `BROKEN`으로
  격리하는 one-shot producer와 atomic store, DART 사업보고서 본문 근거, Naver news, KIS 수급·업종·시총
  source adapter를 완료했다. 검증되지 않은 DART 산업코드 한글명과 수급 절대단위는 합성하지 않는다.
- [x] **RD-4.3 요약/전체 화면:** 빠른 요약과 전체 6-tab 분석은 같은 analysis revision의 순수 projection이며
  provider 재호출·별도 점수·매매 좌표 생성을 금지한다. per-symbol atomic store와 손상 sibling 격리,
  `Enter/D/S/P/C` 상세 의미 분리 및 `D → Esc → 업무요약 → Esc → 목록` 키 경계를 검증했다.
- [x] **RD-4.4 차트 parity:** 분석과 자동판단이 참조한 bar revision을 `ChartSeries.bar_set_id`로 고정하고
  terminal/Web overlay가 같은 scenario/position identity를 읽게 한다.
- [x] **RD-4.5 명시적 시나리오 평가:** 후보 여부와 무관하게 exact CompanyAnalysis에서
  `EVALUATE_SCENARIOS` job을 저장한다. 후보 ID가 있으면 durable candidate를 ID로만 찾고 기존 matcher를
  재사용하며, 필수 evidence가 없으면 좌표 없이 `REJECTED/missing_capabilities`를 영속한다. job 손상은
  sibling별로 격리하고 worker 완료 직후 네트워크 없는 surface refresh와 Desk HOME 결과 조회를 제공한다.

### RD-5 — 워치리스트 폐회로

- [x] 등록·제거·메모·분류 request를 durable `PENDING → APPLIED|REJECTED|DROPPED` receipt로 처리하고
  membership 변경과 scenario 평가·ARM을 분리한다.
- [x] 후보·워치리스트뿐 아니라 `/`로 연 비후보 CompanyAnalysis에서도 analysis/workspace identity만으로
  등록할 수 있고, 재시작 후 terminal receipt와 새 surface revision으로 결과를 확인한다.
- [x] 자동·수동 등록과 stale/block-risk/scenario-abort/수동 제거의 durable 날짜·사유·최초 provenance를
  가격 없는 `watchlist_transition_events`로 투영한다. inactive row는 현재 목록에서 숨겨도 제거 사실은
  보존하며 MarketBrief는 자기 session date의 사건만 읽는다.

### RD-6 — 증거 기반 KR 브리핑

- [x] 공통 `MarketBrief` identity와 장전·장중·장마감 별도 섹션, 장중 sequence 보존, Desk local tab을
  구현했다.
- [x] durable candidate/scenario transition·result와 watchlist 등록·제거 사건을 장중 변화 및 장마감 결과로
  연결하고 source snapshot identity·사유·provenance를 보존한다.
- [x] 장중 수급 capability는 board context provider의 실제 `kis|krx` 선택과 winning series 마지막 완료
  거래일을 `flow_source/flow_asof_session`으로 영속한다. Surface `market_flows`와 briefing `flows`는 두
  근거가 모두 있을 때만 유효하며 결손은 `UNSUPPORTED`, 오래된 후보 근거는 `STALE`로 검증한다.
- [x] **AUTO OFF Research Desk 통합 인수:** durable candidate file·CompanyAnalysis·watchlist membership·
  복수 ScenarioEvaluation을 한 fixture에서 실제 surface export와 Desk reader로 관통한다. runtime manifest와
  주문 capability 없이 후보 1·워치 1·AUTO 2·PREMARKET brief가 즉시 읽히며 order producer를 호출하지 않는다.
- [x] one-shot export는 structured brief archive를 먼저 닫고 갱신 catalog를 같은 atomic surface에 넣는다.
  brief source digest는 embedded archive를 제외한 research-data cut을 사용하고 surface finalize는 멱등이다.

### RD-7 — ownership 분리 Position Review 오프라인 인수

- [x] 동일 종목의 `BOT_SHADOW`와 `MANUAL_EXTERNAL`을 별도 position ID·현재가·실제 평균진입가·원
  시나리오·execution authority로 끝→끝 투영하고, 실행 원장인 `positions.rows`에는 bot lane만 유지한다.
- [x] POSITIONS 목록과 양쪽 상세를 실제 Desk renderer로 캡처했다. bot 상세는 pin된 원 시나리오를,
  manual 상세는 `MISSING` 원 시나리오와 operator thesis 및 `ADVISORY_ONLY` 제안만 표시한다.
  증거: [`docs/superpowers/evidence/2026-07-30-position-review-acceptance/`](../docs/superpowers/evidence/2026-07-30-position-review-acceptance/)
- [x] 이 무네트워크 fixture를 Phase 2 Workstation 게이트로 고정하고, 실제 Toss OAuth holdings probe와
  운영 채택은 아래 Phase 3 별도 승인 게이트에 남긴다.

### P3-B 사전 구현 — 토스 수동포지션 격리 조회 (Phase 승격 아님)

- [x] 공식 OpenAPI 1.2.5 accounts/holdings GET-only client·Decimal 계약·계좌 pseudonym·receipt-first diff와
  `MANUAL_EXTERNAL/ADVISORY_ONLY` PositionReview를 무네트워크 fixture로 고정했다.
- [x] 전용 `0600` env·salt와 정확한 OAuth 키 두 개만 허용하는 one-shot producer를 runner·surface·주문 graph와
  분리했다. 실패 attempt도 method/path·rate header·last snapshot identity만 redacted receipt로 남기며 마지막
  유효 snapshot을 교체하지 않는다. secret은 symlink를 거부하고 same-fd `O_NOFOLLOW`·regular-file·owner·
  mode·size를 검증하며, 출력 경로 write probe와 `STARTED → COMMITTING → terminal` attempt receipt를
  네트워크/commit 경계에 둔다. 금지 endpoint는 event/snapshot commit 전에 typed isolation으로 차단한다.
- [x] credential-free Desk refresh와 `[M]` 로컬 thesis/strategy/stop/target/horizon UPSERT·DELETE audit를
  연결했다. BOT row는 거부하고 손상·중복 history는 fail-loud하며, 손상 상태는
  `ANNOTATION_STORE_BROKEN`·`REVIEW/BLOCKED`로 Desk에 숨김없이 투영한다. canonical launcher는 bot-off에서
  즉시 재투영하되 network enrichment와 MarketBrief archive를 끈다. stale snapshot을 writer 증거로 쓰지
  않고 공용 nonblocking lock 안에서 현재 heartbeat를 확인하며, runner는 같은 lock의 blocking writer다.
- [ ] 대표님 승인 아래 전용 OAuth env·등록 IP를 확인하고 제한 holdings probe, stale 전환, 주문 endpoint 0건,
  스케줄 설치·운영 채택을 실증한다. 이 항목 전에는 Phase 3 완료나 live 연결로 판정하지 않는다.

### P3-C — 토스 조회 데스크 로드 · 주문내역 · 로컬 성과/성향 (자동매매 아님)

> 2026-08-14 조사. 공식 명세 [OpenAPI 1.2.14](https://openapi.tossinvest.com/openapi-docs/latest/openapi.json)
> · [overview](https://openapi.tossinvest.com/openapi-docs/overview.md). 상세 계약 =
> [`infra/plan.md`](infra/plan.md) P3-C.

대표님 의도: 앱을 켜면 토스 보유가 로드되고, 매매 기록·일/주/월/년 수익률·성장 곡선·성향/충동
판정을 본다. **주문 생성·정정·취소·조건주문은 금지.** 섀도우 자동매매와 계좌를 섞지 않는다.

**공식 API가 주는 것 (계좌 컨텍스트)**

- `GET /api/v1/accounts` · `GET /api/v1/holdings` — 이미 클라이언트 있음. 현재 보유, 평가금액,
  누적손익, **당일 손익만**.
- `GET /api/v1/orders?status=OPEN|CLOSED` · `GET /api/v1/orders/{orderId}` — **매매 기록의 정본**.
  CLOSED는 from/to·cursor 페이징, 체결수량·평균가·수수료·세금·filledAt.
- `GET /api/v1/buying-power` · `sellable-quantity` · `commissions` — 현금 매수가능·매도가능·수수료.

**공식 API가 안 주는 것**

- 입출금/현금원장, 주·월·년 수익률 시계열, NAV 히스토리, “왜 샀는지”.
- `GET /api/v1/trades`는 **시장 체결 테이프**이지 내 주문 내역이 아니다.

**권장 구현 순서 (2026-08-14 대표님 정정: 기동 1회만이면 장중 매수가 안 보임)**

- [x] **C0 정책:** 대시보드에 토스 키 금지. POST/DELETE 주문 금지. 국장+미장 한 목록.
      가용 현금 = `buying-power`. 주·월·년은 오늘부터 로컬 축적. 종목 정본은 분석 캐시,
      실시간만 다시 읽는다. 매수 점수는 첫 관측 시 동결.
- [x] **C1** 격리 폴러: 기동 + 장중 ~90초 + `[7] 보유 맞추기` 마커. 키 없으면 NOT_WIRED.
      NEW/INCREASED → 분석 job. 화면 현재가·수익률은 KIS `quote_poll`(보유 60초, 내 계좌 화면 7초).
      토스 폴은 수량·평단·현금 정본.
- [x] **C2** `buying-power` + GET `/orders` OPEN/CLOSED. 보유 카드 + 체결 목록. POST/수정/취소 0.
- [x] **C3** 성공 sync마다 일별 표본. 주/월/년은 표본이 창 시작일과 오늘을 덮을 때만, 아니면 INSUFFICIENT.
- [x] **C4** 매수 SWING 점수 첫 분석에서 동결 + 현재 점수 병기 + 물타기/손익 국면 칩(`ADVISORY_ONLY`).
      스타일은 분석/논지가 매수 이전이면 PLANNED, 아니면 UNKNOWN(급변 추정 금지).
- [x] **C5 매매복기 코칭 1차 슬라이스** (설계 2.21.8 잔여 갭 · 2026-08-18): 체결 1건 × 당시 저장된
      계획 근거를 exact identity 로 조인하는 판독 전용 producer
      (`trade/application/trade_plan_review.py` — 쓰기 0·네트워크 0). 3분류 =
      `PLANNED`(그 시장 세션 날짜의 후보 파일 `candidate_id`+`scan_run_id` 또는 시나리오 큐
      `scenario_id` 실존) / `UNPLANNED`(근거는 있는데 그 종목이 없음 = 화면 `계획 근거 미확인`) /
      `UNKNOWN`(그날 근거 산출 자체가 없음 — 미계획으로 강등 금지). 세션 날짜는 시장별 거래소
      시간대(KR=Asia/Seoul · US=America/New_York)라 22:30 이후 미장 체결이 하루 뒤 파일을 찾지
      않는다. 행동 증거는 검증 가능한 2종만: `CHASE_BUY`(당일 일봉 시가 대비 +3% 이상 매수) ·
      `HELD_BELOW_STOP`(시나리오 stop 아래 종가 뒤 매도 없음) — 근거 일봉이 없으면
      `UNSUPPORTED`(0%·CLEAR 강등 금지), 성격 서술 없이 집계 카운트만. 투영 = 토스 lane 하위
      `plan_review`(additive · `order_history`/`orders` 무변경), 화면 = 내 계좌 `체결 기록` 아래
      `계획 준수 복기` 소절(집계 배지 + 행별 판정·근거 id·행동 증거 태그).
      실데이터 실측(2026-08-18 · 체결 71건 판독, 쓰기 0): PLANNED 0 / UNPLANNED 1(ATOM
      2026-08-14 — 그날 미장 후보 25종에 없음) / UNKNOWN 70(당시 후보 산출 미보존).
      추격매수 판정 = 매수 41건 중 2건만 판정 가능(둘 다 CLEAR)·39건 `UNSUPPORTED`(일봉 미보존).
      잔여 = 과거 체결 구간의 후보·시나리오 산출이 없어 표본이 거의 UNKNOWN 이다 —
      판정률은 앞으로의 체결이 쌓여야 오른다(코드가 아니라 데이터 축적 문제).

### RD-8 — 데스크 실사용 심화 웨이브 (대표님 직접 지시 2026-08-01~02)

> 목표(owner 발화): *"진짜 하나의 데스크탑 프로그램처럼"* · *"raoni보다 훨씬 디테일하게 종목 정보 최대한
> 많이"* · *"24시간 계속 뭔가를 시킬 필요 없이 최적화"*. 소싱 확정 사실 전체 = 세션 스크래치
> `sourcing_report_draft.md`(KIS TR·무키 API·robots 금지 목록 — 이관 시 이 절이 요지 SSOT).

- [x] **RD-8.1 데스크 UI 전면 재구축**: 브리핑=랜딩(KPI 지수 스트립·세션 칩·한줄 시황), 카드 그리드,
  순수 Canvas 차트(CDN 0) + 매물대·레벨 오버레이 + 볼륨 프로파일 + TF 셀렉터(일/주/월 리샘플),
  6-tab 리포트, 시나리오 카드. curses TUI 은퇴(웹 단일화·`[M]` 웹 이관 — infra/README 참조).
- [x] **RD-8.2 평단→대응 자동화**: 입력=평단·수량뿐, `suggest_position_plan`이 시나리오>구조 지지·저항
  −0.4×ATR>2×ATR 폴백으로 손절·목표 산출 + 추세 컨텍스트 + 한국어 행동 지시문(직접 지정=고급 override).
- [x] **RD-8.3 앱=봇 라이프사이클**: `stock_desk.py --ensure`가 러너 보장 기동(restart_bot.sh 위임 1곳·
  종료 능력 0·process_boundary 가드 재정의), 자동매매 ON/OFF=entry_pause 데스크 토글(기본 OFF).
- [x] **RD-8.4 세션 인지 절전**: `idle_policy.py`(kr_active 현행/us_only/all_closed 120s·LLM 보류) —
  주말 CPU 36.4%→0.0% 실측. XKRX 휴장 캘린더 보강(exchange-calendars, 대표님 승인 2026-08-02).
- [x] **RD-8.5 일봉 750봉(3.08년)**: `FHKST03010100` 페이징 실측(100행 캡·end−1D 커서) →
  분석 경로 750봉·주봉 161·월봉 37. 분봉 TR `FHKST03010230`(일별 1분봉·1년 소급) 실측만(미배선).
- [x] **RD-8.6 Wave 1 종목 3축**: 컨센서스(`FHKST663300C0/663400C0` — 22개사 목표가·의견·발표일 괴리),
  수급 기관분해(`FHPTJ04160001` — 연기금/투신/사모···+외국인 등록/비등록), 공매도·대차
  (`FHPST04830000`+`HHPST074500C0`) → CompanyAnalysis 3섹션 + 데스크 컨센서스 탭·수급 표.
  분석 1건=KIS 15콜 계약 고정. 추정실적 TR은 행 라벨 부재로 보류(무근거 라벨 금지).
- [x] **RD-8.7 Wave 2 야간 축 (2026-08-02 완료)**: `kr_night_live` 섹션(`night_market.py`) — 야간선물
  `CM`+`A01609` 실호출 확정(세션 밖에도 마지막 야간 종가 반환·기준가 `futs_sdpr`=T+1 기준가 검증·만기
  규칙 KIS 대조), 토큰화 perp(바이낸스 1차·HL 교차 0.2%)·GDR(SMSN.IL 비율 25) 정규장 종가 대비 환산,
  공포·탐욕 5축 합성(재료·점수 전량 투영·블랙박스 금지). 데스크 브리핑 "지금 시장 — 야간"·"야간 시세"
  카드 배선·실데이터 렌더 검증. 구 `101W09` 오염 서술 정정(kis_index_realtime·probe 헤더).
  잔여: 현대차 로컬 종가 부재(분석 1회 시 자동)·±3% 고정 스케일은 표본 축적 후 백분위 보정.
- [x] **RD-8.8 Wave 3 파생 지표+15분봉 (2026-08-02 완료)**: `derived_metrics` 섹션 — 전고점 낙폭
  (750봉 창 명시·peak_scope=LOOKBACK_WINDOW), 우선주 괴리(마스터 이름규칙+코드 5자리 2축 탐지·1콜),
  시총(섹터 순위는 마스터에 금액 없어 미지원 정직). 15분봉 = `FHKST03010230` 날짜 인지 페이저(요청일
  미달 시 전일 행 채움 함정 실측·수정) → 최근 5거래일 133봉·하루 4콜 계약·OHLC 일봉 5일 전수 일치·
  PIT 완료봉만 방출. `interval=15m` 차트 라우트+데스크 TF 활성. 시총역전 시계열=주식수 시계열 부재로
  보류(근사 금지) · 4시간봉=장 구조상 무의미로 미제공. 잔여: 15분 합계가 일봉 대비 0.974~0.990
  (시간외 단일가 포함 여부 미검증).
- [~] **RD-8.9 pykrx 잔존 제거 (2026-08-02 — 대체 가능한 축 전부 이관)**: KRX 공지(2026-06-01) 비공식
  라이브러리 금지. **이관 완료** ①종목명 해소 = `dashboard/ticker_names.py`(TickerNameResolver)·
  `naver_news`(스캔 뉴스) → **KIS 종목 마스터 캐시**(`data/state/kis_sector_master.json`) 직독. 대시보드는
  `UniverseReader` 와 같은 파일을 공유(소스 통일·네트워크 0·백그라운드 스레드 0). `fdr_krx_data_cache`
  는 불필요해 미사용(로컬 마스터로 충분). ②수급 폴백 제거 = 종목별(`KisThenKrxSupplyFlowProvider`·
  `KrxSupplyFlowProvider` 삭제)·시장 board(`krx_board_context` 폴백 삭제) → KIS `FHKST01010900`/
  `FHPTJ04040000` 단일 소스. KIS 자격증명 부재 = provider `None`·`blank_reasons` 사유(정직 실패 —
  폴백은 켜지는 순간이 위반이므로 죽은 안전망으로 두지 않는다). 소비처 0이 된 `krx_investor_flow`
  모듈·테스트 삭제, `probe_krx_supply_short.py` 는 공매도 전용으로 축소(→ 2026-09-03 KRX MDC 폐기로 스크립트 삭제됨).
  **잔존(제거 불가·의도)** = 공매도 **잔고**(KIS 동등 TR 미발견·2026-08-02 재확인) · 일봉/유니버스/
  RS/팩터/breadth/섹터 수치축(KRX 가 1차·KIS 는 폴백이며 등락률·시총 프레임 대체 불가) · 그 경로의
  MDC 로그인(`krx_session`) · import 부작용 관리(runner·verdict_runner) · `probe_krx_auth.py`.
  따라서 pyproject `pykrx` 선언은 **유지**하고 주석에 축별 존치 근거를 명시했다. 재발 방지 =
  `tests/unit/test_pykrx_containment.py`(import 허용목록 동결 + 표면 0 + 이관분 실행토큰 0).
- [x] **RD-8.10 잔여 결함 (2026-08-02 전 항목 해소)**:
  ~~[M] 재투영 PENDING_PRODUCER~~ → RD-8.3 앱=봇 상시 가동으로 **export 주기(장중 10s/절전 60s) 내 자동
  반영**(`surface_export.py:3316` attach 경로 확인 — 별도 배선 불요).
  ~~`_trade_timeline` lanes 중복~~ → rows/lanes 중복 제거 + raw `events`는 표면 소비자 0(전수 grep)이라
  투영 제외(durable 원장 보존·무결성 요약·`events_projection` 마커 유지). 실측 positions 9,235,055 B →
  6,441 B · **스냅샷 15,232,778 B → 5,554,383 B(-63.5%, 재기동 후 on-disk 재확인)**.
  ~~구 분석 종목 재분석~~ → 전 11종목 일괄 재분석 완료(750봉·15분봉·컨센서스·수급분해·공매도/대차·파생
  전부 채움 — derived 완비 11/11 실측). 잔여 관측 2건 중 **뉴스 종목명 마스터 전환 장중 실발화 =
  확인 완료(2026-08-03 월요일 12:5x, 라이브 조립 경로 `build_news_provider` 그대로)**: 삼성전자
  기사 29/100건·소프트센우(우선주 이름 해소) 39/100건 — 이름 해소·관련성 필터·enum drop 전부 작동.
  남은 관측 1건(수급 KIS 단일 실패점 로그)은 RD-8.9 항 승계 유지.

- [ ] **RD-8.11 다음 데이터 축 후보 (KIS 카탈로그 334 API 전수 수색 2026-08-02 — 전부 보유 키·실존 확인)**:
  ①**신용잔고 일별추이**(`daily_credit_balance` — 빚투 레버리지 과열 축, raoni에도 없음) ②ETF NAV·
  괴리율(`etf_nav_trend`·`nav_comparison_trend`) ③배당일정(`ksdinfo_dividend`)·배당률 상위 ④체결강도
  상위(`volume_power`) ⑤우선주 괴리율 상위 공식 TR(`prefer_disparate_ratio` — 자체 계산 교차검증용).
  **부재 확정**(카탈로그에 없음 — pykrx 잔존 근거 재검증): 공매도 잔고·외국인 보유율/소진율.

- [x] **RD-8.12 컨센서스 정직화 + LLM 월가 조언 (2026-08-02 — 대표님 질책 2건 근본 수리)**:
  ①319400 사고("10,000·-53%·6개사"의 실체 = 낡은 목표가 2건 평균) → `summarize_consensus_targets`
  (180일 최신성 창·target_firm_count 분리·targets_stale 계약 강제) + 데스크 활성/낡음 정직 배너.
  ②"평단>목표인데 보유하라" 맹점 → `TARGET_BELOW_BREAKEVEN` + 회복 수학(pnl_at_target·breakeven 필요
  상승률) + 화면 회복 불능 경고. ③`position_advisor.py` — 평단·수량+종목 전 데이터를 fact sheet로
  로컬 LLM(qwen 14b)에 넣어 **월가 데스크 형식 고정 스키마 조언**(verdict 6종·확신·포지션수학·가격
  조건부 전략·무효화·체크포인트) 생성. 산수=시스템·해석=LLM, 수치 대조 플래그·캐시 지문·`POST /api/position/manual/advice`·데스크 조언 카드.
  **v3 개정(대표님 "필터 없는 조언" 지시)**: 필터 전면 폐기→⚠ doctrine_notes 표기(내용 삭제 0),
  물타기 판단 필수 필드(stance YES_NOW/YES_AT_LEVEL/NO/CONDITIONAL+계획), 손절 조정 제안 필드.
  실증 068270: "손절을 175,600 바로 위로 타이트하게 올려 -7.58% 이내로 묶어라". 근본 결함 2건 동시
  수리: Ollama num_ctx 조용한 절단(입력 잘린 채 그럴듯한 답 — 90% 초과 시 폐기·해석 브리핑도 동일
  수리)·프롬프트 예시 숫자 오염.
  실증: 319400(-37% 물림) → REDUCE 확신4 "목표 도달해도 -35.15%"(153s·캐시 후 즉시). 전 종목 재분석
  일괄 제출로 구 요약 소거. 잔여: 14b 응답 얇음 경향(risks 2건)·87~153s/건.

- [x] **RD-8.13 헤지펀드 6축 (2026-08-02 — owner "최고급 종목분석" 지시, 정의→조사→probe-first→구현)**:
  ①PBR/BPS 자체 산출(`lstn_stcn` 기수신 응답 파싱·KIS pbr은 교차검증 플래그만·±10% mismatch 노출 —
  005930 3.52x vs KIS 4.1 = 산출기준 상이 플래그) ②Piotroski F-Score 리포트 투영(스캐너와 단일
  게이트·컴포넌트 9칩 — 005930 7/9) ③DART 지배구조·희석 이벤트(elestock·majorstock·자사주·CB/BW/유증
  — probe가 스펙 2건 정정: rcept_dt 하이픈·주요사항보고엔 rcept_dt 없음. 005930 내부자 30·5% 20·자사주
  14건) ④순차입금·이자보상(account_nm 폴백 — 005930 순현금 101.8조) ⑤베타·변동성(날짜 교집합 정렬 —
  β1.31·실현변동성 111%) ⑥신용잔고(FHPST04760000 재probe — **구 provider가 공여율을 잔고율로 오독하던
  결함 실측 수리**·주식수 기준 교체·T+2 라벨). 분석 1건 = KIS 16콜(+15분봉 20)+DART 7콜(캐시 시 0) 계약.
  데스크 배선: 요약 PBR/F-score·재무 Piotroski 칩+순현금·공시 탭 지배구조 4블록·가격수급 베타/신용잔고.
  🔴 **DART_API_KEY 로그 노출 발견(probe httpx INFO) → 억제 3중 배선(dart_client 모듈 차원) — 키 교체는
  owner 액션**(env 접근 훅 차단·제가 못 함).
- [x] **RD-8.14 ECOS 매크로 축 (2026-08-02)**: owner 키 발급 → lead가 지표 9종 코드 실검증(기준금리
  722Y001·국고 817Y002·환율 731Y001·M2 신코드 161Y005/BBHS00·CPI/근원·BSI·선행지수 — 인터넷의 오염
  매핑 다수 기각) → `ecos_macro.py`+`macro_kr` 섹션(신원 가드 STAT/ITEM echo 대조·예산 20s·
  NOT_CONFIGURED 캐시 금지) + 데스크 매크로 카드(스파크라인). 라이브 실증: 9지표 전부 OBSERVED·
  스프레드 0.503%p·CPI YoY 3.16%. 관세청 순별 수출 축 = **키 발급·첫 라이브 콜 검증·desk 배선까지
  완료(2026-08-03 owner 키 주입 직후)**: 4 서비스 전부 `resultCode=00` 실확정 — priodMon=YYYYMM(파서
  교차검증 수리)·priodDt=**누적** 범위 문자열(`01~10`/`01~20`/`01~<말일>` — 배율 3.22·단조 1.00 실측)·
  접두사 전 데이터셋 `item`·00=총계(품목/국가 값 일치)·라벨 승격(수출국가 4+총계 CONFIRMED). 헤드라인
  실값 = **반도체 수출 2026-07 411.7억$·YoY +176.3%**(수출 전체 +62.9%). fixture LIVE 교체
  (`customs_tenday_export_item_live.xml`)·desk `customsCard` 신설(매크로 카드 옆·강등 2경로·node 실렌더
  검증)·테스트 39건. ⚠️ 보안: 첫 probe에서 httpx INFO가 키 포함 URL을 세션 출력에 노출(음소거 누락) →
  customs·ecos 모듈 음소거 수리(클래스 전수 스캔·dart는 기존 보유). **owner: data.go.kr 키 재발급 권고**
  (노출 키 폐기 — 재발급 후 env 교체만, 코드 무변경). 잠재(§3-J): 윤년 2월 슬롯 토큰(01~29 vs 01~28)
  불일치 시 그 구간 YoY만 정직하게 빔 — 2028-02 실확인.
- [x] **RD-8.15 장전 LLM 트레이더 제안 계층 + US Desk 운용 표면 (2026-08-09)**:
  예약 PREMARKET 스캔 성공 뒤 최신 surface를 고정해 로컬 LLM이 카탈로그에 이미 존재하는 exact
  `scenario_id/symbol/strategy_id/playbook`만 선별하고, 진입대·손절·목표·유효기한·evidence revision을
  `premarket_trader_plan.v1`에 각인한다. 산출 권한은 `PROPOSAL_ONLY`, `eligible_for_live=false`,
  `order_calls=0`; 스캔 완료 마커를 먼저 기록하므로 LLM 실패가 스캔 성공이나 결정론적 매매 루프를
  취소하지 않는다. US 관심종목은 `data/us/state`, US 연구 포트폴리오는 USD 전용
  `data/us/ledger/portfolio_targets.json`과 단일-writer job으로 분리했고, exact US CompanyAnalysis
  revision 없이는 편입·증액을 거부한다. Desk 검색/분석에서 US 관심·편입·재목표·제거와 USD 목표가를
  조작할 수 있다. **미장 실주문 자동 편입은 미구현/잠금**이며 U5/U6 게이트를 우회하지 않는다.
- [x] **RD-8.16 KR/US 스캔·관심·자동매매 표면 통합 (2026-08-09)**:
  Desk 스캔을 국장/미장 서브탭으로 분리하고 US 후보의 시장 identity를 분석·관심 요청까지 고정했다.
  KR의 기존 screener/maturation 큐레이션은 유지하며, US shortlist는 관심종목이 아니라 시나리오
  입력으로만 쓴다. 실제 시나리오가 등록됐지만 D-day 동안 체결되지 않은 종목만
  `registration_source=auto`·`action_state=setup_wait`로 승격하고 plan-stop 무효화 또는 5일 stale 시
  제거한다. `core_admission_candidate`는 출처와 무관하게 stale·개별 셋업 무효화·구정책 정리에서
  존치하며, 상폐/부도급 block-risk 또는 운영자 직접 제거만 수명을 끝낸다. 종목검색·하트 등록은
  `manual`로 보존한다. 관심종목 화면은 시장과
  자동/직접 출처 필터를 제공하고, 미장 탭·자동매매 탭은 US 스캔·관심·USD 연구 목표·shadow 성과를
  함께 소비한다. US 실행 권한은 계속 `NONE`이며 KR 봇 토글을 US 화면에 재사용하지 않는다.

### RD-8.17 — revision 고정 LLM Shadow 승인 매니페스트 구현 계획 (2026-08-09)

> **목표:** 장전 LLM 제안은 주문 권한을 얻지 않는다. 제안에서 선택한 KR `WATCH` 시나리오만 현재
> 시나리오 큐·평가 원장의 exact identity와 다시 대조해 `approved_shadow_scenario_manifest.v1`로
> 고정하고, Shadow 신규 노출은 그 매니페스트와 durable symbol claim을 상태 변경 **전에** 통과해야 한다.
> 수동 `entry_arm_cohort.v1`, live order loop, env·프로세스 수명은 변경하지 않는다.

- [x] **1. 표시용 시나리오 identity 완결** —
  `trade/application/build_trading_scenario_view.py`의 `TradingScenarioView`와
  `trade/application/desk_trader_advisor.py`의 fact/plan projection에 `candidate_id`, `scan_run_id`,
  `match_set_id`, `bar_revision`을 추가한다. 값은 `ScenarioEvaluationRequest`에서만 복사하고 UI·LLM이
  재생성하지 않는다. `tests/unit/test_trading_scenario_view.py`,
  `tests/unit/test_desk_trader_advisor.py`가 exact pin과 기존 `PROPOSAL_ONLY/eligible_for_live=false/
  order_calls=0`을 함께 고정한다.
- [x] **2. Shadow 전용 매니페스트 계약·생성기** —
  `trade/infra/runtime/shadow_approval.py`에 `approved_shadow_scenario_manifest.v1` parser/builder/store를
  만든다. builder는 `premarket_trader_plan.v1`의 `SELECTIVE + WATCH`만 대상으로 현재
  `ScenarioQueueStore.records_watching()`의 scenario id/revision/match set와 임베드된 candidate의
  candidate/scan/bar identity를 exact 비교한다. 불일치·중복·만료·WATCHING/READY가 아닌 평가·손상 원장은
  fail-loud하여 이전 매니페스트를 재승인하지 않는다. manifest id는 정규화 payload hash,
  `expires_at`은 선택 시나리오 `valid_until`의 최솟값이며 권한은 `SHADOW_ONLY`, live eligibility는
  false, order calls는 0으로 고정한다. 경로는 `trade/shared/paths.py`에서만 정의한다.
- [x] **3. FIRST_VALID_WINS durable claim** — 같은 모듈에 별도
  `shadow_scenario_claims.v1` 원장을 두고 파일 잠금+atomic replace로 `(manifest_id, symbol)`당 최초
  유효 scenario를 선점한다. 동일 scenario 재시도는 멱등 허용하고 sibling scenario는 거부하며,
  ShadowBook 생성 실패 시 선점을 해제한다. 새 manifest는 구 claim을 격리하고, missing/corrupt/stale
  manifest·identity mismatch·lock/write 실패는 신규 노출을 fail-closed한다.
- [x] **4. Shadow 상태 변경 전 소비** — `trade/infra/runtime/observe_loop.py`의
  `_run_shadow_step → _shadow_enter_or_plan`에 approval reserve/finalize seam을 추가한다. 모든 position,
  pending limit, ladder 생성 전에 exact candidate/playbook identity로 reserve하고 성공 후 commit한다.
  기존 queue `fire_entry`는 Shadow 생성 뒤 멱등 marker 역할만 유지한다. `main()`의 Shadow reloader에는
  새 gate를 배선하되 live `order_loop`와 수동 cohort gate는 변경하지 않는다.
- [x] **5. 장전 발행 연결·오류 안전성** — `trade/infra/runner.py::_publish_premarket_trader_plan`이
  plan 생성 직후 현재 queue/evaluation을 대조해 매니페스트를 atomic publish한다. LLM/검증 실패 시
  기존 승인을 재사용하지 않도록 inactive Shadow 매니페스트로 원자 교체해 fail-closed한다. runner 재기동,
  스케줄 설치, live 주문 endpoint 호출은 하지 않는다.
- [x] **6. 검증·상태 동기화** — 신규 계약 테스트에서 exact 승인, revision/scan/match/bar mismatch,
  corrupt/missing/expired, duplicate scenario, symbol first-wins, 실패 release, 재시작 멱등을 검증한다.
  observe 회귀에서 승인 전 ShadowBook 무변경과 승인 후 단일 노출을 증명한다. 대상 pytest를 60초 미만
  묶음으로 실행하고 `ruff check`, import smoke, `git diff --check`,
  `.venv\\Scripts\\python.exe scripts/aibrain/validate_state.py`를 통과시킨 뒤
  `aibrain/state/STATUS.md`의 실행 커서를 2026-08-09 사실로 갱신한다.

### RD-8.18 — 월요일 Shadow 정합성 마감 Implementation Plan (2026-08-09)

> **For agentic workers:** 이 계획은 `/executing-plans`로 태스크 단위 실행한다. 구현 주체는 lead이며,
> 실주문·env·비밀·kill·프로세스 재기동·commit/push는 범위 밖이다.
>
> **Goal:** KR/US 스캔→CompanyAnalysis→시나리오 평가→LLM→revision 고정 Shadow 승인→성과귀인을
> 하나의 fail-closed 폐회로로 만들고, 월요일에는 외부 데이터 발화만 확인하면 되게 한다.
>
> **Architecture:** 계산·시나리오·리스크는 결정론 코어가 소유하고 LLM은 exact supported scenario의
> WATCH/AVOID만 선택한다. 당일 신호가 없는 전략은 이름을 정직하게 EOD로 교정하거나 관찰 전용으로
> 강등하며, 결측은 악재로 날조하지 않되 신뢰도를 neutral 쪽으로 shrink한다.

#### Task 1 — 분석-aware LLM fact projection

**Files:** `trade/application/desk_trader_advisor.py`, `tests/unit/test_desk_trader_advisor.py`

**Interfaces:** `build_trader_fact_sheet(snapshot) -> TraderFactSheet`는 각 supported scenario의 symbol과
exact analysis identity를 조인한 `analysis_evidence`를 생산한다. 포함 축은 identity/revision/section health,
financials, valuation, Piotroski, technicals, ownership/dilution, news/catalyst, missing capabilities이며
`chart_series|bars|raw|content`는 제외한다.

- [x] 실제 surface 형태의 중첩 CompanyAnalysis fixture를 넣고 quick/full/context 핵심 값이 fact sheet에
  non-null로 남으며 다른 종목 분석이 scenario에 섞이지 않는 실패 테스트를 추가한다.
- [x] generic depth 절단 대신 명시적 allowlist projection과 행/문자 제한을 구현한다.
- [x] 직렬화된 prompt가 `_NUM_CTX` 예산을 넘으면 LLM 호출 전 fail-closed/WAIT가 되는 경계 테스트를 추가한다.
- [x] `.venv\\Scripts\\python.exe -m pytest -q tests/unit/test_desk_trader_advisor.py`를 통과시킨다.

#### Task 2 — 후보→분석→평가→nomination 생산 폐회로

**Files:** `trade/application/evaluate_scenarios_jobs.py`, `trade/application/nominate_candidate.py`,
`trade/infra/runner.py`, 필요 시 단일 책임 glue `trade/application/prepare_shadow_evaluations.py`,
`tests/unit/test_runner.py`, `tests/unit/test_nominate_candidate.py`, 신규 glue 단위테스트.

**Interfaces:** `prepare_shadow_evaluations(state_dir, observe_dir, *, completed_at) -> PreparationReport`는
최신 unexpired candidate evidence를 candidate_id로 순회하고, 같은 symbol/market/bar revision의
CompanyAnalysis만 사용해 match set을 평가한 뒤 각 SUPPORTED scenario를 정확히 한 번 nomination한다.
분석 부재/stale/mismatch는 reason count로 남기고 synthetic analysis/level을 만들지 않는다.

- [x] candidate는 있으나 analysis 없음, analysis bar mismatch, supported 2개, 재실행 멱등 fixture를 작성한다.
- [x] 기존 `submit_scenario_evaluation`→`run_scenario_evaluation_job`→`nominate_candidate`를 재사용하는
  orchestration을 구현하고 새 저장 형식을 만들지 않는다.
- [x] PREMARKET scan 뒤 surface export/LLM 전 orchestration을 호출하며 실패 시 승인 manifest를
  비활성화하고 스캔 완료 자체는 보존한다.
- [x] 06:30→08:30 revision 교체 시 구 evaluation이 새 candidate에 재사용되지 않는 테스트를 추가한다.
- [x] 관련 nomination/evaluation/runner 테스트를 통과시킨다.

#### Task 3 — KR 당일 발견·타입·결측 신뢰도 정합화

**Files:** `trade/observe/orchestration/scan_orchestrator.py`,
`trade/observe/classify/candidate_type_classifier.py`, `trade/observe/gates/cheap_scout_runner.py`,
`trade/strategy/ranking/candidate_ranker.py`, 관련 scanner/ranker 테스트.

**Interfaces:** realtime rank symbol은 universe 통과 여부가 아니라 scout 통과 여부를 기준으로 별도 seed
lane에 합류한다. gap fact는 `open/prior_close-1`과 prior-range 밖 gap을 분리하고, 무타입은 momentum으로
위장하지 않는다. `EvidenceReliability(available_families, expected_families, health)`는 관측 점수를 50으로
shrink한 별도 selection score를 제공한다.

- [x] universe에는 있으나 scout를 탈락한 HOT 종목이 REALTIME_SEED 후보가 되는 실패 테스트를 추가한다.
- [x] 정상 scout이면서 realtime rank인 종목은 중복 후보 없이 provenance만 함께 갖게 구현한다.
- [x] prior-close 기반 gap, range-gap, 무타입 honest-empty 테스트를 추가한다.
- [x] 한 신호 100점 후보가 다축 충분근거 후보를 무조건 압도하지 않는 reliability shrinkage 테스트를 추가한다.
- [x] intraday/swing/event family별 selection score와 최소 quota가 generic top-N을 대체하되 candidate 파일의
  기존 context 필드는 하위호환 투영으로 유지되게 한다.
- [x] scanner/ranking/grant/firewall 회귀를 통과시킨다.

#### Task 4 — US EOD/당일 의미 교정과 Shadow 승인 parity

**Files:** `us_trade/observe/us_scout.py`, `us_trade/observe/us_scan.py`,
`us_trade/strategy/us_catalog.py`, `us_trade/entry/us_scenario.py`,
`us_trade/infra/us_shadow_runner.py`, US 관련 테스트.

**Interfaces:** completed-session return/RVOL은 `EOD_CONTINUATION` 계열로만 소비한다. 실제 premarket/open/
time-adjusted volume capability가 없는 후보는 `GAP_FOLLOW`·`INTRADAY_MOMENTUM`을 얻지 못한다. US Shadow
등록도 exact analysis/scenario approval이 없으면 observation-only이며 KR manifest를 재사용하지 않는
US 전용 authority contract를 사용한다.

- [x] 전일 +2% 종가수익이 GAP_FOLLOW가 되지 않고 전일 RVOL이 INTRADAY로 등록되지 않는 실패 테스트를 쓴다.
- [x] EOD trend/52w/sector score와 event score를 분리하고 strategy별 top-k를 적용한다.
- [x] IPO/short-history 결측 점수를 neutral shrink하며 split/reverse-split 의심 bar는 gap strategy에서 제외한다.
- [x] 실제 당일 provider가 없으면 US-S01/US-S04를 관찰 전용으로 강등하고 US-S02 EOD swing만 유지한다.
- [x] US Shadow direct candidate registration을 exact approval gate 뒤로 옮기고 기존 book 복구/성과 읽기는 보존한다.
- [x] US scout/scan/scenario/book/perf 회귀를 통과시킨다.

#### Task 5 — 추가 전략을 기존 데이터에 정직하게 배선

**Files:** 기존 `trade/strategy/ranking/screeners.py`, `trade/strategy/engine_registry.py`,
`trade/strategy/strategy_spec.py`, `trade/shared/contracts/strategy_catalog.py`와 provider 원천; 신규 파일은
기존 분류로 표현할 수 없는 순수 detector 한 개당 하나만 허용한다.

**Interfaces:** 신규 축은 ①actual opening gap+catalyst ②time-adjusted RVOL+sustained order flow
③earnings surprise persistence/revision ④5/20/60 sector breadth leader ⑤quality momentum
⑥corporate-action risk다. producer 없는 축은 `UNSUPPORTED` capability로 남고 playbook을 부여하지 않는다.

- [x] 기존 58 engine/15 screener와 중복 여부를 registry·alias·test에서 먼저 판정한다.
- [x] 이미 수집되는 CompanyAnalysis/분봉/공시/섹터 facts만으로 계산 가능한 detector를 순수 함수로 추가한다.
- [x] 각 detector는 detection, non-detection, missing-data, look-ahead cutoff 테스트를 갖는다.
- [x] Buffett CORE, ARK INNOVATION, Burry CONTRARIAN은 단타 context score에 합치지 않고 별도 sleeve/watch
  classification으로만 투영하며 short order capability는 추가하지 않는다.
- [x] strategy catalog/matrix/grant reconstruction/firewall 전수 테스트를 통과시킨다.

#### Task 6 — Shadow 체결·비용·LLM 귀인 완결

**Files:** `trade/infra/runtime/shadow_lifecycle.py`, `trade/shared/contracts/trade_journal.py`,
`trade/learn/measurement/shadow_trade_summary.py`, `trade/learn/exit_attribution/`, 관련 테스트·surface projection.

**Interfaces:** 모든 shadow fill은 `fill_model_revision`, quote as-of, bid/ask/available qty, latency assumption,
touch/gap-through/partial/no-fill, fees/tax/slippage를 provenance로 남긴다. LLM-selected, deterministic-baseline,
eligible-not-selected 세 코호트가 같은 candidate set에서 비교 가능해야 한다.

- [x] gap-through·부분체결·상하한가 반대호가 소멸·stale quote·재시작 fixture를 추가한다.
- [x] 보수 fill price와 비용을 net-R에 반영하고 gross/net denominator parity를 고정한다.
- [x] LLM model/prompt/fact fingerprint와 선택 여부를 ENTRY_SNAPSHOT에 동결한다.
- [x] MFE/MAE·exit reason·strategy/regime/LLM cohort 리포트와 multiple-trial 경고를 투영한다.
- [x] exact universe fingerprint를 승인 매니페스트에 봉인하고 `DETERMINISTIC_BASELINE`(전체 적격군)과
  `ELIGIBLE_NOT_SELECTED`(exact LLM 비선택분)을 각각 별도 claim·book·run ID·자본/리스크 상태로 병행한다.
  세 book은 같은 pass의 candidate/evaluation/snapshot/news를 소비하되 비교 arm은 운영 큐 fire/handoff,
  운영 알림, 기본 성과 reader를 변경하지 않는다. EOD cohort만 두 arm 원장을 명시적으로 opt-in span한다.
- [x] SH-4/SH-5/SH-7 관련 테스트와 promotion report 회귀를 통과시킨다.

**현재 상태(2026-08-09):** 세 arm 실행 폐회로가 완성됐다. 비교 book은
`counterfactual/comparison_arms/{deterministic_baseline,eligible_not_selected}`에 격리되고 재시작 시 각자
복구된다. `comparison_ready`는 코드 존재가 아니라 각 arm의 적격 **청산 표본**이 최소치에 도달할 때만 true다.
따라서 월요일부터 원장은 쌓이지만 표본부족 경고가 사라지기 전 LLM 증분가치 판정·promotion은 계속 금지한다.

#### Task 7 — 완료 게이트·월요일 체크포인트

- [x] 변경 파일 단위 테스트→관련 통합 묶음→가능한 전체 pytest 순서로 실행한다.
- [x] `ruff check`, import smoke, `scripts/aibrain/validate_state.py`, `git diff --check`를 실행한다.
- [x] `_compact`류 깊이 절단, 생산자 없는 소비자, EOD값의 intraday 오명, direct Shadow 등록 변종을
  저장소 전체에서 전수 검색하고 true positive를 수리한다.
- [x] `aibrain/CHECKS.md` 관련 게이트와 문서/코드 drift를 확인한다.
- [x] 월요일 실데이터 전용 미확인 항목을 06:30/08:30/09:06/장마감 funnel count와 provider 발화로 제한해
  `aibrain/state/STATUS.md` 실행 커서에 남긴다. 실측 전에는 완료로 표시하지 않는다.

### RD-8.19 — 전후보 LLM 심사·지연 분석 재발행·관심종목 receipt Implementation Plan (2026-08-09)

> **For agentic workers:** 이 계획은 `/executing-plans`(이 데크)로 태스크 단위 실행한다. Steps use
> checkbox (`- [ ]`) syntax for tracking. 구현 주체는 lead — 기계적 반복 작업만 `coder` 위임하며,
> 서브에이전트는 탐색·검증·병렬 기계작업만 수행한다.

**Goal:** 모든 최신 KR 후보의 exact 분석 완료를 추적해 LLM 계획을 자동 재발행하고, 한 호출당 12개
시나리오 제한을 지키면서 전 후보를 심사한 뒤 승인된 WATCH를 durable 관심종목 제안·receipt로 남긴다.

**Architecture:** 스캔 스레드는 완료 직후 publisher에 신호만 보내고, 별도 daemon publisher가 부분 계획을
즉시 발행한 뒤 미완 분석이 있으면 bounded retry한다. Advisor는 exact 시나리오를 결정적 12개 batch로
나눠 전부 검증하고 fail-closed로 합치며, 승인 manifest의 SELECTIVE+WATCH만 기존 typed command receipt
폐회로를 통해 `registration_source=auto` 관심종목으로 적용한다.

**Tech Stack:** Python 3.13, dataclass, local Ollama JSON mode, atomic JSON stores, pytest, Ruff.

#### Task 1 — 분석 지연을 기다리는 비차단 재발행 publisher

**Files:** `trade/application/prepare_shadow_evaluations.py`, `trade/infra/runner.py`,
`tests/unit/test_prepare_shadow_evaluations.py`, `tests/unit/test_runner.py`

**Interfaces:**

```python
PreparationReport.retryable_candidates: int
_publish_premarket_trader_plan(settings: Settings, *, force_model: bool) -> PreparationReport
_PremarketPlanPublisher.request() -> None
_PremarketPlanPublisher.run() -> None
```

- [x] exact analysis가 없거나 bar revision이 다른 KR 후보를 `retryable_candidates`로 집계하는 실패 테스트를 쓴다.
- [x] 첫 발행은 즉시 수행하고, 미완 후보가 있으면 stop-aware wait 후 `force_model=False`로 재발행하며,
  완료·deadline·stop에서 끝나는 scheduler 테스트를 쓴다.
- [x] scan callback을 직접 LLM 호출 대신 publisher `request()`로 바꾸고 scan 스레드 비차단을 검증한다.
- [x] `.venv\Scripts\python.exe -m pytest tests/unit/test_prepare_shadow_evaluations.py tests/unit/test_runner.py -q`
  에서 전부 PASS를 확인한다.

#### Task 2 — 12개 batch 전수 LLM 심사

**Files:** `trade/application/desk_trader_advisor.py`, `tests/unit/test_desk_trader_advisor.py`

**Interfaces:**

```python
build_trader_fact_sheets(snapshot: Mapping[str, Any]) -> tuple[TraderFactSheet, ...]
generate_trader_advice(...) -> tuple[dict[str, Any], bool]
```

- [x] exact supported scenario 25개 fixture가 `12/12/1` 세 batch로 갈리고 scenario ID가 중복·누락 없이
  한 번씩만 나타나는 실패 테스트를 쓴다.
- [x] 각 batch가 자기 symbol의 CompanyAnalysis만 받고 각각 48KB 이하인지 검증한다.
- [x] 한 batch라도 출력 계약이 깨지면 전체 발행을 거부하고, 성공 시 원래 scenario 순서로 opportunities,
  risks, data gaps를 결정적으로 합치는 테스트를 쓴다.
- [x] aggregate fact/model/prompt fingerprint와 batch coverage(`batch_count`, `evaluated_scenario_count`)를
  계획 lineage에 고정하고 캐시 멱등을 검증한다.
- [x] `.venv\Scripts\python.exe -m pytest tests/unit/test_desk_trader_advisor.py -q`를 통과시킨다.

#### Task 3 — LLM WATCH 관심종목 제안·receipt

**Files:** `trade/application/operator_commands.py`, `trade/infra/surface_intake.py`,
`trade/infra/runner.py`, `tests/unit/test_operator_commands.py`, `tests/unit/test_surface_intake.py`,
`tests/unit/test_runner.py`

**Interfaces:**

```python
LLM_WATCHLIST_ACTOR = "llm_shadow_plan"
submit_llm_watchlist_proposals(state_dir, *, manifest, created_at) -> tuple[SurfaceCommandReceipt, ...]
```

- [x] manifest의 exact SELECTIVE+WATCH 시나리오를 symbol별 최초 priority 하나로 축약하고
  `llm-watch-<manifest+symbol hash>` PENDING receipt를 먼저 쓰는 실패 테스트를 추가한다.
- [x] receipt provenance에 candidate/scan/bar/scenario revision을 고정하고 `action_state=setup_wait`,
  `registration_source=auto`로 적용하되 기존 manual/core 레코드를 덮지 않는 intake 테스트를 추가한다.
- [x] WAIT/AVOID/MANAGE, inactive manifest, 동일 manifest 재발행은 새 membership effect를 만들지 않음을 검증한다.
- [x] manifest 발행 뒤 proposal 생성 실패는 Shadow 승인을 취소하지 않고 loud log와 receipt 부재로 남기며,
  주문·RiskGate import가 생기지 않았음을 검증한다.
- [x] 관련 operator/intake/runner 테스트를 통과시킨다.

#### Task 4 — KR 완료 게이트

**Files:** `flow_V2/strategy/README.md`, `flow_V2/infra/README.md`, `aibrain/state/STATUS.md`, `CLAUDE.md`

- [x] 분석 없음→job 제출→부분 WAIT→분석 완료→전 batch SELECTIVE→manifest→PENDING/APPLIED receipt→
  3-book 진입까지 한 offline 통합 fixture로 검증한다.
- [x] targeted pytest, 전체 pytest, Ruff, import smoke, aibrain validation, `git diff --check`를 순서대로 실행한다.
- [x] 실행하지 않은 월요일 provider 발화·LLM latency·실체결은 `미확인`으로 유지한다.

### RD-8.20 — AUTO OFF 독립 기업 리서치 (2026-08-12)

- [x] 보유 포지션·후보 membership·Shadow 상태 없이 exact KR/US `CompanyAnalysis`만으로 bounded
  research fact sheet를 만드는 독립 advisor를 추가한다.
- [x] 재무·밸류·기술·수급·공시 finding·투자 sleeve·횡단면과 데이터 결손을 고정 스키마로 주고,
  알 수 없는 finding 인용과 deterministic filing hard block 완화를 거부한다.
- [x] analysis/content/model/prompt/knowledge fingerprint 캐시와 `RESEARCH_ONLY`·live/order 권한 0을
  영속하고 동일 analysis revision의 중복 LLM 호출을 막는다.
- [x] 데스크가 exact 분석 job 완료를 확인한 뒤 브리핑을 자동 생성하고 deterministic sleeve와 LLM
  투자·반대 논지, 6축 연구점수, 공시·촉매·위험·모니터링을 함께 표시한다.
- [x] KR/US 공통 계약, 비후보/무보유 route, 분석 부재 fail-loud, cache revision, UI exact-ID 대기를
  회귀 테스트로 고정한다.

### RD-8.21 — 자본제약 동적 보유 액션 조언 (2026-08-12)

- [x] KR/US 수동 보유 입력에 총 운용시드와 추가투자 가능 현금을 additive하게 저장하고, 구 레코드는
  읽되 새 LLM 조언은 자본 맥락·최신 CompanyAnalysis·현재가가 모두 없으면 fail-loud 한다.
- [x] 현재가·시나리오·유효 지지/저항별 25/50/100% 현금 투입과 25/50% 축소·전량 정리 후보의 수량,
  거래금액, 새 평단, 남은 현금, 변경 후 비중을 결정적으로 계산한다.
- [x] LLM은 기업·공시·밸류·기술·추세·수급·시장 맥락을 대조해 물타기/불타기/홀딩/대기/축소/익절/
  손절/청산/계획 재구축 중 하나를 고르되, 거래 행동은 호환되는 case ID 밖 수량을 만들지 못하게 한다.
- [x] 손익과 익절/손절 라벨·legacy verdict와 주행동의 모순, 알 수 없는 공시 finding 인용,
  deterministic filing hard block 또는 자본 입력 모순 상태의 추가 노출을 검증기에서 거부한다.
- [x] 화면은 실제 market을 저장하고 KRW/USD 통화로 입력·선택 액션을 표시하며, 결과는
  `ADVISORY_ONLY`로만 노출하고 주문 경로와 연결하지 않는다.

### KP — 포트폴리오 운용 트랙 (대표님 방향 확정 2026-08-02 · 봇 이름 확정 대기)

> 방향(owner): 단타봇 → **봇이 자산으로 포트폴리오를 구성·관리**(단타는 전술 일부). 목표 = 공격적
> 북극성(KR 지수 대비 연 +100%·US 지수 대비 +200% — 달성 약속 아님·게이트는 측정). 버핏·캐시우드·
> 지수와 상시 수익률 레이스. 이름 = **KAIVROS(카이브로스)** 확정(대표님 2026-08-02 — 카이브라+카이로스 합성 신조어·충돌 0 검증.
> KAIROS는 미래에셋 HTS 충돌로 폐기). 표시명 SSOT = `benchmark_race.BOT_DISPLAY_NAME`·데스크 브랜딩 반영.

- [x] **KP-1 레이스 보드 (2026-08-02)**: `benchmark_race` 섹션(`trade/observe/providers/benchmark_race.py`)
  — 버핏(BRK-B)·캐시우드(ARKK)·S&P/나스닥(야후)·코스피/코스닥(로컬 캐시)·봇 곡선을 앵커=100 정규화,
  1M/3M/1Y/연환산. **봇 곡선 = 청산 실현손익 누적(시가평가 아님)** — 일별 mark-to-market 시계열이
  저장소에 부재함을 실측 확정, basis 라벨로 화면까지 관통(표본 19건 얇음 정직 표기). 데스크 브리핑
  레이스 카드(다중 라인 canvas+수익률 표) 배선·실렌더 검증. 첫 실측: 봇 1M +0.05% vs 코스피 -20.6%.
- **KP-2 포폴 계약** — 2026-08-03 조사 3방향(데스크 전수 인벤토리 · 헤지펀드 플랫폼 표준(IBKR
  PortfolioAnalyst·Bloomberg PORT·GIPS·팩트시트·리밸런싱 OMS) · 운용 설계) 뒤 세분:
  - [x] **KP-2a 일별 시가평가 자본곡선 producer (2026-08-03)**: `trade/learn/measurement/equity_curve.py`
    (basis=MARK_TO_MARKET_EQUITY·백필 금지) + runner `_record_equity_once` 배선 + 원장 축적 개시(2일).
    레이스 보드 MTM 승격 게이트 5일(`benchmark_race.bot_mark_to_market_levels` 배선 완료). 잔여 이원화:
    dashboard `shadow_perf_reader._pnl_series`(실현-only)는 KP-4.3 성과 탭에서 equity curve 직소비로 해소.
    - [x] **KP-2a-결함 실현 누적 원장 과소계상 — 수리 적용 완료(2026-08-03 대표님 `--apply` 지시)**:
      원인 = book `equity.realized_net_total_krw = -151,463.69`가 누적기 도입 커밋 dd563ee2(07-02
      22:37 KST) 이전 청산 승리 2건(+160,610.96)을 영원히 누락(비트 단위 증명·저널=SSOT,
      shadow_lifecycle.py:841-843). **집행 기록**: 러너 정지 실측(pgrep 0건·스크립트 자체 fail-closed
      통과) → dry-run이 사전 확정 계획과 일치 → `scripts/ops/repair_shadow_book_realized.py --apply`.
      realized `-151,463.6944 → 9,147.2683` · peak `20,004,556.5192 → 20,160,610.9627`(ⓑ 진입 게이트
      엄격화 거동 = 대표님 지시로 승인·집행) · 곡선 2행(08-02/08-03) +160,610.9627 정정·행별 저널 누적
      대조 OK·수리 사유 note 각인. 백업 = `shadow_book.json.bak-20260803`·`counterfactual.json.bak-20260803`
      (배타 생성·구값 보존 확인). 검증 = 스크립트 재검증 MATCH gap 0 + 독립 3중(원본 파일 직독·
      `load_equity_curve`/`reconcile_realized_totals` 재실행 MATCH·`PortfolioReader.state()` NAV
      20,011,397.27 관통). 수리 장치는 그대로 상비: ①정합 함수 `reconcile_realized_totals`
      (MATCH/GAP/UNKNOWN — 거짓 MATCH 강등 금지) ②`EquityPoint` 진단 3필드 ③수리 스크립트(재실행 시
      "수리 대상 없음" 멱등). 잔여: 표면 스냅샷(benchmark_race 봇 축)은 러너 재기동 후에야 정정값 반영
      (재기동 = 별도 owner 승인) · 정합 센서 상시 발동도 러너 재시작 후 · 대시보드의 진단 필드 표시
      미배선(후속 슬라이스) · retention gz 파티션은 센서가 UNKNOWN(gz-aware reader = 별도 소유 필요) ·
      us_trade·paper 파티션 동종 결함 여부 미조사.
  - [x] **KP-2b 포트폴리오 원장 계약 (2026-08-03)**: `trade/shared/contracts/portfolio_ledger.py` 신설 —
    목표비중(`PortfolioTargetSet` — 단일종목 ≤10%·5/10/40 집중·satellite 합 ≤50%[= core ≥50%의 계약형,
    미배분 잔여=현금=core 규약; "core 투자비중 ≥50% 도달"은 KP-3 적립 루프의 진행형 목표]·레버리지 1.0
    총합 캡) + 편입 게이트(`PortfolioAdmission` — CompanyAnalysis/candidate 식별자 없으면 목표 생성 불가,
    source↔식별자 정합 강제) + **매도 입력 하드 차단**(`FORBIDDEN_REMOVE_INPUTS` = pnl_rank·평단대비·
    미실현손익 — 전 kind 공통 전용 메시지 거부; 단 이것은 사유 **라벨** 차단이고 입력 차단의 최종 집행 =
    KP-3 매도 함수 시그니처) + append-only 저널(`portfolio_events.jsonl`=SSOT·crash-tail 절단 줄 방어·
    mode allowlist/불일치 계수)·스냅샷(`portfolio_targets.json` — revision 후퇴·동번호 이내용 재저장 거부) +
    드리프트 4열 정본 순수 함수(5/25 밴드·`exceeds_band` status-독립 플래그). `SLEEVES += CORE`(스캐너
    비emit — 편입은 원장 경로만)·`EquityPoint.position_weights` 종목별 비중 일일 영속(하위호환·**malformed
    행 존재 시 재작성 차단**으로 원장 유실 클래스 봉쇄 — repair 스크립트 동일 가드 + weight 재계산).
    검수 = code-reviewer(opus) REFUTE → S2 6·S3 12·NIT 재판정 전원 수리/정직화(기각 1: 비중≤1 바운드 —
    실현 누적 음수면 보유가치>자본이 회계적 참). 테스트 61+6건·전수 회귀·ruff 클린. 런타임 배선 0
    (allocator·주문 생성·집중 캡 강제·적립 = KP-3 소관 경계 유지).
- [ ] **KP-3 관리 루프 (착수 2026-08-04)**: 주기 재평가→비중 조정 제안→shadow 집행·단타 sleeve 편입.
  13F/ARK 보유종목 비교(EDGAR·ARK CSV)는 이 단계. 설계 = [`strategy/plan.md`](strategy/plan.md) §KP
  ④⑤⑥(신호군별 시계 3개+임시 트리거·밴드 리밸런스·기계 전용 매도 경로). 리밸런스 표준(조사 확정):
  드리프트는 %p 표기·허용밴드 방식이 캘린더 방식보다 우수·`목표% | 현재% | 드리프트 | 상태` 4열이 정본.
  **지형 실측(2026-08-04 researcher) → 설계 확정 3건**: ①**core 집행 = Position 계약 밖 별도 원장** —
  `Position`은 stop 필수(`trade/manage/models.py:480-496`)·수량 1R 파생·부분 감축/증액 함수 부재인데
  설계 ⑦은 core 종목별 스탑 금지(Kaminski-Lo) → 계약 양립 불가라 core 전용 체결 기록 경로 신설(KP-3d)
  ②**목표 가중 = 종목당 고정 0.04**(1/25 동일가중 — 편입 시 전 목표 재정규화 cascade + REMOVE 어휘
  충돌을 구조적으로 회피, 25종목 만석=100%·10% 캡 여유) ③**드리프트 보유 소스 = `build_equity_point`
  인메모리**(equity_curve와 같은 함수 = 이원화 0 — 원장 구행 2건에 position_weights 부재 실측이라 book
  직산출 폴백 필수). 기타 실측: 편입 표면 0건·durable CompanyAnalysis 12종목·12-7 모멘텀 코드 부재·
  일봉 커버리지 209종목(z-score 즉시 조립은 밸류 축뿐)·`MAX_TRANCHES=3`은 가격 사다리라 시간축 12분할
  별도 계약 필요·회전율 집계기 0건(저널 side가 매수/매도 미구분 — outcome 필드 기반 설계 필수)·launchd
  stockbot 등재 0건 실측(EOD 배치 미가동).
  - [x] **KP-3a 드리프트 평가+데스크 소비 (2026-08-04)**: `/api/portfolio` 드리프트 4열+정합 센서
    (`reconcile_targets_with_journal` — UNKNOWN 우선 판정·REBALANCE replay 제외·저널 모순 열거)+
    집중도 원장 직소비 재배선(이연 ③④ 해소 — 보유 3단 사다리: 곡선 최신행→book 인메모리→스냅샷
    폴백, source 라벨 정직 표기). 러너 off 실데이터 스모크 관통(439960 0.4419%·데이터 무변경 sha256).
  - [x] **KP-3b 편입/제거 경로 (2026-08-04)**: ADMIT/REMOVE typed job(`portfolio_admission_jobs`)+
    데스크 액션+worker 단일 writer(fcntl 배타 락 기계 강제) → 저널 append→스냅샷 save 순서 고정.
    provenance 실존 검증(CompanyAnalysis revision 실대조 — KP-2b finding 11 해소)·매도 시그니처
    lock(이연 ① — 10어간 스캔)·편입 CORE 고정 0.04. 적대검수 S2 4건 수리: **부분 커밋 자가 치유**
    (`rebuild_target_set_from_journal` — 크래시 후 재요청이 중복 ADD 대신 스냅샷 복원, 4테스트 증명)·
    keyless 드레인을 자격증명 게이트에서 분리·RUNNING/PENDING 잔류 가시화(600s stall 임계 — 구조
    근거·실측 재조정 대상)·경로 해석기 통일(`resolve_desk_state_dir`). `PortfolioLedgerEvent.sleeve`
    필드 추가(저널 자기복원 요건·실사건 0건이라 무손상). **RETARGET 경로 추가(2026-08-04)**: 방향
    선언 규약(analysis_revision 동봉=증액[실존 대조]·미동봉=감축[REMOVE 어휘 필수])+방향-원장 대조·
    무변화/캡/버킷 이동 거부·rebuild parity 잠금·데스크 비중 변경 UI(격자 0.5%p = 화면 편의값,
    계약 임계 아님). 뮤테이션 3회 실효 증명. ⚠️ 선재 잠재(§3-J): `_apply_admit` 삽입 순서 vs
    `rebuild` 심볼 정렬 — 크래시 자가치유가 스냅샷 행 순서를 바꿀 수 있음(값 동일·센서 MATCH·현재
    무해, 순서 정규화는 후속).
  - [x] **KP-3c 리밸런스 제안 생성 (2026-08-04·주문 아님)**: `trade/risk/portfolio_rebalance.py` 순수
    모듈. 2렌즈 적대검수(S1 7·S2 6·S3 다수) → 설계 재판정 3건 반영(= strategy/plan.md §구현 판정):
    **매수=§⑥ 적립 산식으로 목표까지**(경계 복귀는 감축 전용)·**승자 트림 §③ carve-out**(15% 초과
    시만 10%까지·트리거는 밴드 독립)·**신규 현금 회전율 면제**(파라미터 삭제로 시그니처 강제).
    회전율 UNKNOWN fail-closed·캡 부분 집행(잔여 절단+원 목적지 보존)·반올림 경계 행 격리·비용
    문턱(10만원 관행값 ⚠️)·turnover 집계기 diagnostics 강제((None,None) 강등)·월초 자본 분모 규약·
    주말 plan 억제. 재평가 due(30/182/365 ⚠️ 비-[C] 표기·분기 재구성 축은 미구현 명시). 잔여:
    실적일 강제 재평가 = earnings 캘린더 대상에 보유 심볼 합류 배선(KP-3d+).
  - [x] **KP-3d shadow 집행 (2026-08-04)**: `core_book.py`(체결 원장 계약 — 저널 SSOT·스냅샷 재생·
    crash-tail 방어·부분 커밋 자가치유) + `core_rebalance.py`(러너 장중 집행기 — 세션 게이트 09:30~
    14:30·거래일 1회 마커="판정 완료" 계약+저널 trade_date 2차 가드·12분할 트랜치+1주 바닥 양방향·
    마크 타당성 밴드 ±30%+세션 내 asof·회전율 core 원장 기반) + equity 회계 통합(`core_*` 필드·
    항등식 잠금·판독 실패 행 미기록 대칭) + 노출 거버너(자본곡선 합산 HWM Grossman-Zhou + KOSPI
    전월말 종가 vs 200일 SMA·신선도 게이트·UNKNOWN 정직) + 데스크 core/거버너 카드. 합동검수
    (safety+code) S0 0건·실주문 능력 0 전이-BFS 잠금·CRITICAL 1(목표 심볼 marks producer 부재 —
    observe 루프 폴 집합 union으로 배선)·MAJOR 전원 수리(교차-sleeve 트림 차단·저널 역방향 fail-closed·
    skip/fail 영수증·거버너 2축 실효화). 폐회로 통합 테스트 잠김(체결→원장→회계→익일 드리프트 감소·
    다틱 수렴·왕복 진동 0). 구조 부채 등재: 표면 reader 3파일(`shadow_perf_reader` 등)이
    `surface_export`를 import해 order-path 전이 도달 — baseline 회귀 락으로 고정(증가=red),
    해소는 별도 슬라이스.
    **✅ 모델-독립 교차검수 완료(2026-08-04 대표님 지시 — codex 0.146 + grok 0.2.118 양 채널)**:
    양 모델 공히 S0 0건·실주문 경로 미발견. 세 채널이 서로 다른 결함 적중(독립성 실증) — grok 고유:
    "CF 무해" 반증(단타 gross 게이트가 core 보유 미합산 → 합산 노출 150% 가능)·1주 트림 전량청산
    왜곡·마커 부분 소진. codex 고유: RETARGET after=0 저널 재구성 불능 오염·정합 센서 revision
    선행/sleeve 대조 맹점·곡선 로드 항등식 미검증·부분 적립 0·폴백 집중도 HHI 왜곡. **합동 수리
    22항목 전원 반영**: 집행 임계구역 flock+결정적 fill_id·심볼 단위 저널 가드·거버너 전축 UNKNOWN
    fail-closed·gross 게이트 core 합산(보수화 전용 증명 — 완화 0건 실측)·`SKIP_INDIVISIBLE_TRIM`·
    곡선 write flock+로드 항등식·XKRX 캘린더 주입·버킷 실보유 스트립(core/sat/현금+상한 배지).
    기각 2(actor 서명 — 단일 owner 환경·core≥50% 실보유 강제 — 단타 정책 변경이라 별도 슬라이스,
    표시만 선행). 전수 13,962 통과·데스크 재시작 스모크 OK(버킷 스트립 실렌더 확인).
- [ ] **SC 선별력 트랙 (owner 우선순위 1 확정 2026-08-04 — "제일 중요한게 스캔·미친 깊이 분석")**:
  스캔 품질 + 종목 분석 심화 = 수익 원천. 지형 실측 완료(2026-08-04 researcher — 층 표기 ①~④ 전수):
  유니버스 2,608(펀넬 356→177→87)·재무 벌크 부재(KIS 종목당 5콜·pykrx `get_market_fundamental_by_ticker`
  1콜 전종목 PER/PBR/EPS/BPS/DIV 실존하나 repo 참조 0 — KRX MDC 로그인 경로 리스크는 probe로 확정)·
  일봉 108거래일(모멘텀 요구 401 — `rs_rating` 07-15 이후 0건·residual/dynamic 전 기간 0건 실측·백필
  CLI 실존 ≈924콜)·섹터 중분류 44 가동·CompanyAnalysis 7탭 상당 깊이(빠진 축 = 동종업계 시총 순위
  [데이터 실존·연결 0]·z-구성요소 표시[원재료 전부 실존]·테마 흐름 패널)·랭킹 주입구 = raw_factors
  percentile 단일(family_scores 8키 전부 0.0 = 의도)·스캔→분석 자동 트리거 0(전수 분석 4.5h 불가 →
  2층 분리 전제)·장기 forward 측정 도구 전 층 부재·단기 verdict는 207태그 FDR 유의 0.
  - [x] **SC-0 표면 결손 수리(2026-08-04 완료)**: 01:05:36Z 스냅샷의 state 계층 전 섹션 0
    (watchlist 19·analysis_jobs 47·scenarios 29 원장 실존인데 화면 0). 실측 판정 = **producer 의
    state 루트만 `data/state` 가 아닌 곳으로 해석**(같은 스냅샷에 `entry_paused=false`[원장 true]·
    observe heartbeat `present=false`[파일 실존]·`market_briefs/2026-08-04` 신규 archive 가 디스크에
    부재 — 5축 교차). observe 루트·cwd 는 정상(candidates 87·git sha·출력 경로). **정상 경로 아님**:
    러너 정지(Aug 3 08:26 이후 heartbeat 0)·데스크 서버는 10:09 기동(스냅샷 이후)·워커의
    `refresh_stock_desk`(state 기본값·network/archive off ≠ 스냅샷 지문[yahoo fetch·brief archive]).
    → out-of-band 1회성 `export_surface_snapshot` 호출로 판정, **프로세스 신원은 미확인**(스냅샷에
    producer 신원·해석 루트 각인이 없던 것이 결함의 절반). 수리 = ①surface_export 의 state 루트
    해석 4자리를 `resolve_state_dir` SSOT 로 통일 ②스냅샷 `producer_roots` 각인(실해석 절대경로·
    cwd·entrypoint·pid·state/observe 관측 건수) ③"state 전부 0 + observe 실데이터" 이상신호
    (로그 warning + 각인 + 데스크 상단 배지·시스템 카드 BROKEN 행) ④계약 테스트 3종(같은 루트면
    원장이 반드시 실린다 / 루트 어긋나면 이상신호 / 빈 저장소는 거짓경보 없음) + 리터럴 재해석
    회귀 락. 실검증 = 재투영 후 watchlist 19·analysis_jobs 47·scenarios 29·entry_paused true.
  - [ ] **SC-1 데이터 기반**: ①일봉 620일 KRX 벌크 백필 실행(UNADJUSTED 한계 = corporate-action
    gap omit 정직 유지·표본 편향 표기) ②**✅ 벌크 밸류 provider 완료(2026-08-04 — pykrx 아닌 KIS
    마스터 채택)**: 업종 분류가 이미 받던 `{kospi,kosdaq}_code.mst.zip` 꼬리에 기준가·상장주수·
    시총·매출·영업이익·경상이익·순이익·ROE 가 들어 있음을 실측 확인 → `kis_sector_master` 확장
    (신설 아님·같은 zip 1회 다운로드로 업종+밸류 동시 갱신)·`data/state/kis_value_master.json`
    (2,716행)·`derive_value_metrics`(누적개월 연환산 후 E/P·S/P·OP/P·B/P). 정직 한계 = B/P 는
    ROE 역산 추정·당기순이익 5바이트 절단 2건(005930·000660) 폐기·ROE sentinel 17건 폐기 →
    E/P·B/P 정밀 복원은 SC-3 의 DART 재무 보강 몫. **랭킹 배선은 SC-2**(이 슬라이스는 provider 까지)
    ③**장기 forward 측정 계약 동반 신설**(주/월 지평·거래일 캘린더 —
    제약 ⑤: 측정 없이 축적하면 영원히 검증 불가).
  - [ ] **SC-2 횡단면 1층(전 유니버스)**: 밸류+모멘텀(12-7 — 백필 후)+섹터 상대 → 산업내(중분류)
    percentile → **core 편입 후보 랭킹 producer**(raw_factors 0-100 완성형 계약 준수 — 랭커에서 z
    생성 금지). 죽은 momentum 3키 부활.
    - **✅ 스크린 producer + forward 측정 + 데스크 소비자 완료(2026-08-04)**: `core_screen.py` 3파일
      (계약 `trade/shared/contracts` · 순수 스코어링 `trade/strategy/ranking` · 판정
      `trade/learn/measurement/core_screen_forward.py`) + 오프라인 one-shot
      `scripts/run_core_screen.py`(네트워크 0 — 밸류/업종/일봉 **캐시만**) + `/api/core_screen` +
      데스크 포트폴리오 카드. 실행 실측: 유니버스 2,716 · 랭킹 2,422 · 제외 294(사유 전수 열거) ·
      모멘텀창 20250721~20251223 · 3.6s. 산업내 percentile(표본<10·업종 미부여 247종 → 전시장
      basis + 행 각인) · family ≥2 등재 게이트 · 결측 축은 가중 재정규화. 설계 §KP ② 대비 근사는
      파일에 각인(`design_weight_covered=0.90` · 퀄리티 = ROE·OP/P 프록시 · 투자 축 부재).
      **경계 유지**: 단타 스캔 랭킹·`family_scores`·`raw_factors` 주입 0(기계 강제 테스트).
      forward = +5/+21/+63 거래일 × (등재일 종가 / 익일 시가) × (상위 50 vs 중위 대조 50), 지평
      미도래는 `PENDING` + 사유(2026-08-03 등재일은 현재 전 지평 PENDING = 정직).
    - **잔여**: ①`raw_factors` 죽은 momentum 3키 부활(스캔 표시 축 — 이 슬라이스는 랭킹 주입
      금지라 미착수) ②스냅샷 1.7MB/거래일 축적(≈420MB/년 — retention 정책 미등록)
      ③forward 표본은 오늘부터 축적(과거 소급 = look-ahead 라 불가 · point-in-time 재무 = SC-3).
  - [x] **SC-3 2층 심화 게이트 (2026-08-04 완료)**: 1층 상위 N(기본 100) ∪ 현 포폴 목표를 DART
    정식 재무로 다시 잰다. **SC-2 근사 5건 전수 정본화** — ①`B/P ≡ E/P÷(ROE/100)` 역산 →
    `EquityAttributableToOwnersOfParent` 실측 ②ROE·OP/P 프록시 → **GP/A**(QMJ 결합은 미구현 명시)
    ③분기 ×4 외삽 → **TTM**(당기 누적 + 직전 사업연도 − 전년 동기 누적) ④연결 스케일 → 지배주주
    귀속 순이익 비율 실측 ⑤**CF/P·자산성장 신설** → 설계 §KP ② 가중 **1.00 전부**(1층 0.90).
    - 구현: 계약 `trade/shared/contracts/core_screen_deep.py` · 수집 `trade/observe/providers/
      dart_deep_financials.py` · 순수 스코어링 `trade/strategy/ranking/core_screen.py` §5
      (`build_deep_screen`) · one-shot `scripts/run_core_screen_deep.py` · 소비 `dashboard/
      core_screen_reader.py`(1층 카드에 병합·유효점수 재정렬) + `templates/desk.html`.
    - **기간 basis 실측 확정**(캐시 분기보고서 48건 전수): IS/CIS `thstrm_add_amount`=연초 누적 ·
      CF `thstrm_amount`=연초 누적 · BS=분기말 잔액 → 종목당 **분기 1콜 + 연간 1콜**로 TTM 성립
      (분기 4콜 불필요). 구 "미검증" 주석은 `dart_company_fundamentals` 에서 갱신.
    - percentile 모집단: 1층에도 있는 축(E/P·S/P·B/P)은 **1층 전 단면 분포에 삽입**·1층에 없는 축
      (GP/A·CF/P·자산성장)은 2층 집합 내(행마다 basis·표본수 각인). 한계 = 1층 분포가 ×4 연환산
      값들이라 삽입 percentile 은 근사(편향 방향은 교정 쪽) — 파일 notes 에 각인.
    - 자동 트리거: 2층 상위 N(기본 20) 중 durable `CompanyAnalysis` 부재/7일+ 종목에
      `AnalyzeSymbolJob` 생성(actor `core_screen_auto` · 하루 상한 기본 10 · 열린 job·최근 실패
      쿨다운·사람 요청과 예산 분리). 건너뛴 사유도 스냅샷·화면에 남는다.
    - forward: 2층 점수 컬럼(`score_layer="L2"`) 등재 — **secondary**(§SC-2 primary 불변).
      2층 표본은 1층 상위로 **범위 제한**이라 1층 IC 와 크기 비교 금지(화면 문구 명시).
    - 실측(2026-08-03 등재일 · 상위 100): 등재 97 · DART 콜 117 · 정본화 태그 `book_value_canonical`
      97 · `annualization_corrected` 60 · `minority_interest_heavy` 21. **다우데이타 032190 =
      1층 1위(95.3) → 2층 92/97위(42.1)** · E/P 2.704→0.354(1Q 총순이익×4 → TTM 지배주주) ·
      B/P 16.900→2.356(ROE 역산 → 실측 장부가). 자동 트리거 3건 생성 → 워커가 소비해 durable
      `CompanyAnalysis` 3건(재무 7기) 산출까지 관통 확인.
    - **잔여**: ①QMJ(안전성·성장성) 결합 미구현 — 퀄리티 가중 0.35 를 GP/A 가 전부 받는다
      ②2층 미검증 행과 정본 행이 한 표에 섞인다(행 배지로 구분 · 1층 배지 행의 점수는 근사)
      ③12월 결산이 아닌 회사는 분기 후보가 빗나가 콜을 더 쓴다(값은 틀리지 않음).
  - [x] **SC-4 분석 깊이 확장 (2026-08-04 완료)**: 한 종목 화면이 "산업 내 위치·점수 구성·실적
    가속·섹터/테마"를 말하게 했다. 구현 = 순수 순위 `trade/strategy/ranking/sector_peers.py` ·
    맥락 조립 `trade/application/analysis_context.py`(`analysis_context.v1` = peers/screen/flow) ·
    부착 `surface_export.build_company_analysis_section`(항목마다 `context`) · 렌더
    `dashboard/templates/desk.html`(요약 = z 분해 + 2층 병기 · 재무 = 분기 시계열/QoQ + 동종표 ·
    가격·수급 = 섹터 RS/테마). **맥락은 정본에 굳히지 않는다** — 오늘의 파일에서 매번 재조립하므로
    재분석 없이 구 revision 화면에도 새 섹션이 뜬다(실측: durable 22건 전부 즉시 부착).
    - **동종 시총 순위 배선**: 구 사유("마스터에 시총 금액 필드 없음")는 SC-1② 밸류 마스터로
      폐기 — 모집단 = 밸류 마스터에 시총이 있는 같은 중분류 종목(1층 스크린과 같은 그룹 축),
      조회 0콜. `MarketCapStanding.rank_asof` 신설(순위는 모집단 as-of 없이 저장 불가 — 계약 강제).
      실측 005930 = 전기·전자 **1위/84종목**(20260804).
    - **분기 기간 basis 통일**: ①형제 분기 누적 차분으로 현금흐름을 3개월로 정정(005930 2025 3Q
      56.5조[9M] → **22.6조**[3M] · 형제 없으면 누적인 채로 라벨) ②분기 YoY 를 `frmtrm_q_amount`
      (전년 동기 3개월)로 배선 — 그 전에는 durable 분석의 분기 YoY 가 **전부 None** 이었다
      ③`income_basis`/`cash_flow_basis` 각인(빈 값 = 구 revision = 화면에 "미표기" 표시).
    - **분기 수집 4 → 8기**(3개 사업연도 · DART 재무는 요청키 영구 캐시라 과거 분기는 1회만
      수집 · 신규 KIS 콜 0) · **`interest_coverage` 신설**(화면은 이미 읽는데 producer 가 없던
      필드 — 두 축 basis 가 같을 때만 산출. 실측 005930 2025FY 92.8x).
    - **잔여**: ①테마 클러스터 **키워드가 영속되지 않아** 테마 이름을 표시하지 못한다(멤버십
      태그까지만 — 이름 표시는 scan_orchestrator 가 키워드를 후보에 실어야 가능) ②4분기는 DART
      보고서가 없어 시계열에 구멍이 있다(연간−누적 추정으로 메우지 않음 — QoQ 는 계산 가능한
      최근 쌍을 이름과 함께 표시) ③동료표 지표는 마스터 연환산 근사이고 2층 대상 행만 TTM 정본
      ④밸류 마스터의 순이익 5바이트 절단 2건(005930·000660)은 그대로라 그 행 E/P 가 비어 있다.
  - [x] **SC-5 데스크 선별 화면 (2026-08-04 완료)**: 발굴 목록이 화면에서 "장기 축"으로 서고,
    선별 결과가 원장에 라벨로 남는다.
    - **watchlist 두 축 분리**: `classification`은 기업 투자 가설
      (core_admission_candidate·theme_tracking), `action_state`는 현재 행동
      (monitor·setup_wait·accumulating·holding·trimming·reentry_wait)만 소유한다. 과거
      `short_term_watch`·`reentry_watch` 분류는 로드 시 새 행동 축으로 마이그레이션한다. 어휘 SSOT =
      `trade/shared/contracts/watchlist.py` · 라벨 =
      `dashboard/surface_reader.py`(표시 계층) · 배급 `GET /api/watchlist/classifications` ·
      변경 `POST /api/watchlist/classify`·`POST /api/watchlist/action` → 요청 마커 →
      `surface_intake`. **스토어는 자유문자열 유지**하고 어휘 검증은 요청 표면이 한다
      (구 레코드·타 표면 호환). 따라서 코어 종목도 `reentry_wait`를 동시에 가질 수 있고,
      개별 셋업 무효화 시 기업 가설은 보존한 채 행동만 `monitor`로 되돌린다.
    - **core 스크린 등록 스탬프**: `/api/watchlist/add` 가 `classification` 을 **같은 마커**에
      싣는다(마커 2개로 쪼개면 같은 마이크로초 정렬이 uuid 로 뒤집혀 classify 가 먼저 적용→
      "활성 멤버 아님"으로 조용히 유실). 기존 분류는 **덮지 않는다**(backfill — capture_price·
      scan_strategy 의 첫 등록 provenance 보존 규율과 동형).
    - **선별 동선 직결**: core 스크린 행에 [분석 보기/분석 요청]+[♡ 관심] — 스크린 → 분석 →
      편입이 클릭 2회. 편입 경로는 늘리지 않았다(분석 정본 위 KP-3b 하나 그대로).
    - **스캔 후보 배너**: 단타 화면 상단 1줄로 장기 축 건수·등재일 표기 + 카드 앵커로 이동.
      단타 표·스캔 로직 무변경.
    - **판정 진행 셀**: "월 독립관측 N/12" — 분자는 등재일 수가 아니라 **월 환산 관측 수**
      (§SC-2 판정 계약 2항: 겹치는 21일 창은 독립이 아니다). 실측 = 0/12(등재일 1개·전 지평 PENDING).
    - 실렌더 probe(node·실 라우트 응답): 관심 19행·셀렉트 19·필터 칩 5(미분류 16) · 배너
      "20종목 · 등재일 2026-08-03 · 랭킹 2,422" · 행 액션 분석보기 8/분석요청 12 · 이미 관심이면
      ★+분류 표기 · 어휘 결손(HTTP 404)이면 셀렉트를 만들지 않고 사유를 표기(조용한 폴백 금지).
    - **잔여**: ①분류는 표시·선별 전용이며 랭킹·진입·사이징에 주입되지 않는다(의도) ②분류별
      forward 성과 비교는 미구현(표본 0 — KP-5 회전 루프에서 판정 축으로 승격 후보) ③구 레코드의
      어휘 밖 코드는 셀렉트에 그대로 보존만 하고 마이그레이션하지 않는다.
  경계: family_scores 가중 금지(§G)·기존 단타 축 무파괴·lookahead 0(신 factor는 forward 측정 전
  raw_factors 표시·분석 전용 — 랭킹 가중은 측정 후). 순서 = SC → KP-5 → KP-4 잔여(owner 확정).
- [ ] **KN AI 지식·두뇌 트랙 (owner 지시 2026-08-05 — "리포트 봇이 읽으면 좋을거같거든" → "전략
  아이디어 내서 구현해봐" → "지식이 성장하는거도 보이게·뇌구조 시각화·계속 최신화" → "완벽하게·
  codex 그록 독립검수·디자인 중요")**: 조사 = grok 실접근(KB 직접=로그인 벽·DB=404·네이버 애그리게이터
  기술 1순위나 robots/약관 비우호) → **owner 해법 채택 = 수동 다운로드 + 앱 등록(크롤링 0·리스크 0)**.
  역할 분담 확정: 로컬(Ollama)=읽기·추출·제안 생성만(구현 금지 — 14b 코딩 품질 사고 방지) ·
  owner=채택 판정 · Claude=채택분 정식 게이트 구현(prior-first·family 비움·forward 측정). 지식 성장
  = 파인튜닝 아님(로컬 비현실) — RAG 지식 베이스(외부 지식+자기 경험 2축, 판단 시점 주입).
  - [x] **KN-0 리포트 인박스 (2026-08-05 구현)**: `data/inbox/reports/` PDF 드롭 + 데스크 업로드
    (`POST /api/reports/upload` — raw PDF 바이트. multipart 미사용 = `python-multipart` 미설치 실측,
    의존성 추가는 owner 승인 사항) → 분석 워커 드레인(`_drain_broker_reports`) → 텍스트 추출
    (**추출기 실측: 파이썬 PDF 의존성 전무 → 시스템 poppler `pdftotext` 26.04.0 subprocess · 설치 0**)
    → 종목 매칭(코드=HIGH·종목명=MEDIUM·여럿/부재=UNMATCHED+후보) · 메타(증권사·발행일·목표가·의견 —
    후보가 갈리면 값이 아니라 사유) · Ollama qwen2.5:14b 요약(JSON 스키마 검증) →
    `data/observe/broker_reports/<코드|UNMATCHED>/<sha256>.json`(`broker_report.v1`) → 분석 화면
    "증권사 리포트" 카드 + 편입 계획 폼 힌트 + UNMATCHED 목록. 원문은 `processed/`로 이동(삭제 0) ·
    내용 해시 디듀프 · 크롤링/외부 fetch 0 · 주문 비연결. 실스모크 = 한글 리포트 PDF 1건 관통
    (005930 HIGH·KB증권·2026-08-05·92,000원·매수·요약 3축, 80.6s). 구현 사실 = strategy/README §KN-0.
    잔여: UNMATCHED 수동 종목 지정 UI · 스캔 이미지 PDF(OCR) · advisor 주입(KN-2).
  - [x] **KN-1 전략 추출+제안 카드 (2026-08-05 구현)**: 인테이크가 `doc_kind` 를 먼저 가른다
    (휴리스틱 + Ollama 1턴 · **엇갈리면 UNKNOWN** — 찍지 않는다) → `STRATEGY_MATERIAL` 이면 전략
    후보 추출(별도 턴 · 문서당 최대 5 · 이름+진입 중복 병합) → 카탈로그 자동 대조
    (`trade/strategy/catalog_match.py` — 26 개념 축이 실존 엔진/검색식/playbook 키를 지목, 드리프트
    가드 테스트가 참조 실존을 강제) → `data/observe/strategy_proposals/<id>.json`
    (`strategy_proposal.v1`) → 데스크 시스템 레일 "전략 제안" 카드(신규·변형 앞줄 · EXISTS 는 접기 ·
    채택/기각 버튼·기각 사유 필수) → `POST /api/strategy_proposals/decision`.
    **판정은 신규 쪽으로 보수적**: 진입 축 1개만 겹치면 EXISTS 가 아니라 VARIANT 이고, LLM 보조
    대조는 판정을 **신규 방향으로만** 움직인다(`more_novel` — LLM 단독 EXISTS 금지. 새 아이디어를
    묻는 오류가 더 비싸다). **주입 방어**: 격리 시스템 프롬프트 + 산출물 검열(지시문·비밀·경로·한자)
    → 오염 필드는 제안째 폐기. 자동 주입 경로 0 = `tests/unit/test_strategy_proposal_no_auto_injection.py`
    (카탈로그 불변 컨테이너·소비자 allowlist·order-path 비참조·write 대상 AST 검사).
    실스모크(실 Ollama qwen2.5:14b): 전략 PDF → `돌파 매매` VARIANT(SWING_BREAKOUT 지목)·
    `야간 거래대금 반전` NOVEL · 주입 PDF → 지시·비밀 유출 0. **실가동에서 잡은 결함 2건 수리** —
    ①모델이 인용문에 중국어 자기-지시문 삽입 → 한자 검출 폐기 ②같은 전략 2회 산출 → 중복 병합.
    잔여: 실행 시간(문서 1건 3턴 = 실측 32~244초)·UNKNOWN 문서 전용 카드·KN-4 교차검수.
  - [x] **KN-2 지식 베이스+advisor 주입 (2026-08-05 구현)**: `data/knowledge/<kind>/<해시>.json`
    (`knowledge_item.v1` — SYMBOL_THESIS·SECTOR_VIEW·STRATEGY_NOTE). **자동 유입 = 재사용**(LLM 추가
    호출 0): KN-0 리포트 요약 → 종목 논지(섹터는 KIS 마스터로 해소·추측 0) · KN-1 제안 → 전략 노트
    (채택 여부 무관). **초기 주입 지점 2곳(실측 후 배선)**: ①`position_advisor`(보유 조언 — 그 종목·섹터
    지식) ②`interpretation_brief`(해석 브리핑 — 시장 수준이라 최신순. 이 브리핑의 `add_caution` 이
    `position_manager` 불타기 보류로 소비되는 **실제 판단 경로**다). 상위 3건·발행일 최신 우선·총
    2,500자 상한·**격리 자료 블록**(사용자 payload 한 키 — 시스템 프롬프트 무접촉)·**0건이면 블록
    자체 없음**. 지식은 양쪽 **캐시 지문에도** 들어간다(넣고 지문에서 빠뜨리면 쌓아도 판단이 안 바뀜).
    오염 방어는 KN-1 검출기를 `trade/shared/utils/text_hygiene.py` 로 승격해 **한 벌만** 쓴다(등록 시
    1차 세척·주입 시 2차 확인). 🔴 안전 불변: advisor 출력 어휘·검증·권한 무변경 = `tests/unit/
    test_knowledge_injection_guards.py`(주입 자리·검증기 비참조·빈 블록 금지·주문/관리 경로 비참조).
    데스크 = `GET /api/knowledge` + 시스템 레일 "지식 베이스" 미니 카드(건수·커버 종목·최근 학습 피드).
    실스모크: 리포트·전략 PDF 재드롭 → 지식 4건 자동 축적 → 005930 조언 프롬프트에 자료 블록 3건
    (1,027자) 주입 확인 · 오염(지시문·한자) fixture 등록 거부 확인.
    이후 `company_research_advisor`와 사람 확정 전용 `thesis_draft`도 같은 격리 계약으로 추가됐다.
    **실가동에서 잡은 결함 2건 수리** — ①전략 자료가 SYMBOL_THESIS 로 새어 남의 종목 논지가 될 뻔
    (doc_kind 게이트 추가) ②한국어 부분문자열 오배정("백**테스**트"→종목 '테스' 095610)으로 문서가
    남의 종목에 등록됨(낱말 경계 요구 — KN-0 매처 근본 수리). 잔여: 러너 실가동 주입 관측(러너 미가동)·
    KN-3 성장 시각화·advisor 응답 품질 변화 측정(표본 축적 후).
  - [x] **KN-2b 로컬 하이브리드 검색 승격 (2026-08-13)**: canonical JSON 위에 재생성 가능한
    SQLite FTS5(BM25) + 로컬 `qwen3-embedding:0.6b` dense cache를 만들고 RRF로 결합한다. 종목·섹터·
    kind 필터와 오염 검사를 검색 전에 강제하며 후보≤3은 임베딩 호출 0, 호출 뒤 모델 즉시 unload다.
    실물 3건 index/embedding/RRF 관통, 단위 fixture는 남의 종목 pre-filter·index count·dense cache를
    검증했다. 정형 시세·재무·수급은 vector 대상이 아니며 exact fact sheet를 유지한다.
  - [x] **QL 시세 폴 루프 (2026-08-05 구현 · owner "현재시세·전일 대비 %가 안 나오네" + "검색한 한
    종목은 그 시간 실시간으로")**: 분석 워커가 계정없는 시세 키로 2단 폴
    (`trade/application/quote_poll.py`) — ①기본 60초: 보유(core+shadow)∪목표∪관심, 상한 50
    (초과분은 **사유 기록** · 우선순위 보유>목표>관심) ②활성 조회 7초: 데스크가 분석 화면에서 남긴
    "보는 중" 마커(`data/state/quote_watch/` · TTL 2분 · 30초 재발행)의 종목만. 산출 =
    `data/state/quote_poll.json`(부분 갱신 — 못 받은 종목의 옛 값을 지우지 않는다). **값은 KIS 응답
    필드 그대로**(`stck_prpr`·`prdy_vrss`·`prdy_ctrt`, 부호는 `prdy_vrss_sign` — 2026-08-05 라이브
    probe 로 80필드 확인). 기준가(`stck_sdpr`) 교차검산이 어긋나면 **값을 고치지 않고 플래그**.
    장외 = 기본 폴 0(콜 0)·보는 종목만 60초 갱신 + `OFF_HOURS` 각인("장외 시세(마지막 체결)" 라벨).
    데스크 = `GET /api/quotes`(행별 나이·STALE=3×주기) + `POST /api/quote_watch` + 분석 헤더 실시간
    슬롯·관심종목 표·포폴 목표 표(현재가 열 신설). 국장 빨강↑/파랑↓·미장 초록↑/빨강↓ 관례 유지.
    **실스모크(장중 10:45~10:46 KST)**: 관심 19 + 보유 1 = 20건 중 19건 2.5초 폴(현대건설 +6.60% ·
    HD현대마린엔진 +11.22% · GS -0.72% 등 실시세) · 활성 조회 연속 갱신 간격 **7.1초**(247,000 →
    247,500 실시간 변동) · 검산 불일치 0. **실가동에서 잡은 결함 1건 수리**: shadow book 의 키는
    종목코드가 아니라 포지션 id(`439960|S10_wyckoff_spring`)라 KIS 가 `rt_cd=2 OPSQ2002` 로 거절 →
    `positions[*].position.symbol` 에서만 읽도록 수리. **2026-08-06 미장 폴 배선 완료**: DAY/PRE/
    REGULAR/AFTER/CLOSED를 거래소 캘린더로 판정하고 활성 세션 가격 하나+최근 완료 정규장 종가만 표시한다.
    잔여: 성과 리뷰/후보 카드 시세 열·무료 KIS와 통합 SIP의 데이터 품질 비교 측정.
  - [x] **QP 편입 폼 AI 프리필 (2026-08-05 구현 · owner "목표익절가 사람이 정해야 하는거고 흠")**:
    편입 폼에 목표가 후보 칩 4종(`dashboard/thesis_prefill.py` · `GET /api/portfolio/thesis_prefill`)
    — ①컨센서스 평균(분석 정본 · **stale 이면 칩 없음**) ②증권사 리포트 목표가(KN-0 **첫 실용
    소비처** · 증권사명·발행일·원문 병기) ③기술적 저항(52주 고가·볼린저 상단 — **현재가 위쪽만**)
    ④참조 배수(+15/+30% · "참조 눈금(근거 아님)" 라벨). 각 칩 = {값·출처·as-of·현재가 대비 상방},
    소스 없으면 **칩 자체가 없고** 사유를 말한다. 현재가는 QL 폴 우선(러너 무관).
    논지·무효화 초안 = `trade/application/thesis_draft.py`(`POST /api/portfolio/thesis_draft` ·
    **버튼 트리거 동기** — 같은 화면의 조언 경로와 같은 형상이라 새 job 종류 0. 폼 열 때 자동 호출
    안 함). 재료 = 분석 정본 + 목표가 후보 + **KN-2 지식**(검색·격리 블록·오염 방어 전부 재사용),
    산출 실패는 502 + 사유(빈 초안 위장 0), 라벨 = "AI 초안 — 검토·수정 후 대표님이 확정합니다".
    RETARGET 은 목표가 입력란이 없으므로 **읽기 전용 참고 줄**(비중 변경 전 익절 목표가 재검토).
    🔴 **자동 제출 0**: 칩·초안 핸들러가 제출 함수를 부르지 않음 + 프리필/초안 모듈이 편입 요청
    producer 를 호출하지 않음 + 제출 버튼 1개 — 셋 다 `tests/unit/test_thesis_prefill.py` 가 AST·
    소스 검사로 강제. 실스모크: 000660 칩 5종(컨센서스 3,352,273원 +95.1% · 52주 고가 2,987,000원 ·
    볼린저 2,463,752원 · 참조 2종) · 005930 칩 5종(시세 폴 값 + "지연" 라벨) · 실 Ollama 초안 48초
    생성(지식 2건 참고). 잔여: 14b 초안 품질(사실 시트에 없는 "반등 중" 류 완곡 추론 — 라벨과 사람
    수정이 방어)·리포트 등록 종목의 칩은 실 등록분이 있을 때만 관측됨.
  - [x] **KN-3 AI 두뇌 시각화 + 데스크 디자인 일괄 (2026-08-05 구현)**: 레일 2개 신설.
    ①**AI 두뇌**(`renderBrain`) — 구조도(SVG · 노드 8: 인박스→문서처리→지식베이스/경험축 →
    주입점 3[보유 조언·해석 브리핑·편입 초안] + 미장축) · **실배선 실선 5 · 미배선 점선 1 + "예정"
    라벨**(있는 척 0) · 노드 수치는 기존 API 실값(`/api/knowledge`·`/api/strategy_proposals`·
    `/api/core_screen`·`/api/portfolio`) · 성장 곡선(canvas — 지식 registered_at 누적 시계열
    `growth_series` 신설 + 경험 축[자본곡선 일수·스크린 forward N/12]) · 최근 학습 피드 10건 ·
    두뇌 스펙(현재 14b·역할 경계·3090 경로 — **인용 라벨** 명시, 이 화면이 재측정한 값 아님).
    SVG 를 고른 이유 = 라벨 선명도 + **렌더 결과를 구조로 단언 가능**(canvas 는 픽셀이라 불가).
    ②**자료실**(`renderLibrary`) — 전역 업로드(아무 PDF · 분류는 AI) · 처리 피드(파일→분류→추출
    요지) · 종류별 필터(종목/전략/미분류) · `GET /api/reports/library` 신설. 종목 분석 화면 리포트
    섹션은 **조회 전용**으로 바꾸고 업로드 핸들러를 제거(죽은 코드 0) → "자료실에서 업로드" 링크.
    ③**우쏠림 수리(owner 스크린샷)**: CSS 한 자리로 클래스 수리(`td.num` = tabular+nowrap ·
    `td.l` wrap · `tr.rowsub` 서술 전용 줄) + 전수 스캔 10건 중 **장문이 수치 행에 섞인 4건**을
    rowsub 로 분리(forward 측정 표[미도래 사유·종가기준 IC] · 포폴 목표 표[근거·퇴출 계획] ·
    core 계획 익절 표[메모] · 체결 표[사유]). 나머지 6건은 짧은 토큰이라 CSS 로 충분(목록 보고).
    실렌더: 노드 8·겹침 0·실수치 표기 · 성장 곡선 "축적 시작 2026-08-05 — 1일째" · 자료실 3경로
    (업로드·목록·빈 상태) 전부 확인. 잔여: KN-4 교차검수(lead) · 성장 곡선은 표본 1일이라 기울기
    무의미(정직 문구로 표기) · 내 계좌 메모 열은 CSS 처리까지.
  - [x] **KN-4 모델-독립 교차검수 + 수리 (2026-08-05)**: codex+grok 양 채널 REFUTE → lead 재판정
    → **S0 0건**(주문 권한 돌파 없음 · 안전 불변식 유지) · S1 4건 + S2 6건 + S3 1건 수리 완료.
    수리의 공통 뿌리 하나 = **방어 비대칭**(한 경로만 막혀 있었다).
    · **S1-1 hygiene 근본 강화**(`trade/shared/utils/text_hygiene.py`): 검출 전 **정규화 선행**
      (zero-width 제거 + NFKC 전각→반각) + 비밀 어휘 **구분자 제거본** 매칭(`KIS-APP-KEY`·
      `App-Secret`) + 한국어 패러프레이즈(지시사항 무시·규칙 잊기·개발자 모드·시스템 메시지·
      역할 전환·화자 우선권 주장). 정규식을 늘리는 것보다 **입력을 한 형태로 접는 것**이 우회
      표면을 줄인다. 우회 10종 전수 검출·정상 매매 어휘 과탐 0(`test_hygiene_hardening.py`).
    · **S1-2 요약 경로 대칭**: `_validate_summary` 가 스키마만 보던 것을 전 필드 hygiene 으로
      바꾸고 **1건이라도 오염이면 요약 전체 폐기**(전략 추출과 같은 규율).
    · **S1-3 advisor 출력 hygiene**: `validate_advice` 가 headline 오염이면 전체 폐기, 목록·선택
      필드는 항목 폐기 + `hygiene_dropped` 사유. **출력 어휘·권한은 무변경**(폐기만) — "한 항목도
      안 버린다" 주석을 "하우스 불변식으로는 안 버리되 오염은 예외"로 정정.
    · **S1-4 전략 노트 증폭 캡**: 종목 질의에서 STRATEGY_NOTE 최대 1건 + "전 종목 공통 참고" 라벨
      (축이 없어 모든 종목에 뜨던 것이 오염 시 전 종목 배경을 채우는 경로).
    · **S2**: 활성 워치 상한 5 + 마스터 실존 검사 · `quote_poll` 이상치 가드(±40%·비현실 절대값 →
      INVALID 라벨 · 화면/프리필 후보 제외) · 영문 낱말 경계(`ABCNAVERDEF`→NAVER 차단) + 2글자
      한글명은 코드 필수 · 업로드 **스트리밍 상한**(헤더 위조·부재에도 20MB 초과 즉시 중단) ·
      워커 틱 순서 수리(시세 폴을 리포트 LLM **앞**으로 — 리포트 1건 32~244초가 시세를 굶기던 것) ·
      두뇌 구조도 계량 정직화 3건(인박스=리포트 API 실값 · 편입 초안="버튼 트리거·영속 0" ·
      보유 조언="대상 종목 수").
    · **S3**: 발행일 = "발행일/Report date" 키 인접 우선(머리 최초 날짜는 폴백).
- [x] **SU 미장 종목분석 트랙 (owner 지시 2026-08-05 · 2026-08-06 운영 폐쇄 — "일단 종목분석만 미장도 가능하게 해두자
  미장도 데이터 수집 국장처럼 풍부하게 될 수 있는지 조사")**: 2트랙 조사 완료(내부 researcher +
  외부 grok 실측·1차 URL 인용). **판정 = 7축 중 5축 국장급~이상 가능**(재무는 SEC companyfacts
  분기 시계열 실측 확정으로 국장 이상·시세/밸류는 KIS 해외 TR·공시/사업 SEC·뉴스/실적일 Finnhub),
  2축은 성격 상이(컨센서스 = 무료 정본 부재·Finnhub 부분 / 수급 = KR 일별 등가 부재 → 미국식
  재정의: FINRA 공매도 반월+13F 분기+Form4 내부자 — 전부 무료·지연 정직 표기). 내부 = 계약 이미
  시장 중립(loader 14슬롯 주입식 — US 전용 계약 신설 불요)·차단 지점 3+1(job KR 강제
  `analyze_symbol_jobs.py:158-161`·라우트 market 미전달 `app.py:1335`·데스크 검색 KR 마스터 전용
  `universe_reader.py:20`·통화 게이트 `company_analysis.py:1572` PBR/BPS 차단). 삭제된
  `kis_us_screener` 복원은 비권장(100행 캡 — 스크리너지 단일종목 조회 아님). 조사 원문 =
  scratchpad grok_us_data_research.md·us_flow/data_apis.md(2026-07-18) 갱신 근거.
  - [x] **SU-1 경로 개방+골격 (2026-08-05 완료)**: 미장 종목을 데스크에서 검색→분석까지 한 경로로
    관통했다. **US 전용 계약 0** — 기존 14슬롯 loader 계약에 US loader 만 끼웠다.
    - **job market 축**(`analyze_symbol_jobs.py`): `ANALYSIS_MARKETS=(KR,US)` · 심볼 문법·정규화
      SSOT = `validate_analysis_symbol`(KR 6자리 숫자 · US `[A-Z][A-Z.-]{0,5}` 대문자 — CLI·라우트가
      같은 함수를 부른다) · **구 job(market 키 부재) = KR** 하위호환 · candidate_pin 은 KR 전용
      (원화 시총·KR 수급이 실린 pin 이 다른 시장 분석에 섞이는 경로를 계약에서 차단).
    - **producer** `trade/application/produce_us_company_analysis.py`: 현재가(HHDFS00000300) +
      일봉 **BYMD 커서 페이징 750봉**(1콜 100행·경계 중복 1행 dedupe) + 1분봉 **KEYB/NEXT 페이징**
      1회 → 1·5·15분 동시 리샘플(**KR 리샘플러 재사용** — TF별 공급자 재호출 0) · `ChartSeries(market="US",
      timezone="America/New_York")` · 기술지표·레벨·낙폭은 KR 과 같은 계산(중복 제거: KR producer 의
      전고점 낙폭을 `build_company_analysis.compute_drawdown_from_high` 로 승격해 공유).
      페이징 계약은 us_flow/observe/research.md §C 실측(probe 2026-07-12) 그대로.
    - **미배선 축은 영수증**: 재무·사업·공시·뉴스·컨센서스·수급·공매도·지배구조·신용잔고 = 값 None +
      UNSUPPORTED + **소유 트랙 사유**("SEC EDGAR…SU-3" 등). 데스크 7탭의 KR 전용 빈-상태 문구
      (“KIS 투자의견이 수집됩니다”·“공시(DART)”)를 producer 영수증 소비(`anlBlankBlock`)로 교체 —
      미배선을 KR 안내로 덮던 자리를 사실로 바꿨다(§3-O⑤).
    - **통화 2축**: `CompanyIdentity.market_cap_usd` 신설(candidate_schema 의 KRW/USD 분리 규율과
      동형 — 원화 축약 포맷터가 달러를 렌더하는 침묵 오염 차단) · 데스크는 분석 정본의 market 으로
      분기(`fmtBigUSD`·`fmtPrice`). 전면 통화 게이트는 SU-4.
    - **검색**: `data/state/us_universe_master.json`(NASDAQ 심볼 디렉터리 파생·ETF/Test 제외·6,175종목
      — 2026-08-23 실물 정정, 구 6,970 은 필터 v3 이전 수치)
      producer = 분석 워커 하루 1회(keyless) · consumer = `dashboard/universe_reader.py`(대시보드는
      **us_trade 를 import 하지 않는다** — KR 마스터와 같은 producer/consumer 분리). 검색 행에
      `analysis_market` KR/US 배지, 그 값이 분석 요청의 시장 축이 된다(표면이 티커 모양으로 추측 0).
    - **실스모크 AAPL(2026-08-05 KST 08:44 · 주문 0콜)**: 일봉 750(2023-08-08~2026-08-04)·15분 199봉
      (3.5세션·완료구간만 — PIT 19:44 ET 에서 19:30 버킷 정상 제외)·가격 $310.40·시총 $4.515T·
      섹터 Technology·ATR $9.86/RSI 45.4/매물대 LIGHT · durable `US_AAPL.json` + 스냅샷 33건
      (KR 32 무회귀) · 7탭 실렌더(node·실 라우트 응답) 전부 정상.
    - **잔여**: ①차트 캔들 색이 국장 관례(빨강↑) 고정 — 미장 서양식 분기는 SU-4 통화/표기 일반화와
      함께 ②~~베타·잔차변동성은 US 지수 일봉 캐시가 없어 미산출~~ → **해소(2026-08-23)**: 미장
      벤치마크 SPY 일봉 캐시 producer 신설(`trade/application/us_index_history.py` — KIS 해외
      일봉 `HHDFS76240000`·`SPY@AMS`·완료봉만·콜드 6콜/재실행 0콜) → `analyze_us_once` 가
      갱신·판독해 `produce_us_company_analysis(benchmark_*)` 로 주입 → 베타 6필드 산출.
      KR 지수 대체는 계속 금지(시장별 선택 = `_benchmark_for_symbol` 단일 지점). 실측은 다음
      US 분석 실행에서 확인
      ③BPS/PBR 은 해외 현재가 응답에 주식수가 없어 재무 배선(SU-3) 뒤 ④가동 중인 데스크 프로세스는
      재시작해야 US 검색이 보인다(템플릿은 요청마다 읽어 즉시 반영·Python 모듈은 아님).
  - [x] **SU-2 Finnhub 무료 티어 4축 (2026-08-05 완료)**: **probe 확정**(실호출 · scratchpad):
    `/stock/metric?metric=all`·`/stock/profile2`·`/company-news`·`/stock/recommendation` = **무료 200 OK** ·
    `/stock/price-target` = **403 프리미엄**(목표가 축 UNSUPPORTED 사유). 기존 `finnhub_client.py` 확장
    (parse_basic_financials·parse_company_profile·parse_recommendation_trends + 4 fetch 메서드 · company-news
    는 `/news` 와 형상 동일 → parse_news 재사용 · httpx query 토큰 음소거는 analyze_stock 상단이 이미 처리).
    순수 어댑터 = `trade/application/finnhub_analysis_loaders.py`(SEC 파일 무접촉). **데스크 배선**: 뉴스
    (NewsFact)·사업(profile2 메타 1건)·컨센서스(의견 집계 — 증권사별 목표가는 무료 부재라 `ConsensusSnapshot`
    에 `recommendations` additive 확장, opinions 없이 집계만 · 데스크 cons 탭 US 분기 = 매수/보유/매도 막대 +
    "국장 컨센서스보다 밀도 낮음" 라벨). **SU-3 통합 판정**(둘 다 착지): 재무·밸류는 **SEC 우선**(PER/EPS =
    SEC compute_valuation · PBR 은 SU-4) · SEC 가 종목을 못 덮으면(CIK 부재) **Finnhub Basic Financials
    스냅샷 폴백**(연간 비율만 = 통화 중립 → 재무 탭 무해)이 재무를 채우고 그때만 밸류에 Finnhub 연간 PBR 보탬
    ("SEC 미배선 시 Finnhub 단독" 정확 이행). **실 AAPL 스모크**(2026-08-05 · 주문 0콜): news 12·business·
    consensus(집계 4월) LIVE · valuation PER 41.5(SEC EPS 7.46) · PBR null(SEC 경로). 전수 green.
  - [x] **SU-3 SEC EDGAR 정본 재무 (2026-08-05 완료)**: `us_trade/observe/providers/sec_edgar_client.py`
    신설 — 무키·UA(`STOCKBOT research <상수 메일>`)·10req/s 스로틀. 티커→CIK 맵(`data/state/us_cik_map.json`
    일 캐시) + **companyfacts 1콜**(us-gaap 전 개념)로 **분기 8기 + 연간 3기** `FinancialPeriod` 시계열을
    DART 경로와 **같은 깊이**로 정규화: 매출총이익률·ROA·부채비율·유동비율·YoY·FCF·순차입금·이자보상배율.
    **누적/단일 분리 규칙**: 손익·EPS 는 10-Q 가 당분기 3개월 직접 발행(duration ~90) · 현금흐름은 연초
    누적만 발행 → 형제 분기 **차분**으로 3개월 정정(DART `resolve_quarterly_cash_flow_basis` 와 동형).
    **태그 이질성** 폴백 병합(구 `Revenues` vs 신 `RevenueFromContract...`)·정정 filing 은 filed 최신 우선
    dedup·회계연도/분기 라벨은 relabel 되는 `fy`/`fp` 대신 종료일+회계연말로 자체 도출. `NetIncomeLoss` 는
    이미 지배주주 귀속(DART 역산 불요). 통화 USD 각인. producer(`produce_us_company_analysis`) 재무 loader
    를 SEC 로 교체 → `compute_valuation` 이 **E/P(PER)·EPS** 자동 파생(통화 무관)·`compute_piotroski` 가
    **F-Score** 자동 파생(bonus). **실 SEC 스모크**: AAPL(CIK 320193)·MSFT(789019) 분기 8기+연간 3기 실값,
    companyfacts 1콜/종목·주문 0. 데스크 요약탭은 PER/EPS/F-Score/시총(USD) 정상 렌더(SU-1 이 이미 USD 축).
    **잔여**: ①B/P(PBR)는 주식수·통화 게이트로 SU-4 ②재무 탭 상세표 금액열은 `fmtBigKRW`(USD 축약 분기 = SU-4)
    ③공시(submissions)·사업(10-K Item 1) = SU-3b 로 좁힘(재무 집중)
  - [x] **SU-4 통화 일반화 + PBR 정본화 + 데스크 통화 분기 (2026-08-05 완료 · 묶음 1~3)**:
    ①**통화 게이트 일반화** — `compute_valuation` 의 `currency=="KRW"` 하드코딩 → **재무통화 ==
    가격통화**(`MarketSnapshot.price_currency` 축 additive). KR 무회귀 **증명**: 005930/005380 durable
    `price_currency="KRW"` 스탬프 전후 005930/005380 고정 경제 입력 fixture에서
    pbr/bps/per/net_debt/이자보상·reference 판정 **값 동일**을 회귀 테스트로 고정했다. 직렬화에는
    additive `price_currency`가 생기므로 byte 동일이라고 부르지 않는다(미표기 구 durable 은 bps None — 지어내지 않음).
    KR producer=KRW·US=USD 스탬프.
    ②**PBR 정본화(lead 판정)** — SEC 정본 종목 PBR = **SEC 최신 재무상태표 자기자본(StockholdersEquity)
    ÷ 주식수(WeightedAvgDiluted, dei 폴백) = BPS → 현재가/BPS**(`_valuation_builder` · `latest_book_value_inputs`).
    실측(AAPL): 최신 분기 BS 자기자본 $107.52B(2026-06-27) ÷ 14.75B주 = BPS $7.29 → PBR 42.44(가 309.38).
    Finnhub 연간 PBR 은 SEC 미덮음(CIK 부재) 폴백만. `pbr_source`/`bps_source` provenance(self|sec|finnhub).
    ③**데스크 7탭 통화 분기** — 재무 annual/quarterly/영업현금/순차입금 금액열 `fmtBigKRW`→`fmtBigMoney(·,mkt)`
    (US=T/B/M), BPS US=$표기, 분기 헤더 DART↔SEC, 수급 "출처: KIS 공식 TR" 노트 US 분기, 분기차트 Y축 통화.
    무키 콜: SEC 2콜(tickers+companyfacts)·403 0건. 전수 14,544 통과·ruff 0.
  - [x] **SU-4b 미국식 수급 (2026-08-05 구현·실데이터 검증 완료)**: FINRA 반월 short interest+
    SEC 주식수 분모, RegSHO 최근 공개 거래일 복구(최신 미게시 CDN 403은 이전 완료일로 진행·전부 403이면
    BROKEN), Form 4 raw ownership XML의 비파생 공개시장 P/S, PIT acceptance-time fenced structured
    Schedule 13D/G, SEC companyfacts 실제 자사주 집계와 EPS 분모 희석 proxy, 공식 분기 Form 13F bulk
    corpus+CUSIP 기관보유를 별도 축으로 배선했다. AAPL 실산출 `analysis_3f4aaa3ae60061aa4b2c3998`:
    governance/short/short_flow/institutional_ownership LIVE, Form 4 P/S 14건, Schedule 13D/G 3건,
    자사주 8기간, 희석 proxy 8기간, 13F 2026-03-31 6,011 manager·9,359,437,941주, 주문 호출 0.
    **정직한 비등가 경계**: 미국 종목별 신용잔고와 KR식 일별 투자자 순매수는 공식 공개 원장이 없어
    UNSUPPORTED; 13F를 flow로 변환하지 않는다. CB·워런트·RSU 전량 잠재희석과 이사회 자사주 승인
    이벤트는 filing-native 주석/본문 없이는 주장하지 않고 각각 proxy/actual 집계만 표시한다.
  - [x] **SU-3b SEC 공시·사업 + 미장 동종 시총 문맥 (2026-08-05 완료)**: issuer submissions JSON을
    acceptance timestamp로 PIT fence하는 공용 client를 Form 4·Schedule 13D/G·공시·10-K 탐색이 공유한다.
    8-K items/10-Q/10-K를 SEC archive 원문 링크와 함께 공시 축에 싣고, 10-K Item 1은 TOC를 제외한
    본문 전 구간에서 균등 발췌한 **영문 원문**만 표시한다(자동 요약·번역 없음). 계약에는 accession/form/
    filed/source URL provenance를 additive로 추가하되 DART 14자리 접수번호 검증은 유지했다. NASDAQ screener
    캐시의 동일 industry를 USD 시총으로만 순위화한 `CAP_ONLY` 문맥도 추가해 US 행에 KR E/P·ROE·S/P를
    가장하지 않는다. **AAPL 실산출** `analysis_9ac6d105e684864fec35c33d`: business/disclosures 포함 기존
    실축 LIVE, 공시 20건·사업 발췌 4건·Form 4 P/S 14건·Schedule 13D/G 2건·자사주/희석 proxy 각 8기간·
    13F 6,011 manager/9,359,437,941주, 동일 산업 시총 1/11, 주문 호출 0. 남은 UNSUPPORTED는 미국에
    공개 종목별 등가 원장이 없는 일별 투자자 flow와 신용잔고뿐이다. 이사회 승인 이벤트와 CB·워런트·
    RSU 전량 잠재희석은 actual/proxy와 다른 filing-native 심화축이므로 추정하지 않는다. 전체 검증은
    14,587 tests collected 중 **14,585 passed·2 skipped**, ruff/diff/aibrain green. 데스크 PID 72491→5824,
    `/desk`·`/api/ops`·`/api/surface` 200, code stale=false, runner off를 확인했다.
  - [x] **SU-5 시장 데이터 운영 폐쇄 + 1·5분봉 (2026-08-06)**: 러너와 데스크 워커의 시장 refresh를
    `refresh_desk_market_data` 한 진입점으로 통합하고, `quote_poll`의 신선한 mark를 surface에 overlay했다.
    워커는 KR 시장/업종 투자자 수급·종목 공매도 잔고와 US PRE/CLOSE 자동 스캔을 주문 권한 없이 갱신한다.
    13F는 종목별 임시 캐시가 아니라 공식 bulk 전체를 immutable SQLite 세대로 인덱싱했다(2026-03-31,
    CUSIP 24,790·holding 2,565,189행·submission 9,716건; PUT/CALL·비주식 제외 사유 집계).
    차트는 KR/US 모두 1분 원천 1회에서 1·5·15분 exact revision을 만들고 `MarketSnapshot` multi-pin에
    기록한다. surface에는 초기 15분만 내장하고 dense 1·5분은 `/api/stock/chart`가 immutable store에서
    exact id로 읽어 snapshot 비대를 막았다. 실호출은 005930 1m/5m/15m=1,550/313/109봉,
    AAPL=1,920/385/129봉이며 두 분석 모두 주문 호출 0. 세션 헤더는 시간상 활성 세션 하나와 최근 완료
    정규장 종가만 표시하고, 확장장 등락률은 그 정규장 종가가 검증된 경우에만 계산한다. US CLOSE 후보는
    다음 NYSE 거래일 20:00 ET까지 유효하며, 만료된 후보와 done marker 조합은 자동 재생성한다. 실가동
    복구 스캔은 6,164종목→봉 6,160→quality 5,933→liquidity 2,570→typed 1,175→후보 25였고,
    yfinance stale 196·누락 4 때문에 품질은 정직하게 WARN으로 남겼다(`run_id=0055d07b2512`).
  - [x] **SU-6a 미장 종목분석 포지셔닝 α (2026-08-13 구현·실데이터 검증)**: 빈칸(일별 투자자·종목 신용)을
    KR 등가로 위조하지 않고, **미국 포지셔닝 축**을 두껍게 해 분석 밀도를 올린다. 세부 계약 =
    `us_flow/observe/plan.md` §SU-6. **α(신규 API 신청 0)**: Short pressure 카드 · 13F QoQ 보유 변화
    (flow 사칭 금지) · Form4 90일 요약 · 13D/G 이벤트 · Finnhub 실적 헤더 · 데스크 수급탭→포지셔닝 UX.
    α는 SEC 13F 공식 최신 두 filing-window 자동 발견·immutable 병합, 양 분기 제출기관만의 QoQ,
    FINRA short pressure, Form 4 90일·13D/G, Finnhub 종목필터 120일 실적 캘린더, US 전용 포지셔닝
    화면까지 완료했다. AAPL=`13F 2026-03-31 vs 2025-12-31`, 비교가능 8,596기관·coverage 97.33%·
    -207,596,028주(-2.56%), 다음 실적 2026-10-28 AMC, 주문 0. 005930 실재분석도 전 수급축 LIVE·주문 0.
    **β(미착수·보유 키 소비)**: surprise 이력 · peer 밸류 · sector 상대 · FRED/AV 매크로 1줄 · 키 유효성 probe.
    **γ(owner 유료 게이트)**: stock-loan·options·SIP/목표가 premium — multi-session 측정·운용 병목 후에만.
    정직 한계 유지: `investor_flow`/`credit_balance` UNSUPPORTED, 13F 종목 연결은 structured 13D/G에서
    단일 CUSIP을 정본 확정한 경우만 LIVE. 스캔 yfinance WARN은 SU-6d 분리 큐.
- [ ] **KP-5 성과 기반 회전 루프 (owner 운용 철학 재정의 2026-08-04 — 설계 = strategy/plan.md
  §운용 철학 재정의)**: "무조건 홀딩 기각 — 공격적 회전". ①**sell-down 기각 종결 반영 완료**
  (거버너 = 매수 스로틀 전용 확정 — 코드·테스트·화면 문구 확정형 전환) ②~~core 편입 시 **exit
  thesis** 의무화~~ **KP-5a 완료(2026-08-05)** — `ExitThesis` 계약(목표가·도달 행동 TRIM_TO_HALF|
  FULL_EXIT·편입 논지·논리 무효화 조건·재평가 기한[기본 90일 = §KP ④ 재구성 분기]) · 계약은
  `PortfolioTarget.exit_thesis=None` 허용(구 저널 재구성 보존)이고 **의무화는 ADMIT job**(계획 없는
  편입 거부) · `TARGET_ADD`/`TARGET_RETARGET` 사건에 계획 동봉 → 저널 재생·부분 커밋 자가치유가 계획을
  복원 · 정합 센서가 "계획 잃은 스냅샷"을 GAP 으로 판정 · REMOVE 어휘 `thesis_target_reached` 신설
  (매도 하드 차단이 막는 무계획 현저성 매도와 다른 축임을 계약 주석에 명문) · 데스크 편입 = 2단계
  (계획 폼 → 제출)이고 어휘·기본값·길이 상한은 전부 서버 값 · 목표 표 "퇴출 계획" 열(목표가·거리
  [신선 마크 있을 때만]·행동·기한) · 계획 없는 구 목표는 빈칸 대신 사유. 실렌더 probe(node·실
  라우트 응답): 옵션 2·기본 절반 선택·기한 90 프리필·필수 미입력 4종 거부(요청 0건)·제출 payload
  계약 일치·표 열 수 8=8·거리 결손 사유 표기. RETARGET 계획 갱신은 계약·워커만 지원(데스크 폼 없음 —
  비중 변경이 계획을 지우지 않는 보존 규칙은 테스트로 잠금) ③~~도달 기반 익절/트림 경로
  (익절 대금 = 차기 편입 연료)~~ **KP-5b 완료(2026-08-05)** — `core_rebalance._execute_exit_theses`
  (러너 장중 집행기 안, **리밸런스 제안보다 먼저** 판정 후 입력 재판독: 익절이 그날 보유·현금·목표를
  바꾸므로 순서가 계약) · 도달 = 신선·세션내 마크 ≥ `target_price_krw`(**±30% 타당성 밴드 미적용** —
  그 밴드는 대조축 대비 이탈을 보는데 상한가 도달이 정확히 그 경우라 계획 실행이 막힌다. 설계 판정) ·
  TRIM_TO_HALF → 보유 절반(정수 절사) SELL + `TARGET_RETARGET`(목표비중 절반·사유 `thesis_target_reached`·
  admission 불요·**계획 보존**[사건에 exit_thesis 미탑재 = replay 보존 규칙]) · FULL_EXIT → 전량 SELL +
  `TARGET_REMOVE` · **계획은 1회 실행**(도달이 며칠 이어져도 재발화 없음 — 저널의 "마지막 도달 사건 이후
  계획 갱신 여부"로 판정. 없으면 절반 트림이 매일 발화해 §③ 승자 보호가 무너진다) · 1주 보유는 매도도
  목표 변경도 하지 않고 사유(절반=0주는 전량 청산이라 계획 밖) · 회전율 캡 **대상 아님**(§⑥ 계획 매도)
  이되 **분자에는 계상**(이중 기준 방지) · 트랜치 미적용(도달은 일시 실행) · 거래일 심볼 가드 공유
  (같은 날 재매도·되사기 0) · 목표 원장 정합 GAP·저널 손상이면 **팔지도 않는다**(매도만 하고 목표를 못
  고치면 다음 날 되산다) · 익절 대금은 기존 현금 산식(자본-보유가치)이 자동 반영 = 재투입 배선 0.
  검증: `test_core_rebalance.py` KP-5b 절 15건(절반 절사·전량·미도달·마크 결손·1주·같은날 가드·다음날
  재발화 0·계획 갱신 재무장·상한가급 밴드 미적용·정합 GAP 차단·스냅샷 저장 실패→센서 GAP·사건 append
  실패 정직·회전율 분자·되사기 차단·통합 관통) · 전수 14,228 통과. 목표 원장 2-writer(워커+러너)
  revision TOCTOU 는 KP-2b 이연 ②로 계속 열림(실패는 조용하지 않다 — 센서 GAP) ④~~종목별 "편입 근거
  대비 성과" 상시 리뷰 카드~~ ⑤~~**시드 충전 조언**~~ **KP-5c/5d 완료(2026-08-05 — 데스크 read-side 마감)**:
  `/api/portfolio` 에 `review`·`seed_advice` 블록 신설(`dashboard/portfolio_reader.py`) + desk.html
  `pfReviewCard`·`pfSeedAdviceBlock`·`pfThesisFillBlock`. **거짓 문구 수리** = 목표 표 각주의 "도달 판정·
  익절 집행은 아직 배선되지 않았고(KP-5b)" → "러너가 장중 자동 익절(계획 1회 실행·갱신 시 재무장)" ·
  영수증 `thesis_fills`/`thesis_fill_count` reader whitelist 추가(생산자만 있고 소비자 0 이던 배선 종결 —
  §3-O ①). **리뷰 행 5요소** = ①편입 시점(편입일·보유일수·admission source·분석 revision) ②논지·목표가·
  거리·무효화·재평가 기한(경과 시 "기한 경과 N일" 경고 — 재평가 알람이지 매도 신호 아님) ③현재(core
  카드 행 직소비 = 같은 평가액 · **취득 대비 수익률은 신선 마크 있을 때만**, 없으면 사유[취득가 평가는
  구조적으로 0%라 '손익 없음'과 구분 불가]) ④**선별 맥락**(최신 SC-2 스크린 순위 + 편입일 스냅샷 대비
  화살표 · 랭킹 이탈이면 "스크린 이탈"+제외 사유 = owner 기회비용 축 · 같은 스냅샷이면 화살표 0) ⑤계획
  익절 계보(`thesis_target_reached` 매도). **표시/집행 경계** = 매도 하드 차단은 **집행 입력** 금지이지
  표시 금지가 아니다 — 카드에 "표시용 — 기계 매도는 계획만 따른다"를 payload 가 소유해 싣는다.
  **시드 조언** = 언더웨이트 총액(드리프트 행 재사용 — 새 산식 0) vs 가용 현금(기존 자본-보유가치) →
  부족분 + "다 채우려면" 트랜치 문구 · 목표 0건이면 "편입 후 산출". 스크린 순위는 경로+mtime 키 캐시
  (2,400여 행 파싱 ~80ms · 15초 폴링). 검증: `test_dashboard_routes.py::TestPortfolioReviewAndSeedAdvice`
  18건 + 실렌더 probe(node·실 라우트 payload — 리뷰 7열 정합·수익률 +9.98%·마크 결손 사유·기한 경과·
  스크린 이탈·편입일 순위 화살표·익절 계보·시드 3경로[부족/충분/목표0]·옛 영수증 None≠0) · 전수 14,246
  통과. **잔여**: ⑥적립 가속 검토(트랜치 12 재조정 — 측정 후). 전제 재확인:
  수익 원천 1순위 = 스캔 품질·2순위 = 종목 심층 분석 — KP-5보다 스캔/분석 개선 슬라이스가 우선일
  수 있음(owner 우선순위 확인 후 착수).
    **🔴 live 승격 게이트 필수(counterfactual에선 무해 — live에서 S0급 승격)**: ①두 book(단타·core)이
    같은 명목 현금을 각자 계산 — 현금 예약(단타 미체결 지정가·사다리 leg 약정 차감) 없이는 합산 배분이
    명목자본 초과 가능 ②core 집행기 kill_switch 미연동(현재 무주문이라 의도적 미연동 명시 — live 전
    게이트 필수). ③거버너 sell-down 미구현(§③ 승자 보호와의 우선순위 해석 필요 — owner 판정 대기)·
    실적일 강제 재평가 트리거 소비 미구현(데이터 전제만 배선)은 후속 등재.
  **KP-2b 검수 이연 승계(2026-08-03 적대검수 — KP-3 완료 정의에 포함)**: ①**매도 함수 시그니처 lock** —
  매도 결정 함수가 평단·pnl 순위를 인자로 받지 않음을 테스트로 잠금(원장의 라벨 차단은 최종 집행이
  아님) ②`save_target_set` revision 가드 TOCTOU — 러너+데스크 2-writer가 되는 시점에 파일 락/CAS
  ③`position_weights` 소비자 배선 — 데스크 집중도(`portfolio_reader._concentration`)가 표면 스냅샷에서
  독립 재계산하는 이원화를 원장 직소비로 해소 ④저널↔스냅샷 정합 센서(revision 대조) ⑤US 목표 축 =
  `us_flow` 별도 트랙(현 원장은 KR·KRW 전용 명문) ⑥공용 `read_jsonl` crash-tail 방어의 형제 원장
  (entry_deny·trade_events 등) 전수 적용 여부 판정.
- [ ] **KP-4 데스크 헤지펀드급 완성 (owner 지시 2026-08-03 — "시작·홈·로딩·탭 디자인·콘텐츠 보완,
  진짜 증권사·헤지펀드급 시스템")**: 조사 근거 = 데스크 실물 전수 인벤토리(미소비 18라우트·15섹션 실측)
  + 플랫폼 표준 조사(IBKR·PORT·thinkorswim·TradingView·Webull·Sharesight — 1차 출처 CONFIRMED 표기).
  - [ ] **KP-4.1 벤치마크 레이스 정직화(최우선 — 화면 숫자 편향 수리)**: ①~~미장 자산 환율 미환산~~
    **완료(2026-08-03)** — `convert_levels_to_krw`(look-ahead 금지·forward-fill만·진단 집계) + basis
    `US_CLOSE_KRW_CONVERTED`/`US_CLOSE_USD_UNCONVERTED`(FX 미확보 시 조용한 USD 폴백 대신 정직 강등) +
    KRW=X 심볼은 night_market 재사용. 돌연변이 2회·실데이터 관통 검증(BRK-B 1M +2.36%→-6.10% 부호 반전
    실측 — 편향 실재 확인). 테스트 40건·ruff 클린. ②코스피/코스닥 배당 제외 가격지수 — KRX TR 지수는
    존재한다. **2026-08-04 실측으로 표현 정정**(구 서술 "KIS TR 지수 TR_ID 미확인"은 부정확): 미확인인
    것은 TR_ID 가 아니라 **지수 코드(ISCD)** 다 — KIS 지수 일봉은 `tr_id=FHKUP03500100` +
    `FID_INPUT_ISCD`(코스피 0001·코스닥 1001) 한 쌍이라(`krx_index_history.py:61`·`:306`,
    `config.py:71` 2026-06-03 paper probe 확정) TR 지수도 **같은 TR_ID 에 다른 ISCD** 일 개연이 크고,
    막힌 것은 "KRX TR 지수에 대응하는 KIS ISCD" 다. 저장소 전수 grep 결과 총수익/TR 지수를 부르는
    코드·상수·주석은 0건(배선 시도 자체가 없음)이고, 현행 라벨 `BASIS_INDEX_CLOSE`(=가격지수·배당
    미반영)는 정확하다. 다음 행동 = ISCD 후보 probe(네트워크·owner 게이트) 후 교체, 불가 시 basis
    정직 라벨 유지. 잔여: 미장 축 `blank_reason`을 데스크 레이스 카드가 렌더하지 않음(KP-4.5① 귀속) ·
    `test_surface_export.py:3592` `_StubRaceProvider` basis가 실 producer와 어긋남(무해·투영 계약 무손상).
  - [x] **KP-4.2 운용 계기판 (2026-08-03)**: 데스크 레일 "포트폴리오" 신설 — NAV 스트립(원화 자본·
    기초 대비 손익·실현/미실현·보유평가·현금성·노출률)·Canvas 자본곡선+낙폭 스트립("축적 중 N/5일"
    정직 표기·`MIN_MARK_TO_MARKET_DAYS` import로 임계 이원화 차단)·성분분해·집중도(HHI·유효종목수·
    Top-N). 신규 `dashboard/portfolio_reader.py` + `GET /api/portfolio`(GET 전용·POST 405 검증·order-path
    import 0). 전 블록 결손 시 사유 표기(카드 소멸 0). 라우트 테스트 13건·node DOM 스텁 렌더 probe
    (실버그 1건 — 변수 가림 — 사전 검출·수정). NAV 절대값의 KP-2a-결함 과소는 2026-08-03 수리 적용으로 해소.
  - [x] **KP-4.3 성과 탭 (2026-08-03 완료 — producer 의존 2건만 이월)**: `/api/shadow_perf`·`/api/cohort`
    배선·월별 격자 + `risk_ratios`(Sortino(R)·Calmar(R)·거래당 Sharpe·PSR — **저장소에 Sortino/Calmar
    정본 부재를 단어 단위 grep으로 확정**, 구 서술 "backtest.py 기존 함수 재사용"은 `calMar` 부분문자열
    오매칭이 낳은 거짓 전제라 정정. reader 인라인 산출 + "측정 엔진 공용화 시 `risk_metrics.py` 승격"
    조건 주석. TDD 분모=전 관측 규약 테스트 잠금·표본 N·thin_sample 동봉) + `cost_breakdown`(영속
    `PnlAttribution` 직독 — 수수료·거래세·농특세 20/20·항등식 검증. 실측: 비용이 gross의 51.3%) +
    `by_symbol` 기여(비중 이력 부재로 평균비중 가중 불가 → **금액 기여**로 정직 라벨) + 레이스 카드
    벤치마크 축 basis 강등·사유 렌더(KP-4.5①의 레이스 부분 해소). **DSR은 의도적 기각** — n_trials·
    시행 간 분산이 실재하지 않아 지어내면 거짓(사유·필요 producer를 화면에 표기, PSR로 대체).
    이월(producer 소관, trade/): ⓐ**슬리피지 분해 미영속** — `shadow_lifecycle.py:5048`이
    `compute_pnl_attribution`에 arrival 가격을 안 넘김(ENTRY_SNAPSHOT `entry_arrival_price_krw` 25/25·
    `exit_arrival_vwap` 이미 계산됨 — 전달 2줄이면 되나 order-path 인접이라 별도 슬라이스+safety 검토)
    ⓑDSR용 sweep producer(후순위). ⚠️ §3-J 잠재: `shadow_lifecycle.py:4952` `entry_fill_slippage_krw`는
    이름과 달리 **주당 가격차**(총액 아님) — 총액으로 소비하는 소비자가 생기면 오배선.
  - [ ] **KP-4.4 잔여 데이터 배선(생산자 실존·화면 0)**: ~~`kr_earnings` 실적 캘린더·`kr_index_live.
    sectors` 업종지수~~ **완료(2026-08-03** — 실적 임박순 10행·추정 라벨 명시 / 업종 상승·하락 부호 분리
    +38행 접이 표·규모지수 순위 제외·관측시각 표기**)**. ~~미장 탭·`/api/observation_history`·
    `/api/alerts`~~ **완료(2026-08-04)**:
    ⓐ**미장 레일 신설**(`data-nav="us"`·단축키 9) — 미국 시황 카드는 브리핑과 **같은 함수 하나**를
    재사용하고(사본 0), 그 위에 미장 맥락(지수 선물·실시간 섹터·전일 섹터 ETF·다가오는 미국 실적)·
    `/api/us/scan` 후보표·`/api/us/shadow_perf` 성과(USD·net)를 얹었다. **표시 전용**이고 미장 로직·
    주문 경로는 신설 0(us_flow 별도 트랙). 실측: `data/us/observe/candidates` 부재·
    `data/us/ledger/counterfactual` 부재(있는 것은 `data/us/ledger/live/trade_events-2026-07-13.jsonl`
    1건뿐) → 두 축은 지금 **사유가 있는 빈 카드**로 렌더된다(가짜 숫자 0). 부수 수리 = 미국 지수
    등락 색이 국장 관례(빨강↑)로 칠해지던 것을 서양식(초록↑)으로 교정 — 브리핑 카드 공유라 두 화면
    동시 적용([[feedback-kr-stock-color-convention-20260719]]). 잔여(§3-O② 소): `UsShadowPerfReader`
    는 `available=False` 일 때 **사유 필드를 안 싣는다**(`blank_reason` 키 자체 부재 — 실측) → 현재는
    화면이 자기 기본 문구로 사유를 말한다. producer 쪽에 사유를 실으면 화면 기본값은 폴백으로 내려간다.
    ⓑ**`/api/observation_history` 소비**(자동매매 화면 "왜 못 샀나" 카드) — 사유 집계 칩 + 상위 20종목
    표(막힌 종목 우선). 사유 토큰 한글 통역표는 계약 어휘(`ACTIVATION_CONDITIONS` 8종 +
    `entry_freeze_gate` 하드 차단 4종)와 테스트로 묶어 화면이 새 토큰을 발명하지 못하게 했다.
    실데이터 확인(2026-08-03 57종목: `operator_entry_pause` 2,605회 등).
    ⓒ**`/api/alerts` 소비 + 생산자 확장** — 구 버전은 `system` 섹션만 받아 `KILL_SWITCH_ON` 하나만
    냈고 "surface 에 소스가 없어 날조 금지"라는 주석이 붙어 있었다(그 시점엔 사실). 지금 스냅샷은
    `section_health`·`producer_roots.state_layer_anomaly`·신선도 판정을 실제로 싣는다 → 입력을 스냅샷
    전체로 넓히고 각 알림을 실필드 1:1 로 대응시켰다(kill·원장경로·`DATA_STALE/OFFLINE/BROKEN`·
    `SECTION_BROKEN:<구획>`·`FALLBACK_IN_USE:<구획>`·`ENTRY_PAUSED`). 브로커 연결·주문 지연처럼 소스
    없는 알림은 여전히 만들지 않는다(테스트로 잠금). 잔여: 개선 루프(`/api/improvement`) 미소비.
    - [ ] **KP-4.4c `kr_index_live` 등락률 타당성 가드(2026-08-03 — 의심 제기→실측으로 반증→가드 존치)**:
      최초 의심("+17.91%는 비현실적·probe값 +3.56%와 상충")은 **실측으로 반증됨** — 일봉 캐시가 값을
      정확히 재현(07-30 종가 5593.56 → 07-31 종가 6595.45 = +17.9115%)하고 probe값은 다른 거래일
      (07-21)의 정합값. **이 시장 레짐은 일간 ±5~11%가 상시**(07-28 -10.84% 등)라 ±12% 상한은 참고선일
      뿐 진위 판정이 아니다. 가드는 [[feedback-kis-response-truth-20260722]] 클래스 예방책으로 존치:
      1차 일봉 캐시 교차(최근 종가 3후보 재현·부재/낡음=UNKNOWN, 거짓 PASS 금지) + 2차 기대범위 —
      **의미론 = 교차 PASS면 suspect 아님(정보 주석만)·FAIL=suspect·UNKNOWN+범위 초과=suspect**(원값
      항상 보존·행 내 additive 플래그·desk KPI/업종 표 소비 배선·테스트 27+건). 잔여: ~~①가동 중
      프로세스는 재기동 전 미적용~~ **해소 확인(2026-08-04 실측)** — 가드를 안 든 채 남아 있는 프로세스가
      없다: `pgrep -f trade.infra.runner` **0건**(러너 미가동)이고, 살아 있는 STOCKBOT 프로세스는
      `dashboard.app`(pid 82906)·`stock_analysis_worker.py`(pid 82926) 둘 다 2026-08-05 06:43 기동으로
      현재 코드를 적재했다. 러너는 다음 기동(데스크 자동매매 ON = owner 행위) 때 가드를 적재한다 —
      **가드가 라이브에서 실제로 발화한 관측은 아직 없다**(러너가 가동된 적 없음). ②KOSPI200·업종
      38행은 일봉 캐시 축 부재로 교차 영구 UNKNOWN ③index.html(구 대시보드) 미배선 ④LLM 프롬프트에
      suspect 취급 지시 없음.
  - [ ] **KP-4.5 정직성·UX 수리**: ①~~브리핑 카드 사유 없는 소멸 7경로~~ **완료(2026-08-03** — 설계
    의도(야간 시간대 게이트)와 데이터 결손을 구분해 후자만 사유 표기, 소멸 방지 회귀 테스트+뮤테이션
    검증**)**. ~~변종 2곳~~ **완료(2026-08-04)** — 종목분석 리포트의 `creditPanel`(신용잔고)·
    `flowShortPanels`(수급 일별·공매도·대차)가 rows=0 이면 표를 통째로 지우던 경로를 브리핑과 같은
    규약으로 닫았다. 근본 = 사유 문자열이 화면까지 안 왔다는 것 → `FullAnalysisView` 에 additive
    `section_blank_reasons`(구획, 사유) 추가(producer 가 이미 `SourceEvidence.blank_reason` 에 적어 둔
    값의 투영 · 새 판정 0 · 옛 저장본은 빈 튜플)하고, 화면은 그 사유 → 없으면 `section_health` 등급 →
    그것도 없으면 "기록 자체 없음"을 말한다. 실렌더 probe로 결손·정상 양쪽 확인.
    ②스플래시 HIG 정합 검토(KAIVROS 브랜딩은 owner 승인
    hero — 무접촉 유지, 개선은 브랜딩 보존 전제로만) ③~~주석 드리프트~~ **완료**("6-tab"·app.py 컷오버
    서술·폴링 대상 오기·한자 死 전부 정정) + 자본곡선 대사 문구를 확정 원인으로 갱신 완료
    ④INTRADAY/POSTMARKET 브리핑 producer 부재 검토
    ⑤**보유종목 이벤트 캘린더(배당락·관리종목·거래정지) — 2026-08-04 실측 결과 데이터 소스 부재로
    미배선(가짜 배선 금지)**. 축별 실측: **배당락/배당기준일 = producer 0** (`배당락|배당기준일|
    ex-dividend|dividend_date|dvdn` 저장소 전수 grep 0건. DART 클라이언트가 쓰는 것은 `list.json`
    공시검색뿐이고 배당 일정 typed API 미배선 — 실데이터에 "현금ㆍ현물배당을위한주주명부폐쇄(기준일)결정"
    **표제는 있으나 기준일 날짜는 본문 안**이라 투영된 필드에 없다[`filed_at`=접수일뿐]).
    **관리종목·거래정지 = 실시간 판정은 존재하나 영속 0** — `kis_stock_status_provider`(KIS
    `inquire-price` FHKST01010100 응답의 `mang_issu_cls_code`/`temp_stop_yn`)가 **스캔 시점 hard 필터로만**
    쓰이고 어디에도 저장되지 않아 keyless 데스크가 읽을 원장이 없다. DART 공시 축은
    `관리종목지정`·`거래정지` 키워드 분류가 `dart_disclosure.py` 에 있으나 분석 정본의
    `disclosures[].risk_level` 로만 남고, 결정적으로 **보유·목표 종목 커버리지가 0**이다(실측: 보유
    439960 분석 없음 · 워치리스트 19종목 중 분석 보유 0). **소요(다음 착수 시)**: ⓐ보유·목표 심볼의
    KIS 종목상태를 일 1회 영속하는 producer(러너 소관 · KIS 키 필요 · 새 원장 1개) ⓑ배당 일정은 외부
    소스 확보가 선행(KIS/DART/KRX 중 어디에 있는지 probe — 네트워크·owner 게이트) ⓒ둘 다 생긴 뒤에야
    데스크 카드 배선. 지금 단계에서 화면에 캘린더를 만들면 전부 빈칸이거나 지어낸 값이다.
    ⑥~~데이터 신선도 상태 세분~~ **완료(2026-08-04)** — 근본 원인은 `SurfaceReader` 가 파일이 읽히기만
    하면 `data_status="live"` 를 박고 화면이 그것을 "데이터 live" 로 옮긴 것(봇이 며칠 멈춰도 실시간이라
    말함). `data_status`(파일 판독 결과)와 `data_freshness`(데이터 상태)를 **분리**해, 후자를 4단
    (LIVE/FALLBACK/DEGRADED/STALE · 파일 문제면 OFFLINE/BROKEN)으로 서버가 판정하고 화면은 표기만 한다
    (임계 재계산 0). 판정 입력은 전부 스냅샷 실필드 — 나이(임계 5분 = export 주기 10s/60s 의 5회 결번)·
    producer 의 `section_health`·폴백 마커 3종(`kr_earnings.basis!=statutory` ·
    `benchmark_race.series[].basis==US_CLOSE_USD_UNCONVERTED` · `watchlist.current_price_stale`).
    `UNSUPPORTED` 는 고장이 아니라 능력 사실이라 목록·사유로만 싣고 등급을 내리지 않는다(넣으면 상시
    DEGRADED 로 굳어 신호가 죽는다). 표면 = 상태바 배지(사유 tooltip)·시스템 화면 신선도 전문 카드·
    관심종목 "현재가" 옆 경과시간 배지. **실데이터 실측이 결함을 확인**: 현재 스냅샷은
    `data_status=live` 인데 실제로는 3.8시간 경과 → 새 판정 `STALE`.
  - [x] **KP-4.6 앱 기동-자동매매 분리 (2026-08-03 — owner 지시 "앱 켜면 자동매매 배선 없이 나머지
    기능만, on 누르면 그제서야 shadow 시작. 컴터 터질라")**: 구 2026-08-01 "앱 실행 시 봇 자동 기동"
    지시의 명시 개정. ①`stock_desk.py --ensure` 기본 = 러너 미기동(데스크 서버+분석 워커만 —
    종목검색·분석은 실시간 유지, CPU 회수). `--with-runner` opt-in 이 구 동작·안전 4계약 보존.
    ②`POST /api/control/bot` 신설 — 데스크 ON/OFF 토글이 진입 스위치 **+ 러너 프로세스 수명**을
    소유(ON=공식 런처 `start` 위임→성공 시에만 진입 개방·spawn 실패 시 스위치 무접촉 / OFF=진입
    잠금 선행→`stop trade_runner` 위임 — discord 무접촉). 수명 조작 = 런처 argv 2개뿐(러너 직접
    spawn/시그널 0 — `test_dashboard_controls_the_runner_only_through_the_official_launcher` 기계
    강제). ③런처 `stop <데몬명>` per-daemon 종료 신설(뮤테이션+샌드박스 실증). ④화면 상태 2축 분리
    (봇 프로세스 가동/정지/미확인 × 진입 개방/잠금 — `runner_alive`를 `/api/control`에 편입).
    ⑤로그인 자동 시동 launchd `com.stockbot.v3.boot` **해제**(owner 승인 — plist → `.disabled`,
    되돌리기 = 개명 복원+bootstrap). 감사 원장 `data/observe/desk_bot_control.log`. 검증 = 대상
    테스트 127건·전체 13,484 tests exit 0·ruff 클린·`bash -n`. 잔여: ⓐ앱 기동이 entry_pause 기본
    잠금을 더는 생성 안 함(파일 부재+수동 터미널 기동 조합에서만 진입 개방 시작 — 현재 파일 실재
    active:true·shadow 모드라 실주문 무관) ⓑ연타 TOCTOU(런처 pgrep 거부 창 — 기존 결함 승계·UI
    2단 확인이 완화) ⓒ기동 후 즉사 시 UI 사유 미노출(로그에만 — desk_bot_control.log·trade_runner.log)
    ⓓ실제 앱 ON 클릭 실기동 스모크 미실행(러너 기동 = owner 행위).

### DK — 데스크 단독 완결 트랙 (대표님 방향 재정의 2026-08-16 — 최우선)

> Owner 발화(그대로): "자동매매 러너를 내가 실행을 안시켜도 기본적으로 이 데스크 앱을 켜기만 해도
> 모든 기능이 되면 좋겠어. 자동매매는 별도로 키고. … 지금은 진짜 그냥 데스크 앱처럼 브리핑, 종목분석,
> 포폴 등등 그런 증권데스크 시스템을 완벽하게 구현하는 게 목표." 자동매매는 백테스트·스캔전략·시나리오
> 검증 완전 통과 후 별도 트랙. 근거 = 2026-08-16 전수 진단(봉/UI/LLM/파이프라인/외부조사 5팀, 세션 기록).

- [~] **DK-1 데스크 단독 데이터 플레인:** 2026-08-16 배선 조사로 전제 정정 — enrichment 5축과
  MarketBrief 발행은 **이미 워커 소유**(SU-5, `stock_analysis_worker` 60s enrichment 슬롯, 러너 OFF
  실측 LIVE/OBSERVED). 실결함 = 비-enrich one-shot export(분석 job 6개 호출부)가 워커가 방금 enrich 한
  축을 `NOT_REQUESTED` blank 로 되돌림 → **수리 완료**: `build_surface_snapshot` 비-enrich 경로가 직전
  스냅샷의 관측 축을 원본 fetched_at 그대로 승계(없으면 기존 honest blank — `_prior_network_axes`,
  회귀 테스트 `test_non_enrich_export_carries_prior_observed_network_axes`). 같은 날 후속 수리 2건:
  ①브리핑 오발행 게이트 — `candidates.trading_date ≠` 현재 세션 날짜면 발행 skip(비거래일·월요일
  새벽의 전 거래일 산출 오발행 차단, 회귀 테스트 = surface export의 stale-scan-content skip 테스트)
  ②`market_flows` 수급 근본수리 — FHPTJ04040000 은 구간 조회가 아니라 앵커 TR(공식 명세
  "DATE_2=날짜1과 동일날짜")인데 구간처럼 호출해 1행만 남던 것 → 양쪽 `end` 앵커로 정정,
  read-only probe 실측 KOSPI/KOSDAQ 각 42행(20일 z-score 창 충족 —
  `scripts/probe_kis_investor_flow.py`). 화면 반영은 다음 스캔 실가동에서 확인(2026-08-17 재probe
  300행·수급 z20 실산출 확인). **EVALUATE_SCENARIOS 폐회로 서버측 배선 완료(2026-08-17)** —
  `POST /api/stock/evaluate_scenarios`(저장 분석 정본 identity 각인·`identity_source=STORED_ANALYSIS`·
  멱등 request_id=`evaluate-desk-<sha256[:24]>`·근거 없으면 job 미생성 400 fail-closed) + 워커
  `desk-scenario-evaluations` 슬롯(300s·5건/사이클·무네트워크 — CLI 와 동일 계약) + 표면
  `scenario_evaluation_jobs` 섹션은 기존 export 가 자동 투영. Windows 대소문자 함정(소문자 요청 시
  영구 REJECTED) 자가 적발·정본 각인으로 수리. **화면 UI 배선 완료(2026-08-17)** — 분석 화면
  `시나리오 평가` 버튼(저장 분석 없으면 비활성+사유 툴팁)·결과 카드(요청 있는 종목만 렌더·
  PENDING/SUCCEEDED/REJECTED 배지·플레이북별 SUPPORTED/REJECTED·계획축 색·결손 한글 병기·"매수
  신호 아님" 각인·오류 코드별 한글 사유 — 삼킴 없음), 뮤테이션 14건 실효·실화면 스모크(404 정직
  표기 실증). 잔여: 요청 직후 1회 즉시 드레인(선택 개선 — 화면이 최대 ~6분 지연을 정직 안내)·실
  job 렌더 실측(서버 재기동+실가동).
- [~] **DK-2 봉 정합·깊이(2026-08-16 ①~④ 완료):** ①latest downgrade 가드 — 새 시리즈 봉 수가
  기존의 1/2 미만이면 latest 보존·revision 만 영속(`ChartSeriesStore.save`, 경고 로그, 회귀 테스트
  2건) ②adjusted 이원화는 **라벨 버그로 판명** — KIS 공식 명세로 FHKST03010100 `FID_ORG_ADJ_PRC`
  "0:수정주가 1:원주가" 확정(일자별시세와 반대), 분석 일봉도 이미 수정주가였음 → `adjusted=True`
  정정(양 writer 기준 동일) ③스캔 차트 deep 재조회 — funnel 신호 입력(420일)은 불변, **랭킹 통과
  후보만** `lookback_days=1,100` override 로 깊게 재조회해 차트 기록(§G 신호 드리프트 금지·pykrx
  1콜/종목·스캔당 +~100콜, `_CHART_HISTORY_LOOKBACK_DAYS`) ④US 일봉 750→1,000봉(11콜, max_pages 13).
  ⑤**완료(2026-08-17)** 분봉 세션 확장 — 전제 정정: FHKST03010230 페이저는
  `trade/observe/feed/kis_daily_minute_records.py`(2026-08-02 실측)에 이미 실존, 실결손은 창 5세션
  고정·전량 재조회·예산 미명시 3건 → 결측 세션만 백필(갱신 2 + 백필 3)×5페이지 = **25콜 상한/분석**
  (통상 20콜 — 구와 동일 콜로 심도 5→20세션 누적), 보관 = 15m 20세션·5m 10·1m 5(디스크 산식 각인·
  분석당 +32%), TR id `TrIds.daily_minute_chart` SSOT 승격(모듈 리터럴 삭제), 액면분할 기준검사
  `_matches_daily_price_basis`(이력 승계가 없앤 자기치유 대체 — 5% 임계·근거 없으면 미폐기). 1·5·15분
  전부 같은 1분 원천 리샘플이라 콜 증가 0. 잔여 = 실가동 심도 도달 확인(동일 종목 6회 분석)·US 분봉
  (일자지정 해외 TR 명세 미확정·별건). ~~`chart_series/by_id` retention 부재~~ → **수리 완료
  (2026-08-18)**: run_retention 에 by_id 스윕 신설(보존 = latest bar_set_id + 분석 bar_revision pin
  전수 + mtime 14일 이내·모름=보존·기본 dry-run). 실 dry-run 7,137 revision 중 삭제 0(전부 참조/최근
  — 정직·14일 경과분부터 삭제 대상화). `--apply` 상시 실행 편입은 owner 판단. 같은 커밋에
  test_scan_runner 실 lock 미격리(SC-0 동형)도 tmp 격리 + conftest tripwire 로 수리 — 전수 pytest 의
  환경 원인 5건 소멸. 주봉/월봉은 1d 리샘플이라 자동 수혜(추가 작업 0).
- [~] **DK-3 공시·LLM 최적화(① 코드 완료 2026-08-16):** ①DART 원문 캐시→로컬 LLM 다이제스트
  **구현 완료** — `trade/application/filing_digest.py`(JSON Schema 강제·finding_id 실목록 enum
  바인딩·`prompt_eval_count` 절단 검출·전 필드 오염검사 전체폐기·멱등 캐시 `llm_digest_*.json`·
  전송 실패는 비캐시 재시도), `DisclosureFact.llm_digest` 계약(additive·구 revision 호환), 로더
  캐시-only 부착(분석 경로 LLM 0), capsule bounded 투영(`digested_filings` 카운트 — 소비자 7곳
  자동 수혜), 워커 300s 슬롯(사이클 3건·DART/KIS 무접촉·fail-soft). **잔여(①)**: 실 Ollama 가동
  검증(실모델 스키마 통과율·대형 원문 `prompt_eval_count` 실측)·데스크 화면 노출(DK-4 소관).
  ②**완료(2026-08-16)** — 본문 fetch 예산을 시간순 절단→위험도 우선 선별(CRITICAL>RISK>CAUTION>INFO·
  동급은 최신순, 총 시도 ≤12 확정·facts 순서 불변·판별력 있는 회귀 테스트 4건). 한계 명시 = 표제
  기반 위험도라 표제 중립·본문 위험 공시는 여전히 예산 밖 가능. ③**완료(2026-08-16)** — LLM 출력
  Schema 강제를 전 호출부로 통일: desk trader(시나리오/심볼/전략 enum·건수 고정)·us trader·
  interpretation(헤드라인/섹터 enum)·eod review·broker report(+ 잔여 클래스 lead 직접 완결:
  strategy_extraction 3프롬프트·thesis_draft). 사후 검증은 전부 2중 방어로 유지, prompt revision
  bump(desk v3·us v4 — 승인 계보 라벨 관통 확인), 실 Ollama probe 6스키마 수용·enum 구속 실측.
  ④**완료(2026-08-16)** — 서술형 절단 120→360자·business_facts 3행·news 를 tighten 후순위로,
  US `_compact` 1행/250자→3행/520자(KR 동급), desk 사실시트 프롬프트 직렬화를 중요 필드
  우선(시나리오·시세 앞/지시 뒤)으로 재배열하되 fingerprint 는 canonical(sort_keys) 산식 불변
  (테스트로 고정). 효과 판정은 shadow 3-arm 실측으로만(단정 금지). 잔여 실측 = 헤드룸 타이트
  배치의 PromptBudgetExceeded 빈도·US 배치 수 증가·revision bump 후 첫 실행 캐시 재생성 1회.
- [~] **DK-4 UI 위계·정보구조(슬라이스 1 완료 2026-08-16):** ①**완료** `cardT()` 위계 복구 —
  `.ph .t` 13px/semibold/`--text` + `role="heading"`(수기 헤더 13곳 포함), 실화면 접근성 트리
  heading 노출 확인 ③**완료** 색 3축 분리 — `--plan-entry/-stop/-target`·`--level-sup/-res/-neutral`
  토큰 신설(다크/라이트)·`_theme()` getComputedStyle 판독기化·차트 계획선/레벨 하드코딩 hex 전면
  토큰화·범례에 진입/손절/목표 항목(색 비의존)·brain 성장곡선 축 라벨 미표시 결함 부수 수리
  ④**완료** 단축키 `0`/`-` 수리 + sticky 표 헤더(긴 표만 `.tbl-wrap max-height`로 자체 스크롤 —
  "단일 스크롤 소유자" 관례의 의도적 부분 예외, lead 채택) ⑦**KR 완료** 스캔 깔때기 스트립(실화면
  실증: 유니버스 2,590→390→163→후보 116·provider health·탈락 상위) + **공시 LLM 다이제스트 노출**
  (AI 요약 배지·키워드 pill·finding 인용 칩 — XSS 이스케이프 실증). **슬라이스 2 완료(2026-08-16)**:
  ②포맷터 SSOT — `toFixed` 직행 214→12(잔여 전건 사유 각인: SSOT 본체·SVG/CSS 좌표·원장 payload
  절단), 지표별 자릿수 표 각인, 방향값 `+`부호 통일(계좌·성장률·YoY 등 9곳), NaN/Infinity 누출
  35조합 `—` 정직화, node 출력 스냅숏으로 의도치 않은 변화 0 증명(비중 2dp 확정 — 입력 폼 정합)
  ⑦US funnel evidence 영속 완결 — `ScanRunEvidence` 계약 그대로 재사용(단계 매핑 근거 각인·단위
  혼합 차단·yfinance stale = provider coverage 투영·구 파일 UNSUPPORTED 정직)·데스크 US 탭 깔때기
  배선(KR 스트립 재사용·실화면 스모크). **슬라이스 3 완료(2026-08-16)**: ⑤커맨드 팔레트(Ctrl+K —
  화면 11개+종목 검색 재사용·최근 5종목 localStorage 원장 공유·상단바 최근 칩·뮤테이션 실효 테스트
  7종) + **수급 사용자 표면 렌더러 신설**(결손 발견 — market_flows 가 시스템 health 에만 있었음):
  국내 상황판+브리핑 자금흐름에 z-score 상태·as-of 거래일·집계 기준 라벨(TR 명시·"장중 잠정치
  아님"·외국인 집계 정의는 KIS 응답 미명시라 **미확인 표기**), `foreign_cum*_krw` 라벨 결함(값=
  주식수)은 표시 차단+테스트 잠금(생산자 필드명 수리는 별건). 실화면 스모크(팔레트 열림/필터/Esc·
  수급 라벨) 통과. **슬라이스 4 완료(2026-08-17)**: ⑥고정헤더·게이지는 **표기-실물 드리프트로
  판명**(DK-6 계열) — 슬라이스 1 의 `.tbl-wrap` 패턴이 이미 전 표 55/55 를 커버(래퍼 밖 표 0)했고
  게이지는 11각도 전수 0건(공포·탐욕도 이름만 gauge·실렌더는 수평축 관례 준수) → 회귀 잠금 16건
  (뮤테이션 15/15 CAUGHT — 1차 뮤테이션이 격자형 마크업 미검사 결함을 자가 적발·수리)으로 전환.
  `손절` 칩 중의성은 **계획축 클래스로 승격 수리** — 손절 `--err`→`--plan-stop` 2곳 + 같은 축 위반
  목표 `--ok`→`--plan-target` 2곳(과교정 회피: 손익·판정·의견 계열 `--err` 40곳/`--ok` 17곳 전수
  판독 후 유지). 실화면 판독 실증(`--plan-stop` #e879f9 ≠ `--err` #e0703f·plan축 3회 실사용·
  sticky 실효). 사문 canvas 엔진(`drawStockChart`)은 순환 참조 도달 불가 재확인 — 부활 시 토큰화.
- [~] **DK-5 포트폴리오 구성 축(슬라이스 1 완료 2026-08-16 — 조언·표시 계층):** ①**완료** trader
  사실시트에 서버 확정 집중도 블록(top1/top3·HHI·유효종목수·단일캡/5-10-40 **상한 관측**·섹터 노출 —
  NAV 부재로 분모=INVESTED_ONLY 를 각인하고 "위반 단정 금지"를 프롬프트에 명시, 임계는
  portfolio_ledger 계약 직접 import·PROMPT_REVISION v4) — 지시-입력 불일치 실재 확인·수리
  ②**완료** 구성 제안 카드(ADVISORY_ONLY — reader 파생·주문/원장 쓰기 0 테스트 잠금): 제약 관측·
  등가중 편차(1/N 근거 각인·평균추정 최적화 금지)·섹터 노출(20~25% 관례 라벨)·스크린 미보유 상위.
  ⓐ**완료(2026-08-17)** 섹터 조인 SSOT 승격 — `portfolio_ledger.sector_by_symbol` 단일 구현(양
  소비처가 이미 import 하던 모듈이라 새 의존 엣지 0), 대조 테스트→SSOT 실효 테스트(`is` 동일 함수
  객체·3소스·뮤테이션 2회 실증). **같은 클래스 후속 승격(2026-08-17)**: 단가 사다리 2벌도
  `portfolio_ledger.position_row_market_value`(4-튜플·basis)로 승격 — 항등 20,016케이스 mismatch 0·
  advisor 는 `[0]` 소비. equity_curve 는 입력이 원장 객체라 설계상 미통합(상호참조 각인 유지).
  ⓑ**보류 판정(2026-08-17)** 토스 lane 합산 — 현 실보유 ATOM 1주뿐이라 실익 없음(owner 확인 항목·
  규모 확대 시 재검토, 현행 = 색인만 반영·투자분 합계 제외를 테스트로 잠금) ⓒ실 LLM 응답 실측(잔여)
  ⓓ**allocator 사이징 캡은 자동매매 트랙 재개 시 forward 측정과 함께**(§G — owner "데스크 먼저"
  순서 정합). 스크린 상위 축 실물화 전제 = 벌크 백필 복원 — 2026-08-18 현재 381/415 세션
  (00:30 가용 창에서 +102 후 KRX 서버측 장애 재개 — raw probe 로 에러페이지 HTML 확정·간헐
  회복형). 백필 재시도는 워커 `desk-kr-ohlcv-backfill` 데일리 슬롯이 소유(세션 감시 제거·복구 시
  자동 완주). **예비 카드(장애 장기화 시만)**: KIS 종목축 백필 — FHKST03010100(100봉/콜)으로
  유니버스 ~2,700종목 × 2콜 ≈ 5,400콜 1회 배치로 결측 132세션 대체 가능(캐시에 종목축 백엔드
  추가 필요·유량 관리 동반). 토스 candles 는 allowlist 보안 계약 확장이 필요해 KIS 대비 우위 없음.
  스캔·분석의 종목별 봉은 이미 KIS/Naver 폴백으로 KRX 무관 가동 중.
- [x] **DK-6 Windows exe 셸(2026-08-16 실물 확인 — 체크박스 드리프트 정정):** 이미 구현 완료
  상태였다 — `desktop/stock_desk_windows.py`(pywebview 셸·PyInstaller frozen 대응) +
  `desktop/dist/STOCK-DESK.exe`(13.9MB·2026-08-09 빌드 실존) + `StockDesk.bat`(EXE 우선 더블클릭) +
  `Setup-Windows.ps1`/`Build-StockDesk.ps1`/`WINDOWS.md` 완비. venv 에 pywebview 미설치는 EXE
  경로엔 무관(frozen 내장 — 소스 폴백 실행 시에만 Setup 필요). 셸 코드는 localhost 를 로드할
  뿐이라 오늘 변경으로 재빌드 불필요. lead 가 중복 구현(--open-window·별도 cmd)을 만들었다가
  실물 발견 즉시 원복(원칙 3). 잔여 없음 — EXE 실행 검증은 owner 더블클릭 1회로 충분.
- [x] **DK-0 index.html 은퇴(2026-08-16 대표님 승인):** `/` 데스크 셸 컷오버+구 대시보드·사문 proto
  2종 삭제. checkpoint 커밋이 최종 상태를 이력 보존(0045d943·후속 커밋).
- [~] **DK-7 휴장일 세션 오인 클래스(2026-08-17 실사고 적발·핵심 수리):** 2026-08-17 = 광복절(토)
  대체공휴일(XKRX 실측 8/15 F·8/17 F·8/18 T)인데 시스템 내 휴장 인지가 이원화돼 있었다 — 스캔
  강등(F13-f·KIS CTCA0903R)은 휴장을 알고 CLOSE_REVIEW 로 정확히 낮췄지만, 워커 KR 슬롯과
  `market_trading_date`(순수 달력 날짜)는 요일만 봤다. 실사고 사슬: ①워커가 휴장 평일에 INTRADAY
  슬롯 판정→scan_runner 스폰 ②강등 산출 `KR_CLOSE_2026-08-17.json` 이 슬롯 기대(`KR_INTRADAY_*`)와
  불일치→**매 주기 재스폰 루프**(10:45·11:40 실측) ③후보 trading_date 와 브리핑 session_date 가 같은
  오류원이라 stale 게이트 통과→휴장일 세션으로 **PREMARKET 1 + POSTMARKET 3 오발행**(07:18/09:55/
  10:46/11:41 실물·장중에 장마감 브리핑). **핵심 수리 완료**: 워커 KR 슬롯에 XKRX 게이트(`is False`
  확정 휴장만 차단·모름은 요일 폴백 — US 슬롯 `is not True` 보다 의도적으로 관대: XKRX 부재 환경에서
  자동 스캔 전멸 방지·F13-f 관례 동일) + 브리핑 발행 직전 2중 방어(`market_brief_skipped_non_trading_
  session`) + 뮤테이션 3건 실효 증명. ⚠️두 게이트의 캘린더 소스는 서로 다름을 각인(F13-f=KIS
  CTCA0903R·신규 게이트=XKRX 로컬). 오발행 4건은 원장 보존(삭제 금지 — 8/18 세션부터 자연 이탈).
  **잔여 인스턴스 일괄 수리 완료(2026-08-17 2차)**: ①quote_poll 휴장 게이트(확정 휴장 = 표시 세션
  `CLOSED`·KR 폴 0·OFF_HOURS 분기 동일 술어 통일) ②`_previous_trading_day`(확정 휴장 스킵 — NXT
  종가 영수증 비거래일 각인 차단) ③워커 INTRADAY 슬롯이 강등 산출(`KR_CLOSE_*`)도 유효 수용
  (XKRX 모름∧KIS 휴장확정 조합의 재스폰 루프 봉합 — PREMARKET 은 미수용, F13-f 단방향 1차출처
  재확인) ④`kis_indicator_feed` calendar 생성자 주입 + observe/order_loop 배선(dead 게이트 해소 —
  확정 휴장일 RVOL 정규화 off = 보수화 방향·러너 OFF 라 현재 inert) ⑤브리핑 섹션 additive
  `non_trading_session`/`non_trading_dates` + desk 소비(세션 헤더·이력 칩·오늘의 요약 히어로 배지
  — 검열 없이 사실 병기, 뮤테이션 실효). 구조: XKRX 어댑터를 `trade/shared/kr_calendar.py` 로 기저
  이관(표면 전이 가드 제약 — 기존 소비자 5곳 무변경 재export). 미수리 각인: toss_position_poller
  주말 판정(휴장일 read-only 폴 낭비뿐·저위험) · `sessionChip` 상단 칩은 "선택일 캘린더 사실" 생산자
  키 부재로 무표시(오발행 있던 날만 표시 가능한 반쪽 데이터 — 별도 additive 키 슬라이스) · inert
  판정 3곳(live_chart_bars·equity_curve·intraday_signals 호출부 0)은 제외.

- [~] **DK-8 외부 컨텍스트 신호층(2026-08-23 구현·커밋 — 문서 부재였던 실물 각인):** 차트 밖 맥락
  (거시·수급·공시·리포트·공인 발언)을 PIT 결정 피처로 묶어 데스크 표면에 올리는 계층. 실물은
  2026-08-23 00:04~00:24 에 구현됐으나 **어떤 계획 문서에도 없었다** — 저장소 md 138 개 전수 검색에서
  신규 모듈 17 종 중 15 종이 0 건(잔여 2 종 `fnspace`·`discover_broker_reports` 만 flow_V2 README).
  본 항목이 그 드리프트를 닫는다. 커밋 = `334ef337`(86 files, +11280/-324) · `07b59fc9`(README 2).
  구성 ①판단 계층 4: `decision_feature_bundle`(PIT 외부 결정 피처 + 명시적 authority firewall) ·
  `external_context_judgment`(증거 결속 LLM 판단) · `external_context_policy` · `signal_scorecard_store`
  (불변 신호 발행 + exact-session 결과 정산) ②`desk_source_health_store`(교차 프로세스 refresh lease +
  durable 소스 헬스) ③provider 12: `market_flow_analysis` · `stock_ownership_radar` ·
  `stock_whale_positions`(Hyperliquid HIP-3 공개 read-only) · `macro_interpretation` ·
  `official_macro_releases` · `naver_report_discovery`→`discover_broker_reports`(공식 발행처 PDF 한정·
  검색결과 페이지 크롤링 0·주문 비연결) · `fnspace_consensus`(KIS 컨센서스 빈 결과에만 대체) ·
  `watchlist_disclosure_feed` · `public_figure_feed` · `open_gap_forecast` · `linked_ideas` ·
  `tokenized_markets` ④표면 반영: `surface_export` · `dashboard/surface_reader` · `desk.html` ·
  `atlas.html` · `stock_desk_windows` ⑤`config/`: `external_context_policy` · `linked_asset_registry` ·
  `public_figure_sources`. **권한 경계**: 초기 정책 = shadow-only 관측(`min_entry_coverage` 0.75 ·
  `llm_max_abs_delta` 10.0), config 에 *"not approved for paper or live entry"* 각인 — 진입 결정에
  미관여. `linked_asset_registry` 초기 relation 은 `DISABLED_NO_PRIMARY_EVIDENCE`.
  **검증(2026-08-23 실측)**: 변경·신규 대응 테스트 37 파일 pytest exit 0 · 자격증명 스캔 88 파일 적출
  5 건 전부 더미 픽스처(실키 0) · 라이브 `data/state/desk_source_health.json` 소스 9 = OK 7
  (`stock_ownership` rows=60 age=9s · `kr_market_news` rows=23 · `public_figures` rows=4 ·
  `kr_market_context`/`kr_earnings`/`us_market_brief`/`official_macro`) · EMPTY 1(`linked_ideas` — 위
  registry 비활성이라 설계대로) · UNAVAILABLE 1(`open_gap_forecast`).
  **잔여(미완 — 신호를 채점할 표본이 0)**: ①`signal_scorecard_store` 표본 **0 건** — `data/` 에
  scorecard 산출물 부재. 발행은 하는데 **적중 여부를 쌓는 생산자가 없어** 진입 승격 판정의 근거가
  영원히 비어 있는 구조. ②`open_gap_forecast` = `UNAVAILABLE_NO_APPROVED_MODEL`, blank_reason =
  "60 개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다"(`refresh_desk_market_data.py`
  `refresh_open_gap_forecast` — honest blank 설계는 정상). 갭 표본 생산자도 부재(`open_gap` 참조 5 곳
  전부 소비자·provider 자신, `data/learning/` = equity_curve·toss_pnl_samples·watchlist_thesis 뿐).
  ③**해소 경로(2026-08-23 정정 — 최초 기재는 팩트체크 없이 쓴 오류였다)**: 타깃은 있고 **피처가
  없다**. 타깃(코스피 시가갭)은 `data/state/kospi_index_history.json` 값 있는 **276 세션**
  (20250707~20260821, `[o,h,l,c]`)으로 산출 가능해 요구치 60 을 넘긴다. 그러나 `open_gap_forecast`
  는 단순 갭 산술이 아니라 **릿지 회귀**(`OpenGapModel` = weights·intercept·residual_q20/q80·
  n_train·walk_forward_mae·direction_hit_rate)이고 피처는 야간 `KORU`(레버리지 KR ETF)·`NQ`·`SPX`·
  `USD_KRW`·`SMSN`·`HYNX` 다. 이 **피처 이력이 `data/` 에 0 건**이다 — `night_market.py` 가 실시간
  공급만 하고 세션 스냅샷을 저장하지 않는다. 막힌 곳은 **학습 1 지점뿐**이고 추론은 `night_market`
  실시간 입력으로 동작한다. 선택지 = ⓐ야간 피처 스냅샷 생산자 신설(구조적으로 옳고 재학습·
  스코어카드 공용, 단 60 세션 ≈ 3 개월 축적) ⓑ공개 시장 이력으로 피처 백필(즉시 학습 가능, 단 새
  외부 데이터원 의존 = owner 승인 필요) ⓒ피처 재설계(보유 KR OHLCV 만 사용, 원 설계 의도 변경).
  **최초 기재 오류 각인**: `market_ohlcv_history` 417 세션(KR_20241203~KR_20260821, 개별종목
  2,627×`[o,h,l,c,v]`)이 "요구치의 7 배"라 즉시 백필 가능하다고 적었으나, 그것은 **국내 개별종목**
  이라 본 모델의 피처가 아니다. 존재 확인만 하고 적합성을 확인하지 않은 추정이었다(§3-A 위반).
  ①의 소급 채점도 같은 제약을 받는다 — 12 provider 의 **과거 입력이 미저장**(뉴스·공시·인물 발언
  재현 불가)이라 백필 가능 범위는 저장된 가격 이력에서 재현되는 **가격 파생 신호로 한정**되며,
  나머지는 ⓐ와 함께 전진 기록해야 한다. ①②는 같은 뿌리(채점 표본 부재)의 두 인스턴스다.
  **배선 완주(2026-08-23 오후 — owner 지시 "배선 완주까지", coder 13팀 + lead 통합)**: 검수에서
  적발된 "판단·채점 계층 전체 TEST_ONLY(프로덕션 호출부 0)" 끊김을 닫았다. ⓐ정책 런타임 로드
  1지점(`external_context_features.load_policy` — config 판독 코드 0 → 1) ⓑ심볼별 결정 피처 번들
  생산(`build_external_context_bundles` — surface export 매회, 워치리스트∪후보∪포지션, 실물 스모크
  178심볼/0.18s) + durable `data/state/external_context_bundles.json` ⓒsurface 섹션 2종
  (`external_context_features`·`signal_scorecard`) + 데스크 브리핑 카드(SHADOW 관측 전용 각인)
  ⓓ스코어카드 실발행(시장별 거래일 게이트 — 2026-08-23 오후 US 대칭 확장: 심볼 풀 178→204·
  발행/정산 KR=XKRX·US=NYSE 분리, 상세 = `us_flow/plan.md` §U7 — ·직전 개장일 실측 10건) + 워커 정산 슬롯
  `desk-signal-scorecard-settle`(kr_calendar 축·`market_ohlcv_history` 종가·store v2 종목축)
  ⓔLLM 판단 워커 슬롯 `desk-external-judgment`(증거 지문 멱등·evidence enum 2중 결속·`+llm`
  분리 레인 — LLM 증분가치 별도 집계) ⓕ진입 counterfactual 스탬프: order_loop + **shadow 4개
  진입 경로 공통 조상**(`ShadowBook._provenance`)에 12키 additive(행동 변화 0 뮤테이션 잠금·
  fail-soft·mtime 캐시 — 공용 모듈 `trade/infra/runtime/external_context_stamp.py`, 번들 역직렬화는
  `decision_feature_bundle.bundle_from_dict` 판독 SSOT) ⓖ분석 컨텍스트 죽은 키
  `external_context_by_symbol` 생산자 배선 + trader 사실시트 additive 편입(PROMPT_REVISION v5).
  배선 전 선행 수리: PIT lookahead(as_of 폴백 제거)·증거 0건 abstain·정책 결속 재클램프·스코어카드
  종목축/캘린더 정산·config authority 회귀 락(SHADOW→승격 편집 시 테스트 적색).
  **남은 잔여(정직)**: ①스코어카드 표본은 지평 5세션 뒤부터(현재 n=0 — 발행만 개시) + 어댑터
  상수 6종은 미측정 prior ②open_gap_forecast 모델·야간 피처 스냅샷 생산자는 계속 부재(위 ⓐⓑⓒ
  선택지 유효) ③shadow deny 원장에는 스탬프 미탑재(order deny 만 — 파리티 갭) ④macro actual/
  reactions 생산자 부재(TZID 수리로 일정 0행은 해소 — 실가동 실측 대기) ⑤us_shadow_book 무배선
  ⑥실가동 실측 전체(다음 데스크·observe 기동에서 번들/판단/스탬프/정산 실물 확인).
  **⑥ 실가동 실측 완료(2026-08-23 15:4x KST — owner 승인 재기동, 공식 `--ensure`·러너 무접촉)**:
  stale 구코드 서버·워커를 신코드로 교체 후 실측 — ⓐ번들 178심볼 실생산·aggregate 실산출 13심볼
  (005930=32.1 등) ⓑ스코어카드 발행 0 + `NON_TRADING_SESSION: 178`(일요일 거래일 게이트 실증 —
  개장일부터 실발행) ⓒ**LLM 판단 3건 실발화**(qwen2.5:14b·사이클 예산 3 정확·증거 결속 14~16 id·
  delta ±10 내·기권 위장 0) ⓓ관심종목 뉴스: 사이클당 정확히 10심볼 라운드로빈 실증(5버킷×10 ·
  50 OK/120 대기/US 1 정직)·실기사 39심볼 화면 부착 ⓔ시장 뉴스 신규 토픽 전 축 발화(23→35행)
  ⓕ**BLS TZID 수리 실검증: 0행 → 71행**(수동 1회 실행 — CPI/NFP/PPI 전 계열·08:30 ET→13:30Z 정확)
  ⓖ소스 헬스 카드 실렌더(소스 10·정상 8·결손 2·이상 0)·브리핑 신호층 카드·관심종목 관련 뉴스 열
  실렌더·브라우저 콘솔 에러 0 ⓗ일요일 stale 스캔 브리핑 정직 skip 확인. **미실측 잔여** =
  shadow counterfactual 스탬프 실물(observe 러너 기동 = 별도 승인 대상)·정산 첫 표본(개장 5세션 후)·
  scorecard sqlite 는 첫 실발행 시 생성(현재 부재 = 정직).
  **safety-auditor 캠페인 감사(2026-08-23 — S0/S1 0건) 채택 잔여 3건**: ⑦**측정 해석 주의(S2-1)** —
  외부 컨텍스트가 trader 사실시트(PROMPT_REVISION v5)를 경유해 shadow allow-list 선정에 이미
  들어가므로(owner 지시 방향), counterfactual 스탬프는 "선정된 book 위의 관측"이지 깨끗한 무처치
  대조가 아니다. LLM 증분가치 판정 시 comparison arm(baseline)의 오염 격리 여부를 먼저 확인할 것
  (감사 uncertain — manifest comparison 블록 산출 추적 미완). ⑧**order 사다리 진입 스탬프 누락
  (S3-1)** — `order_loop.py:4021-4051` 사다리 조기 반환이 스탬프 블록(:4383)을 우회(shadow 사다리는
  탑재). live 점화 전 필수 수리 — 아니면 counterfactual 표본이 진입 유형 편향을 갖는다. ⑨**번들
  문서 2-writer TOCTOU(S3-3)** — export(락 有)와 판단 슬롯(락 無)의 ms급 창에서 발행 신호의 저널
  색인이 유실되면 그 신호는 영구 미정산(sqlite 원장은 보존 — 정합성 손실 0·측정 결손만). 지문
  대조 완화는 있으나 락 통일이 근본 수리. 권위 상한 클램프(S2-2)·sqlite 예외 포착(S3-5)·주석
  드리프트(S3-6)는 같은 날 lead 가 수리 완료.


- [x] **DK-9 뉴스 수집 2축 보강(2026-08-23 — owner 지시 "브리핑엔 시장 뉴스, 관심종목 옆엔 종목 뉴스"):**
  기존 `refresh_kr_market_news` 한 축이 시장 뉴스와 종목 뉴스를 겸하지 못하던 것을 두 축으로 나눴다.
  **축 1(시장 커버리지)**: 토픽 5 종(코스피·코스닥·환율·금리·반도체)이 시장을 움직이는 축을 빠뜨려
  증시 전반·연준·유가·관세·2차전지 5 종을 추가(10 종) · per-topic display 30→15 로 낮춰 행 예산
  150 행 동일 유지(콜은 사이클당 10 회 · cadence 300 초 → ≤2,880 콜/일). 제목 매칭이 **질의어 정확
  포함**만 허용해 "KOSPI 2,600 회복"·"원·달러 환율" 같은 유효 기사를 버리던 것을 **토픽별 표준 동의어
  별칭 표**(KOSPI=코스피|KOSPI · FX=환율|원달러|원·달러|달러화|외환 …)로 교체 — 제목 매칭 요구 자체는
  유지해 설명문-only 노이즈 방어는 불변. 스키마 `kr_market_news.v1` additive(rows 형상 불변 —
  소비자 `desk.html`·`interpretation_brief` 무영향).
  **축 2(관심종목별 뉴스 폐회로 신설)**: producer `refresh_watchlist_news`(coordinator isolate 축 ·
  cadence 900 초) → `data/state/watchlist_news.json`(`watchlist_news.v1` · atomic ·
  `trade/shared/paths.watchlist_news_path`) → surface 섹션 `watchlist_news`(`surface_export` 판독 +
  `dashboard/surface_reader` `_SECTION_KEYS`·offline 미러) → 화면 3 면(관심종목 표 "관련 뉴스" 열 ·
  브리핑 관심종목 카드 · 홈 미니카드). 콜 예산 = 사이클당 ≤10 심볼 라운드로빈(회전 기준 = 마지막
  **시도** 시각 — 성공 기준이면 영구 실패 심볼이 슬롯을 독점해 나머지가 굶는다) · 심볼당 display 5.
  부분 실패 격리 = 한 심볼 실패는 그 심볼의 직전 기사만 유지하고 사유를 남긴다(다른 심볼·파일 무손상).
  US 심볼은 네이버 한국어 뉴스가 커버하지 않으므로 기사를 지어내지 않고 `NOT_SUPPORTED_US_V1` 표기.
  **검증**: `pytest tests/unit/{test_refresh_desk_market_data,test_surface_export,test_surface_reader,
  test_desk_atlas_layout,test_desk_briefing_sections,test_dashboard_routes,test_interpretation_brief}.py`
  601 passed exit 0(신규 10 건 — 라운드로빈·예산·부분실패·기아 방지·US 미지원을 뮤테이션으로 잠금) ·
  경계 `test_process_boundary`/`test_stock_desk_workflow` 85 passed · ruff 전체 클린 ·
  desk.html 인라인 script 추출 `node --check` 통과 · producer→export→reader 실 end-to-end 스모크
  (005930 OK 1 건 · AAPL NOT_SUPPORTED_US_V1) 확인.
  **잔여**: ①실 NAVER 자격증명 가동 실측 미수행(별칭 표의 실제 채택률·토픽별 행 분포는 다음 데스크
  기동에서 `kr_market_news` rows·`failed_topics` 로 확인) ②관심종목 뉴스는 화면 전용이며
  `interpretation_brief` 입력에는 넣지 않았다(LLM 입력 확대는 별도 판단) ③US 관심종목 뉴스 소스는
  미배선(Finnhub 뉴스는 SU-2 축 — 채택 시 별도 SH-ID).

- [x] **DK-10 전수 검수 캠페인 — 정직성 결함 일괄 수리(2026-08-23, 검수 5팀 + 수리 13팀 + lead
  재검증):** owner 지시("해둔거 싹 검수 — 뼈대·기본 살·데이터 수집층 완벽 마무리")로 DK-8 86파일 +
  8/18 ops 2건을 적대 검수하고 확정 결함을 일괄 수리했다. 핵심 수리(각 실패 재현 → 수리 → 회귀 락):
  ①`_section_health` LIVE 낙하 클래스(SOURCE_DATE_MISMATCH→PARTIAL + UNAVAILABLE* 접두 판정으로
  열거 누락 원천 봉쇄) ②`econ_calendar` 빈 수확 덮어쓰기(불타기 보류 게이트 소실 — None/[] 계약
  각인·상류 정직화) ③BLS ICS `DTSTART;TZID` 전량 드롭 = macro 0행의 근본원인(실 probe 확정·zoneinfo
  승격·PARSED_NONE 상태 구분·faireconomy BLS id 참칭 제거) ④고래 `_previous_net` 실패 사이클 0-덮기
  (delta 위조)·부분성공 PARTIAL·Bybit retCode 빈 목록 둔갑·radar 행 재승격 ⑤시크릿 마스킹 근본 수리
  (`\b`가 `_`에 막혀 `client_secret`류 미포착 — lookaround 교체 + crtfc_key 등 7종 추가) ⑥health
  거짓 신선도(실데이터/시도 시각 분리·lease fencing token·좀비 RUNNING 노출) ⑦DART 폴 실패가 그날
  부트스트랩 창을 닫던 커서 전진 조건화 + 손상 행 격리 + 40-F/424B 오분류 ⑧인물 피드 제목 수정 1건이
  배치 전체를 영구 차단하던 것(개정 테이블 격리)·DTD 거부·매크로 스토어 actual 소실 방지·PIT read
  ⑨자료실 BROKEN→EMPTY 강등 3분기 통일 ⑩desk.html blankBlock error 소실 7곳·지분 PARTIAL 은닉·
  갭 예보 오차/적중률 표시·포맷터 SSOT 우회·US 색 관례 위반 3곳·heading 회귀·dead code 3종 삭제
  ⑪소스 헬스 관제 카드 신설(renderSystem — 신선도 카드 아래·문제 소스만 전개) + stalled 행 섹션
  PARTIAL 승격 ⑫구성 제안 근거·보류 사유 화면 렌더. 검증 = 슬라이스별 영향 pytest 전건(누적 수천
  노드) + 종결 전수 pytest·ruff 전체 클린·`node --check`·실물 스모크 다수. **잔여(수리 안 함 —
  판정 근거 동반)**: ⓐPARTIAL 은 전역 신선도 배지·alerts 로 미전파(BROKEN/STALE 만 강등 — PARTIAL
  전파는 노이즈 트레이드오프, owner 판정 시 `surface_reader._data_freshness`·`app.derive_alerts`)
  ⓑ`test_broker_report_intake.py:396` 등 일부가 실 Ollama 가동 시 실 LLM 에 도달(분류 주입점 미스텁
  — 환경 의존 flaky 후보) ⓒ13F `shares_change`·목표가 괴리율 색 관례 2건 uncertain ⓓ레이스보드
  혼합축 색은 의도 유지. 상세 결함 목록·심각도는 git 이력(이 커밋)과 세션 기록이 보존한다.

- [~] **DK-11 미장 완성 캠페인 포인터(2026-08-23 — owner 지시 "미장을 국장 이상으로"):** 미장
  트랙이 보류에서 **활성**으로 전환됐다. 당일 완료(섀도우 진입 0 의 근본원인 G1 수리·실원장 오염
  봉쇄·US 일봉 원장·횡단면 펀더멘털 스크린 신설·신호층/스탬프 US 대칭·관리 사다리 KR 파리티·
  베타·관심종목 뉴스 US)과 등재 잔여(U7-a~n — 전략 다변화는 설계 선행 판정)의 **상세·소유 =
  `us_flow/plan.md` §U7**(이 큐에는 포인터만 유지 — 계획 이원화 금지). 실가동 실측 = 다음 US
  스캔 슬롯(일봉 원장 적재)·다음 워커 데일리(SEC 전량 스윕·스크린 첫 산출)·러너 기동 시(섀도우
  폐회로) 3단. **2026-08-27 재감사**로 문서 드리프트 U7-e(BLS actual)·U7-g(테스트 실경로
  tripwire)는 완료로 정정했고, U7-b(US 일봉 벌크 판독→60일 거래대금 중앙값 USD·저유동 표시축),
  U7-d(US 관심종목→지분 radar/HIP-3 등록집합), 소비 누락
  U7-k(실현 노출·family 수·자본/주식수 as-of·혼합 모집단), U7-l(KR 기준가 발행세션 일치 가드),
  U7-h(실제 limit touch 기반 US
  `entry_deny.v1` 원장·성과 표면), U7-n(SEC 프로세스간 합산 10 req/s 파일락 스로틀), 주석 U7-m,
  U7-c(동결 계약 기반 +5/+21/+63 NEXT_OPEN 자동 정산·원장 결손 PENDING·rank-IC/5분위/2군),
  U7-f(공유 causal swing SSOT·US 완료봉 ATR/swing 스탬프·Chandelier/일봉 higher-low raise-only 트레일),
  U7-i(KR/US 실제 체결 R 정산 통일·계획 R 병기·구 원장 호환·US reader 재계산 제거),
  U7-a(일봉 상위 10종목 KIS 완성분봉 보강·actual-open gap/time-adjusted RVOL·정규장 1회 슬롯·S01/S04 Shadow 승격),
  승인 계보 U7-j(`degraded_cohort`·`cohort_tags`,
  manifest v2)를 구현·회귀 잠금했다.

- [~] **DK-12 거시 발표 해석 완결 — 컨센서스·시장반응 수집기 신설(2026-08-26, owner 지시
  "수집기도 구현해서 타임라인·자산별 영향까지 채워줘"):** ①보조 컨센서스(faireconomy 주간
  export) 기본 활성 + 잠복 결함 2건 수리(제목 어휘 0건 매칭 → FF 정확 allowlist·"0.2%"/"22K"
  문자열 → 단위 검증 파싱, 오조인 차단: Personal Income≠PCE·Core PPI 제외) ②시장반응 수집기
  신설(`us_trade/observe/providers/macro_reaction_collector.py`) — 발표 전 완결 5분봉 기준
  +5/+30분 4축(US2Y=ZT선물 부호반전 프록시·DXY·NQ=F·BTC) % 변화, PIT store DERIVED 스냅샷,
  워커 축 `macro_reactions`(15분) ③표면·데스크 배선(발표표 예상열·판정=+30분 교차자산
  확인·타임라인·자산별 영향표). 실측 = 6개 발표 T30M_OBSERVED(07-02~08-13)·구조 결손 3건
  UNAVAILABLE_HISTORY 정직 종결·quant 감사 S0/S1 0. 감사 수리 완료 = A1 창 빌림 라벨·A2 빈응답
  영구종결·A3 재현근거(reaction_baselines)·A4 컨센서스 PIT 스탬프 위조·A12 초 경계·A14 프록시
  라벨. **잔여 전건 종결(2026-08-26 후속, owner 지시 "다음 발표·예상·시장변동예측까지 + 남은거
  싹")**: A5 = store fold 가 `actual_first_captured_at_utc` 파생(도착시각 전진 봉쇄) + 반응
  캡처 시각을 증거 도착에 합류 · A7 = 이벤트 게이트가 SUPPLEMENTAL* 행 제외(회귀 락 테스트) ·
  A8 = actual 부착을 merge 후로 이동(보조 전용 CORE_CPI 도 공식 시계열 수령) · A9 = 발표표에
  "현재 공식 시계열(개정 반영)" 라벨 · A10 = 시도 원장(15분×96=24h 상한, 초과 시 UNAVAILABLE_
  SOURCE 사유 종결) · A11 = macro 증거를 kind 별 **최신 발표만**으로 재정의(감쇠 상수 날조
  대신 표본 정의 축소). **다음 발표 축 신설**: upcoming 투영(일정·설문 컨센서스·모델
  나우캐스트)+kind 별 반응 이력 분포(reaction_history — 중앙값·범위·n) → 데스크 "다음 발표 ·
  예상과 과거 반응" + "시장변동 참고(관측 분포)" 표. 예상(모델) = **Cleveland Fed 나우캐스트
  수집기 신설**(무키 · 일 1회 · MODEL_NOWCAST 분리 — 서프라이즈 미사용, 실측 CPI 09-11 에
  0.35% 부착). 검증 = 영향 pytest 908 passed·ruff 클린·실화면 D-10 NFP/D-17 CPI 행 실렌더.
  첫 실 설문 컨센서스 관통 = 다음 CPI/PPI/NFP 주간(09-04 NFP·09-11 CPI)에 자동 실측.

- [~] **DK-13 마감 후 시세 정직화 + 브리핑 밀도 재설계(2026-08-26, owner 지시 3건 — "NXT장
  가격이라고 표시하고 오늘 종가 대비로"·"지표발표는 꺾은선+클릭 해설 팝업"·"실적 박스 밀도
  올리고 미장∥국장 가로로"):** ①**CLOSED 국면 조합 폴**(`quote_poll.fetch_kr_closed_quote`) —
  실사고 = 21:11 활성 폴이 UN 통합보드 현재가(=NXT 마지막 체결 199,100)를 `CLOSED` 종가로
  기록해 화면이 "마감 · 전일 종가 200,500 대비 -0.70%"로 거짓 표시(066570). 수리 = KRX(J)
  보드로 당일 정규장 종가+공식 전일대비, 거래일 저녁(20:00~24:00)에만 NX 보드 추가 조회 후
  체결 검증되면 `NXT_CLOSE`(분모=당일 정규장 종가). merge carry 는 신선 영수증 보존 가드 +
  CLOSE 정확 종가 승계. 데스크 = 헤더 "NXT장 가격 · 당일 정규장 종가 X% 대비 · 전일 종가 Z"
  분리 표시, 차트 레벨 라벨 세션 인지(정규장종가/전일종가 분리). ②발표표·다음발표 2표를
  **지표별 꺾은선 패널**(실선=공식 실제 이력·점선=다음 발표 예상[설문>모델], 최신값·직전
  대비·반응·D-day·과거 NQ 중앙값 각인)로 대체 + **지표 클릭 팝업**(`openMacroIndicator` —
  한글 명칭·정의·발표주체·시장영향·해석법·함정·전체 이력 그래프·최근 8회 표·다음 발표·반응
  분포). ③실적 카드 미장∥국장 가로 2열 + EPS 부호 읽기(흑자/적자 예상)·중복 문구 각주 승격·
  동일 발표일 접기, 실적·촉매 카드의 **과거 지표 혼입 수리**(2025-01 NFP 가 '촉매'로 나오던
  오름차순 slice → 오늘 이후 필터). 검증 = quote_poll 55·desk 라우트 전수·atlas 32·차트 15
  전건 green + ruff 클린 + 로컬 데스크 실렌더(패널 3종·팝업·2열 실적·헤더 합성행) 확인.
  **후속 종결(2026-08-27)**: ⓑ 00~08시에도 KRX raw daily의 거래일별 정규장 종가와 NX
  date-specific 일분봉의 마지막 체결을 같은 날짜로 묶어 `NXT_CLOSE`를 복구한다. 날짜가 다르거나
  체결이 없으면 만들지 않으며, 066570 실 read-only probe에서 정규장 189,300원·NXT 199,100원·
  +5.18%가 관통했다. ⓒ Finnhub earnings 과거창에서 동일 분기의 전년 actual EPS를 exact
  year/quarter로 결합해 `eps_yoy_status/delta/pct`를 생산한다. BRZE 실 read-only probe에서
  FY2027 Q2 예상 −0.03, 전년 actual 0.15를 분리 확인했다. 단순 부호만으로 좋고 나쁨을 단정하지
  않고 비교 가능 여부와 방향을 화면에 표시한다. ⓓ 공급자 심사는 공식 문서 기준으로 종결했다.
  Kalshi는 공개 조회 여부와 별개로 소프트웨어 개발·캐시·재표시에 사전 서면동의가 필요해 제외한다.
  Polymarket은 금융기술/자본시장 데이터 소비를 Polymarket·ICE와 협의하도록 명시하므로 **기본
  OFF + 정확한 서면 권한 확인값 + 버전 레지스트리 exact identity**의 3중 게이트로만 구현했다.
  Owner는 공급자 서면 권한 확보를 확인했다. 한국 서버에서 Gamma/CLOB 및 이벤트 페이지가 HTTP 451로
  차단되므로 프록시·우회 경로를 만들지 않고, 공식 `ctf-exchange-v2`의 `OrdersMatched` 이벤트를 Polygon
  PoS 공개 원장에서 직접 읽는 방식으로 교체했다. 체인 137·공식 CTF/NegRisk 교환주소·`finalized` 블록
  태그를 고정하고, 채택 건마다 `matchOrders` 거래 calldata의 condition id와 이벤트의 outcome token id,
  블록 hash·거래 hash·log index를 재대조한다. 따라서 값은 현재 호가나 주문장 가격이 아니라
  `LAST_CONFIRMED_ONCHAIN_FILL`임을 명시한다.
  공식 Goldsky 문서는 2026-04-28 Polymarket V2 계약 전환 뒤 구 공개 subgraph가 불완전하거나
  부정확하다고 명시하며, 권장 V2 dataset도 체결·token asset은 제공하지만 사람용 question·slug는
  제공하지 않는다. 따라서 구 subgraph나 제3자 metadata mirror를 exact identity 정본으로 채택하지 않는다.
  `macro_predictions`는 공식 일정의 45일 upcoming event_id와 정확히 일치하는 시장만 1시간 cadence로
  PIT 원장에 `PREDICTION_MARKET/CONTEXT_ONLY`로 적재하며, 설문·나우캐스트·actual·결정 피처와 분리한다.
  Polygon RPC도 HTTPS host allowlist·redirect 금지·30초 이하 timeout·20MB streaming hard cap·블록
  범위/로그 수 상한으로 제한하고, `polymarket_macro_markets.v2` 레지스트리의 question·slug·condition·
  exchange·outcome token을 모두 고정한다. surface와 지표 팝업은 결과조건별 내재확률을 별도 표로
  표시한다. 현재 레지스트리는 의도적으로 0건이다. 온체인만으로는 사람용 질문·slug·공식 거시 event_id를
  증명할 수 없고 한국 서버의 세 현행 시장 페이지가 모두 HTTP 451이어서, 검색 인덱스의 질문과 익명
  온체인 토큰을 추측 결합하지 않았다. 다만 persistence-off read-only probe는 finalized block
  92,751,619의 최근 체결 251건 중 1건을 exact condition/token으로 관통해 확률 0.58, 오류 0을 확인했다.
  영향 회귀 313건·Ruff·컴파일을 통과했으며, 현재 통합 기준선은 unit **16,012 tests collected·100%·exit 0**,
  Ruff·Node 렌더·Edge 1440×1000/390×844(가로 overflow 0)를 확인했다. **실가동 반영 확인
  (2026-08-27 13:43 KST, owner 재기동 승인)**: dashboard(런타임 PID 32416)와 분석 워커(venv
  경계 PID 32624)만 현재 checkout으로 창 없이 기동했고 `/api/ops`에서 둘 다 `code.stale=false`,
  trade runner·Toss poller 0을 확인했다. Desk·Atlas와 주요 API 11개가 전부 200이고 새 surface가
  `2026-08-27T04:45:06Z`로 발행됐으며, 기동 후 서버 로그는 GET 49·POST 0·4xx/5xx 0·앱 오류 0이다.
  upcoming 4건의 `prediction_markets`는 모두 빈 배열이고 워커 로그의 Polymarket provider 호출 흔적도
  0이라 닫힌 게이트가 실가동에서도 유지됐다. **남은 잔여**: 공급자 승인 범위 안에서 현재 서버 IP의
  HTTP 451 해제 또는 공급자가 제공한 exact market identity 명세를 확보한 뒤 레지스트리를 등록하고,
  owner가 두 env 게이트를 명시적으로 여는 운영 절차. 그 전에는 익명 온체인 체결을 사람용 시장으로
  추측 매핑하거나 거래 경로로 승격하지 않는다.

- [~] **DK-14 인물·기관 레이더 원문 실독 + 확인 자산 실관측(2026-08-26, owner 지시 "AI 가
  들어가서 원문 확인하고 필요 정보 추출해서 보여줘야지 · 확인 우선순위를 다 긁어와서 보여주고
  해석"):** 기존 해석 = 제목 키워드 → 고정 템플릿(`interpret_public_figure_post`)이라 모든
  FOMC 항목이 동일 문구·데이터 0. 신설 `trade/application/public_figure_digest.py` 3생산자 —
  ①원문 캐시(post `source_url` 1회 fetch, 검증 피드 host allowlist·4MB 캡·전송실패 비영속)
  ②LLM 다이제스트(로컬 Ollama 스키마 강제: summary·key_points[topic∈7]·stance∈5+근거,
  filing_digest 규율 그대로 — injection 전필드·prompt 절단 검출·(지문·모델·프롬프트) 신원
  캐시·REJECTED 영속·전송실패 비캐시, 워커 데몬 `_start_public_figure_digest` 300s·사이클 1건)
  ③확인 자산 반응(축 = 카드 선언과 1:1: US2Y=ZT부호반전·DXY·NQ·원/달러 KRW=X +5/+30분
  완결봉 — macro_reaction_collector 재사용, KR 반도체 = 발표 후 **첫 완결 KRX 정규장 종가**
  전일 대비[005930·000660, 장중 봉 날조 금지], 데스크 축 `public_figure_reactions` 15분·
  시도상한 96회 terminal). 판정 = 결정적 `interpret_post_reactions`(read-time — 2년물·달러
  동반 하락=우호 관측/동반 상승=부담 관측/혼재/대기, LLM 무관여). surface 는 post 별
  `original_digest`(PENDING/REJECTED 정직 표기)+`reaction_reading` attach, desk 레이더 카드 =
  AI 원문 해석 블록(CONTEXT_ONLY 각인)+확인 자산 실관측 칩+확인 판정, 우선순위 카드 =
  숙제("확인하라") 대신 실측값·판정. **적대검수(opus 1렌즈) 수리 완료**: S1-1 KR 다음-정규장
  역-lookahead(발표 전 마감 세션을 반응으로 산출 — 경계를 날짜비교→**세션 마감(15:30 KST) vs
  발표 instant** 로 교체)·S2-1 +30분 봉 결손 무기록(gap 각인→PARTIAL 정직)·S2-2 KR PARTIAL
  영구결손(비-terminal 재수집 + 화면 사유 상시 렌더)·S2-3 원문수집 REJECTED 가 "대기"로 위장
  (DOC_REJECTED 투영)·S2-4 24k 절단 무표기(text_truncated 각인+화면 라벨)·S2-5 투영 신원검사
  부재(지문·프롬프트 revision 대조 → STALE_IDENTITY)·S3-1 관측창 밖 영구 대기(NOT_COLLECTED)·
  S3-3 미장 축 국장색 오용(usPct 관례 적용)·S3-4 Z/+00:00 문자열 시각비교(파싱 비교로)·S3-5
  KR 대기 무상한(7일 종결)·S3-7 소스헬스 라벨 미등재(+기존 macro_reactions 도). 실물 폐회로
  실측 = 실 FOMC 7월 의사록: 껍데기(9.5k) → **fomcminutes 실본문 추적**(24k) → qwen2.5:14b
  다이제스트(물가 PCE 4.1/근원 3.4·고용 4.2%·금리경로 등 6 key_points·스탠스 혼재+근거) +
  반응 실관측(+30분 2Y −0.03·DXY −0.03 → 우호 조건 관측 · 삼전 +9.49%·하이닉스 +12.73%
  다음 정규장). 검증 = 신규 pytest 23 + briefing/atlas/feed 44 + surface 전수 + ruff + JS
  parse + Node 렌더 하니스(digest·칩 부호·판정·fallback·pending). **중단 복구(2026-08-27)**:
  refresh 코디네이터가 호출하던 `DeskSourceHealthStore.claim(force_due=...)` 계약 누락을 cadence만
  우회하고 활성 lease는 보존하도록 구현·회귀 잠금했으며, 워커 시작 브리핑 강제 갱신 배선 누락도
  복구했다. 복구 47경로 포함 35개 영향 파일 통합 pytest 100%·Ruff·import smoke green. 종결 전수에서
  불가능 OHLC 픽스처와 시나리오 projection 후 기본 watcher까지 override로 강제하던 observe/order
  대칭 결함을 추가 수리했고, hardening 전 통합 기준 unit **15,953 tests collected·100%·exit 0**을 확인했다.
  **후속 hardening(2026-08-27)**: ⓑ followup 복수 후보는 HTML 순서를 버리고 post 제목·발췌의
  문서 종류+명시 날짜와 유일하게 맞는 same-host HTTPS 문서만 따라간다. 근거가 모호하면 껍데기를
  정상 본문으로 요약하지 않고 `AMBIGUOUS_IDENTITY` REJECTED를 후보 수와 함께 영속하며, 구 first-match
  캐시를 재판정하도록 doc schema를 v2로 올렸다. ⓒ 분석 워커의 로컬 Ollama 소비 5클래스
  (interpretation/filing/public-figure/judgment/report)를 단일 process-local 슬롯으로 직렬화했다.
  느린 데몬은 대기하고, 시세 폴을 소유한 메인 스레드의 report 작업만 busy 시 다음 틱으로 미뤄
  대시보드 신선도를 보존한다. 예외 후 락 반환·동시 진입 차단·6 producer 전수 라우팅을 회귀로 잠갔다.
  최종 unit **15,958 tests collected·100%·exit 0**, 영향 Ruff·aibrain sync/validate·diff-check도 green.
  **실가동 재기동 확인(2026-08-27 13:43 KST)**: 새 워커가 공시 감시 LIVE 108행·US 유니버스
  6,172종목과 새 surface를 생산했고, 재기동 이후 `force_due`/surface enrichment/traceback 오류는
  각 0건이다. 당시 로컬 Ollama endpoint 연결 거부의 근본은 모델·클라이언트가 아니라 Ollama Windows
  자동 업데이트였다. 앱 로그상 12:58:31에 11434를 열었으나 12:58:39에 설치기를 띄우며 종료했고,
  13:43 워커 재기동 시 리스너가 없었다. 17:20 Ollama가 다시 기동된 뒤 `/api/version`·모델 12개·
  qwen2.5:14b CUDA 추론을 확인했다. 라이브 캐시의 원문 지문과 `PRODUCED` 1건/결정적 `REJECTED` 1건은
  모두 정확히 일치했고, persistence-off 임시 캐시 실 probe도 qwen2.5:14b로 요약 178자·key point
  6개·stance `혼재`를 새로 `PRODUCED`했다. 21:18 KST에 공식 `stock_desk.py --ensure`로 Dashboard와
  분석 워커만 복구했고 Desk·Atlas·surface·briefing·Ollama 5개 200, `/api/ops` 양쪽
  `code.stale=false`, 새 워커 구간 connection refused/traceback 0을 확인했다. trade runner와 Toss
  poller는 0이며 env·실주문 상태는 바꾸지 않았다.
  **잔여(정직)**: ⓓ연준 외 발신자 추가 등록 시 category 별 axis plan 확장(현 레지스트리는
  Federal Reserve 1개뿐이라 발신자·축을 추측해 선등록하지 않음) ⓔ반응 관측치는 표시·판정 전용
  (family score·진입 무배선 유지).

- [x] **DK-15 Desk 위젯 정보면 폴리시·접근성 통일(2026-08-27, owner 지시 "위젯들 쫙
  업데이트"):** 데이터 경로·주문 권한은 그대로 두고 `dashboard/templates/desk.html`의 표시 체계만
  보완했다. Inspora 원문은 Vercel 보안 체크포인트 429라 미확인으로 남기고, 로컬 검증 표본의
  개요↔제어 결합·안정된 선택자·상태 셸 역할과 60fps 탭–그래프 사례, WAI-ARIA 탭 계약을 적용했다.
  브리핑 렌즈·세션·KR/US 스캔·자동매매·분석 탭은 공통 `tabAttrs/tabPanel`과 roving tabindex를
  사용해 ArrowLeft/Right·Home/End로 이동하며 `aria-selected/controls/labelledby`가 같은 선택을
  가리킨다. 알약형 탭은 Atlas hairline+하단 인디케이터로 통일하고, 소스 헬스는 전체/정상/결손/이상
  고정 셸+텍스트+progressbar로 재구성했다. 장식성 왼쪽 색선은 전면 경계로 교체하고 지표 패널은
  0-radius·focus-visible, 모바일 탭/레일은 44px 터치 높이를 보장했다. 실 Edge 1440×1100·390×844
  캡처에서 발견한 `#railNote` 선택자 오기를 수리해 58px 레일의 세로 글자 찢김을 제거했다.
  **완료 감사 후속(2026-08-27)**: 별도 방법론 화면 `atlas.html`에 남은 장식성 side-stripe 호출면도
  전면 경계로 통일하고, 560px 이하 헤더 축약·긴 코드/경로 줄바꿈·다열 표의 국소 수평 스크롤을
  추가했다. Edge CDP 390px·320px에서 document/main/header 폭이 viewport와 일치하고, 정보 보존이
  필요한 다열 표만 자체 스크롤을 소유함을 수치와 캡처로 확인했다.
  검증 = dashboard routes+Atlas+chart **384건·exit 0**, Node JS parse/runtime harness, Impeccable detector Desk 0건·
  Atlas 구조 경고 0건(결측기호 `—`와 한국어 본문을 집계한 em-dash 1건은 오탐으로 판정),
  `git diff --check`, temp-root 격리 Edge 데스크톱·모바일 실렌더. 운영 재기동·주문·env 변경 0.

- [~] **DK-16 이벤트 게이트 완화 — 전면 보류 → 리스크 사이징 다이얼(2026-09-03, owner 지시
  "위험 지표 직전이라고 매매를 안하는건 좀 그렇다 — 비중을 줄이던가"):** US shadow G10
  `us_macro_event_soon`을 전면 진입 보류에서 **리스크 예산 축소 진입**으로 전환했다.
  `US_EVENT_SOON_SIZE_MULT`(기본 0.5, [0,1] 클램프 — 보수 방향 전용, 0 = 구 전면 보류와 동치)로
  이 틱 등록분의 plan 리스크 예산만 축소하고, 승인 identity 는 계약 원본 sizing 으로 대조한다
  (scenario_revision 이 sizing 을 지문에 포함 — 다이얼을 identity 에 섞으면 이벤트일마다 전 승인이
  mismatch 무효화되는 것을 실측 재현 후 분리). kill·EVENT_GATE_UNREADABLE 전면 보류와
  EXIT-always·거버너 합산 상한은 불변. 각인 = `entry_gate.entry_size_mult`/`size_dials`·러너
  stdout·데스크 deny 카드 문구. KR 코어는 이벤트 임박 시 불타기(증량)만 demote-only 라 전면 차단
  인스턴스가 없음을 전수 확인(변경 0). 검증 = us_shadow_book·entry_deny·desk layout·comparison
  **139건 exit 0**·ruff 클린. 잔여 = 다음 지표일 실가동 실측(축소 등록 실물)과 event-window 진입의
  forward 성과 비교(다이얼 값 조정은 측정 후 — 측정 없는 가중 금지).
- [~] **DK-17 국면(레짐) 포트폴리오 플랜 + 지표 선행 포지셔닝(2026-09-03, owner 지시 "애가 알아서
  어느 국면이니 뭐 사두고 어떤 상황되면 또 뭐 사두는 플랜 — 포트폴리오는 모든 국면을 대비"):**
  ADVISORY_ONLY 국면 대비 배치 플랜 엔진. 계약:
  ① **국면 판정기** — 기존 `regime_state` 신호(SSOT 재사용·이원화 금지)를 시장 수준 스냅샷으로
  승격: 추세(risk-on/off)·변동성(고/저)·금리/매크로 축. 판정 근거·as-of 각인, 판정 불가 = UNKNOWN
  정직(0 위장 금지). ② **국면별 배치 플레이북** — 국면 × 자산군(성장/가치/방어/현금/미장) 목표
  비중 테이블. 초기값 = 문헌 prior 명시 등재(측정 전 가중 금지 — forward 적중 측정 후 조정).
  ③ **지표 선행 포지셔닝 조언**(owner "지표발표 예상해서 미리 좀 사둔다") — 지표 D-1에 컨센서스
  (DK-12 수집기) × Polymarket 확률(`macro_predictions` context-only)로 시나리오별 사전 배치 후보를
  **조언 카드로만** 산출(자율 집행은 forward 표본 축적·별도 승인 후). ④ **표면** — 포트폴리오
  탭 "국면 플랜" 카드: 현재 국면 + 근거 + 목표 배치 vs 실보유 갭 + 다음 트리거("어떤 상황되면 뭐").
  ⑤ **측정** — 국면 판정 사후 적중과 플레이북 배치의 forward 수익을 판정 계약 사전 등록 방식
  (SC-2 rank-IC 동형)으로 등재. 경계 = 주문·리스크·kill 무접촉, ADVISORY_ONLY 불변.
  **구현(2026-09-03 1차 완료)**: `trade/strategy/regime_plan.py`(플레이북 9칸 — 공격 성향 tilt:
  bull×normal 공격 70%·bear×panic 에도 공격 15% 반등 대기 예산, 합 100·단조성 테스트 잠금,
  vol 결측 = 보수 밴드 대체 각인·trend 결측 = DEGRADED 정직) + `trade/application/
  regime_plan_runner.py`(기영속 파일만 조립·네트워크 0 — surface market_context 판정 SSOT 소비·
  candidate.v1 공격 픽·core_screen 코어 픽·macro upcoming 선행 조언) → `data/learning/regime_plan/`
  플랜 + `judgment_log.jsonl` append-only 판정 사전 등록(중복 등록 금지·DEGRADED 미등록).
  선행 포지셔닝 = 예측시장 확률 쏠림(≥0.70/≤0.30)일 때만 방향 조언, 부재/중립 = "사전 배치
  비추 + 이벤트 다이얼 유지"(방향 날조 금지). 워커 슬롯 `desk-regime-plan`(600s) →
  `/api/regime_plan`(MISSING/UNREADABLE 정직) → 데스크 포트폴리오 `pfRegimePlanCard`(국면·3슬리브·
  전이 트리거 표·선행 조언·ADVISORY_ONLY 각인). 검증 = 신규 8건 + routes/desk/worker/boundary
  **443건 exit 0**·ruff 클린·실가동 probe(워커 재기동 20초 내 플랜 실산출·API 200·실 NFP 9/4 에
  선행 조언 3건 NO_EDGE_WAIT 정직). **잔여** = ⓐ판정 정산기(+5/+21 세션 방향 적중 — DK-17⑤ 후속)
  ⓑ국면 실판정 실측(현재 market_context 빈 상태[새벽 재기동·당일 스캔 전] → DEGRADED 정직 —
  다음 장전 스캔 후 OK 전환·judgment 첫 등록 확인) ⓒUS 축(SPY 레짐)·플레이북 배치 forward 성과
  측정은 표본 축적 후.
  **ⓑ 수리(2026-09-03 커밋 d7ca7666)**: 러너가 최상위 `market_context` 를 읽어 영구 DEGRADED 였다(실제 키 =
  `candidates.market_context`). 픽스처를 프로덕션 중첩으로 교체·경로 부재 사유 각인. probe OK·판정 1행.

### DK-19 — 100점 트레이딩 데스크 + 국장/미장 완성형 자동매매 캠페인 (owner 2026-09-05 13시 위임 · lead 지휘)

> owner 발화(원문): "US도 자동매매. 스캔별 시나리오세우는데 그 시나리오 알고리즘 제대로 세우고, 진입할 수 있게 하고 … 실시간 종목
> 데이터들 TF별 정합성 타당성 판단해서 진짜 정확하게 매매에 참고할 수 있게 업그레이드 … 필요한 외부 무료소스들 수집하거나 크롤링해서
> 부족한 데이터 수집 채워넣고, llm모델도 gemma 로 바꿔놓고 … 대시보드 화면 UIUX 제대로 깔끔하게 … 더 정확하게 보여줄 위젯 … 50점→100점
> … 월요일부터 결과 보면서 검사 … 모든 권한 줄테니까 싹 개편할건 개편하고 보완할거 보완해봐 … 방향성 예측도 정확하게".
> owner 승인(같은 발화): 러너 재가동 · CORE 슬리브 US 체결 장부 신설 · 일일 다이제스트 텔레그램 재개 · 타 세션 미커밋 20파일 lead 처리.
> lead 해석(분리 표기): "고수익 보장"은 측정 없이 주장하지 않는다 — 완성형의 정의는 ①국장/미장 전 슬리브(DAY/SWING/CORE)가 시나리오→
> 진입→관리→정산 폐회로로 실가동 ②모든 판단 입력이 TF 정합성 검증을 통과 ③데이터 결손이 무료 소스로 채워짐 ④데스크가 그 전부를
> 정확·고급하게 표현 ⑤방향성 예측은 **캘리브레이션 측정(brier/hit)과 함께** 표시. 수익률은 표본 축적 후 측정으로만 말한다(§3-N).

- [x] **DK19-0 착수 정리(13:1x KST)**: 타 세션 WIP 20파일 lead 검토 후 수용(1e2f6bff — gemma4:12b·think:false·seed/관측 분리·미장 LLM
  승인 제거→결정론 전량 선택 v5·후보 전건 관심종목 등록·`--stop`) · 텔레그램 재개(19b6a4d1) · 러너 공식 런처로 재가동(13:15:21 KST,
  PID 35108, counterfactual 부팅·quote split active·issue 0). 주말 가동 사유 = 부팅 순서·환경 결함(S10-c 계열)은 실가동에서만 드러나고,
  월요일 06:30 premarket_early 슬롯 전에 떠 있어야 S10-e(개장 후 파일) 를 피한다.
- [x] **W1 US 진입 리허설 완료(researcher, `C:/tmp/w1_us_rehearsal/`)** — 전제 정정 3건: **9/7(월) = Labor Day NYSE 휴장**(`us_calendar.py:87`,
  진입 0 확정·수리 대상 아님) · 정규장 KST 22:30~05:00(EDT) · 다음 US 세션 = 9/8(화). 폐회로 오프라인 관통(실후보·fake 시세): 9/4 PRE 24→
  적격 19→계획 6(cost_r_above_cap 10·sector_cap 4)→등록 5/6 leg→체결 5 · 9/4 CLOSE(화 프록시) 25→계획 5(cost 18)→등록 4(거버너
  aggregate_risk 1)→체결 6. **실제 동시계획 천장 = `max_position_pct` 20% × `US_SHADOW_MAX_OPEN_RISK_PCT` 2% 조합(4~5개)** —
  `US_SHADOW_MAX_SCENARIOS=10` 은 미바인딩. 9/1~9/4 정규장 노출 0 의 기전 = REGULAR 틱 44회 전부 pending 0(9/3 v4 매니페스트
  무효·9/4 개장 4h 전 러너 사망) — **cap 0.35 는 원인 아님(재확인)**. 블로커 표 16건 중 실질 = ①러너 프로세스 사망·자동 재기동 없음
  (**W9 워치독 착수**) ②CLOSE 후보 파일이 다음 세션에 구조적 체결 불가(writer 는 다음 세션용 만료·러너 게이트는 당일만·ET 자정 reap —
  **W1-fix 착수**: 생산자 `trading_date`=대상 세션일+`observed_trading_date`) ③tick 요약 정직성(오늘 파일 없음·거버너 skip 무흔적 —
  W7 후 러너/북 hunk) ④docstring env 목록 드리프트 ⑤advisor `_MAX_ROWS` 는 moot 아님(지문·게이트 사유 표시 상한 — 판정 무해, 서술
  현행화). 화요일 진입은 게이트가 아니라 **러너 생존 + 17:00 KST PREMARKET 산출**에 달림 — 둘 다 현재 가동(components 8/8).
- [x] **W2 시나리오 알고리즘 감사 완료(researcher, `C:/tmp/w2_scenario_audit/`)** — 경로 정정(SSOT = `trade/strategy/scenario_template.py`·
  `trade_plan.py`·`strategy_spec.py`). 구조 결함: 좌표 6축이 4키(playbook/scan_strategy/thesis/strategy_id)에 분산 → 단타 목표+스윙 관리
  공존(9/4 3건) · 479 시나리오 전부 style=SWING(단타 playbook 107건이 TTL 120h) · 스캔 라벨↔playbook 불일치 상시(ORB→SWING_BREAKOUT
  19 등) · 무효화 어휘 2개가 발화 전량(rvol_collapse 232·trigger_break 230) · leg2 86% 부재(미조사) · stop 재유도 퇴화 36%(68건
  0.5% 미만). **구조 소비**: target·사다리는 25소스 confluence 소비, **stop 은 floor==entry 라 ATR 배수 1개가 구조를 완전 대체**.
  **실현 손실 직결(H1, KR 2/2)**: `structure_lo_raise` 가 진입 +87/+98초에 stop 을 −0.84%/−2.51% 로 이동(structure_lo = 사다리 마지막
  leg 가격, 사이징 분모 −18.3% 와 1:21) → 둘 다 그 스톱에 맞고 "BREAKEVEN_STOP_HIT" 로 각인 → **W2-1 착수**. **(H3, US 2/3)**: ATR 하한
  0.5× 미구속(PAA 0.288×·PBA 0.459× → −8.95R) → **W2-2 착수**. 재설계 = `SetupSpec` 1행(US `UsStrategySeed` 패턴 이식·
  `stop_is_thesis_invalidation`)·셋업별 분기 테이블·측정 계약(셋업당 20청산·mae p10·2-arm) → **W2-3(지평 1축)·W2-4(무효화 재키잉)·
  W2-5(돌파 base_low 구조 stop)·W2-6(좌표 안정)·W2-7(커널 승격)** 순서 고정(W2-1/2 뒤). 관습해(전 셋업 동일 ATR 배수) 기각 근거 3.
- [~] **W2 스캔별 시나리오 알고리즘 감사·재설계(researcher→coder)** — KR `scenario_template`/US `us_scenario` 의 구간·사다리·스톱·
  목표·무효화·time-stop 을 검색식/셋업별로 설계 감사(멀티TF 구조 기반), 관습해(단일 ATR 배수) 기각 근거.
- [x] **W3 TF 정합성 조사 완료(researcher, `C:/tmp/w3_tf_validity/`)** — 봉 정합성 판정의 **단일 소유자 부재**(세 파이프라인이 서로에게
  위임 — `intraday_signals.py:174-178` 원문). 실측: `ChartSeries.gap_count` 1,036/1,036 null(생산 5지점 전부 None 하드코딩) · 일봉 세션
  결번을 `_aligned_series` 가 압축해 ATR14/RVOL20 비연속 창(KR 2.72%·US 24.9% 심볼, 플래그 0) · 같은 심볼 1m(adjusted=false)↔1d
  (adjusted=true)가 상수 ×1.0998 공존(052710, CA 봉합면 — 시계열 내부 가드 2종이 못 보는 사각) · 분봉 as_of 최대 501h 묵어도 게이트
  0(`keep_sessions` 가 캘린더 아닌 병합집합 날짜) · US 1m 확장장 혼입(1m↔1d 41/46 불일치) · US envelope `price_basis` 필드 자체 없음·
  `fetched_at` 소비자 0 · 1m→5m/15m 일치는 동어반복(같은 fetch 파생) · **KR 일봉 캐시 계보 자기잠금**(9/4 WARNING 976 중 784 =
  `basis_conflict`: v1 unknown vs 스윕 raw 를 영원히 거부 → v2 실데이터 1/640·official 부재 425/426·혼합 omit 발화 불가·빈 파일 재fetch
  잔존 7건 포함 20260603/20260717) · 조용한 폴백 10건(분봉 절단 무플래그 → 주문 경로 근사 폴백 등). 관습해("stale 초 임계 하나") 기각 —
  실측 오차 47심볼 중 나이로 잡히는 건 4건. 채택 = **5축 판정 커널 `bar_integrity`**(COMPLETE/GAPPED/STALE/MISALIGNED/SUSPECT_CA/
  LOOKAHEAD/UNKNOWN, 기존 슬롯 `gap_count`·`coverage`·`EvidenceHealth` 재사용) + 측정 계약(SUSPECT_CA ↔ DART 공시 D+5 precision ≥0.80,
  차단률 ≤5% 사전 측정). 착수 = **T1**(계보 자기잠금 해소·재계보화 CLI)·**T2/T3/T6**(커널·결번 계량·gap_count 5지점·SUSPECT_CA·US
  envelope v2)·**T5**(분봉 절단 정직화) 코더 3팀 · **T4**(진입 hard block + safety 감사)는 T2/T3 후.
- [x] **W4 무료 소스 조사 완료(general-purpose, `C:/tmp/w4_free_sources/FINAL_REPORT.md`)** — 10축 중 3축은 기보유(야간선물·ETF/13F·KR
  투자자 동향), Finnhub 한도는 병목 아님(60콜/분). 실결손 6축 채택: ⑤US breadth = **내부 계산**(원장 511파일, 외부 콜 0) · ③VIX
  기간구조 = Yahoo caret 5종(기존 `^VIX` 와 같은 API, 각 200) · ⑥US 캘린더 시각 = BEA `release_dates.json`(200·31지표·UTC 오프셋) ·
  ⑥KR 캘린더 = 국가데이터처 `mods.go.kr` + BOK(200·실파싱·robots 허용) · ⑧EDGAR FTS(SEC 무료 재사용) · ForexFactory 필터가 EUR/JPY/CNY
  를 드롭 중(114행 9통화). **①KR 공매도 잔고 = 무료 원천 부재(6각도)** → UNSUPPORTED 유지, KRX MDC 잠금 해제는 owner. 기각 = CNN
  F&G(418+robots Disallow)·Cboe put/call(2019 종료·API 금지)·Nasdaq 옵션체인·FRED breadth. **정합성 결함(lead 판정 필요)**: 저장소가
  이미 `api.nasdaq.com`(robots Disallow) 을 US 섹터/시총 소스로 쓰고 있어 신규만 기각하면 잣대가 둘 — owner/lead 회의 항목. 착수 =
  **W4-P0a**(VIX 기간구조·BEA·ForexFactory 다통화) · **W4-P0b**(KR 경제지표 캘린더 provider·KOGL 유형 각인) · **W4-P0c**(US breadth
  내부 계산 커널·provider). P1 = EDGAR FTS(8-K 사건유형 축·SEC 10 req/s 파일락 재사용)·SPDR holdings·AAII(23주 창). owner 결정 = KRX
  MDC 본인 인증·KOGL 제2유형 해석·Alpha Vantage 키 probe·네이버 테마 robots/약관 상충·Cboe 서면 동의·nasdaq.com 잣대 통일.
- [x] **W5 데스크 UI/UX 개편 완료(c892b6e2)** — W5-a: 실 `/api/*` 31개 페이로드로 8화면 node 렌더 감사 → 결함 11건(소제목 클래스 부재·
  인라인 간격 210값 격자 밖·표 열 정렬 7건·상태 배지 팔레트 결손으로 MEASURED/WARN/INSUFFICIENT_SAMPLE 무색 소멸·미정의 CSS 변수 4종)
  수리, 토큰 SSOT 7항목 각인 + 회귀 락 4건 · W5-b: 생산자만 있던 축 5개 위젯(US 태그/등급 열·tag_edge·EOD 회고·improvement/cohort·US
  등급 정산·시드축 성과, 실 판독기 payload·키 rename 뮤테이션 red·read-only 락 20건) · lead: `--danger`→`--err`·실브라우저 스캔 레일
  렌더 확인. 잔여 = `.whale-stats` 320px 3열 고정(기존)·`pfCohortCard` 배지 소문자 1줄·실브라우저 320/390 미실측·미장 표 11열 가로 스크롤.
- [x] **W8 완료(fd7bafa2·cd41c7a2)** — PREMARKET 슬롯 개장 파생(개장−50분: 06:30~08:10 / 08:00~08:10; 9/4 실측 premarket 44m17s 로
  08:30 시작은 구조적 개장 초과, PIT 재각인은 개장 후 뉴스/상태 축 혼입이라 기각)·플랜 연속 실패 알림(prior 10·사유 200자·복구
  재무장)·S10-d 예산 노브 3종 호출부 주입+발행 로그 truncation·US 마커 14일 청소(KR 오버라이드 파생 경로 락) · 낡은 08:30 서술 3곳.
- [x] **W2-1 완료(76937bce)** — 병 = "가격이 지켜낸 적 없는 계획 좌표를 구조로 믿고 진입 직후 무제한 raise"(사다리는 인스턴스 1) →
  소스를 확정 분봉 스윙 저(`stop_manager.structure_trail_lo` SSOT)로·MFE≥0.5R arm(UNMEASURED_PRIOR·env `STRUCTURE_LO_RAISE_ARM_R`)·
  BREAKEVEN 라벨은 스톱≥평단일 때만(아니면 TRAILING_STOP_HIT)·`feature_snapshot` daily_atr/structure_lo 스탬프 · 9/4 STOP_MOVED
  두 값 byte 재현→미발화 · 집행 stop −18.3% 근본 = 사이저 min-floor 1.0×ATR(문서화된 정당 사유, 무변경 — 관리층에서 R 괴리 봉합) ·
  2-arm 은 `policy_version`(env 해시) 코호트로 대체(comparison_arms 확장 5파일은 보류). 잔여 = US 쌍둥이 가드 1줄(`us_shadow_book:1503`,
  W7 후)·ATR 값 자체 정합(스탬프로 다음 세션 판정)·`stop_below_frac` vs RUNNER 0.3×ATR 파리티. **W2-2 완료(c587e9ac)** — 전제 3건
  정정 후 실재 구멍(체결 게이트가 비용 바닥뿐) 확정, 계획이 `stop_atr_floor` 동결·체결 predicate 생산 · book 체결 게이트 hunk 는 W7 후
  lead 적용(`scratchpad/W7_diff_proposal.patch`).
- [x] **W2-3·W2-4·W2-5 완료(미커밋)** — 좌표 6축이 4키에 분산된 구조 결함을 셋업 1축으로 접었다.
  **W2-3 지평 1축**: 시나리오의 style 은 이제 후보 union style 의 복사가 아니라 **부착된 셋업**의
  `resolve_horizon`(= `StrategySpec.eod_flatten`) 파생이고 sleeve·TTL·쿨다운·목표 정책이 전부 그 축에서
  나온다(9/4 큐 479건 전량 SWING → 107건[22.3%]이 DAY 로 정정, TTL 합계 57,480h→47,208h). 검색식이 스윙
  셋업 위에 씌우던 단타 목표(`session_close`)는 지평 게이트로 강등(9/4 3건). 스캔 라벨↔playbook 불일치는
  매트릭스 SSOT 단독 판정(`classify_scan_playbook` — provenance 스탬프이지 차단 아님, 9/4 mismatch 19건).
  `project_candidate_from_scenario_records` 는 지평을 후보 style 로 되쓰지 않는다(런타임 primary 재유도
  키 보존 = side_map 조회 불일치 차단). **W2-4 무효화 재키잉**: 어휘 소유권을 thesis → **셋업**으로 옮기고
  (`StrategySpec.invalidation` 11행 분기표·레지스트리 파생) 신규 토큰 `structure_break_intraday` 의 기준선을
  그 셋업의 구조 레벨로 해소(ORB=orb_low·눌림=support_zone_lo·돌파=base_low). 고친 오배선 = VWAP 리클레임이
  VWAP 을 안 보던 것 · 눌림이 자기 존 하단 아닌 flat support 를 보던 것 · 갭필(PULLBACK)이 trigger_ref=entry1
  로 "진입가 아래=정상 대기"를 무효화로 읽던 것. pre-touch 억제는 KR 어댑터(`scenario_phase_guard`)에만
  얹어 US 파리티 락 무접촉. **W2-5 돌파 base_low**: `stop_structure="base_low"`(S04/S05/S08) + 멀티TF
  최근접 지지존 하단 + ATR 하한 widen-only, floor provenance 5종. 부수 근본 1건 = min-floor 가 `floor > entry`
  (호가 라운딩의 정상 산물)를 면제하던 분기 제거 — 9/4 264건 중 **76건(28.8%)**이 계획 스톱 0.32~0.99 ATR
  이었다. 계획 스톱 거리(ATR) p10 0.40→1.00 · p50 1.00→1.25 · p90 1.02→1.80. 새 수치는 전부
  UNMEASURED_PRIOR + env 노브(`BREAKOUT_BASE_MAX_ATR`) + 측정 계약(셋업당 청산 20건·mae p10·2-arm
  policy_version 코호트) 사전 등록. 검증 = 신규 계약 53건 + 뮤테이션 9종 전건 red. 잔여 =
  `trade/learn/measurement/manage_resim_replay.py` 가 구 `resolve_stop_source_level` 직호출이라 돌파 코호트
  재현이 실행 경로와 갈라짐(그 파일 타 세션 소유 — 1줄 hunk 필요) · S02/S06/S07 은 stop_source 가 자기 트리거
  레벨이라 `structure_break` 미선언(대체 구조 미측정·가드 docstring 에 명시).
- [x] **W2-6·W2-7 완료(미커밋)** — **W2-6 좌표 안정**: "같은 후보·같은 완료봉이면 좌표 byte 동일"을 깨는 갈림 2계급을
  9/4 실 원장·실 후보로 특정·수리했다. **C1 격자 이탈 재유도** = pre-entry 재작성(`decide_preentry_rescenario`)이 당일 구조
  스칼라(VWAP 등)를 호가 정렬 없이 각인 → 시나리오 stop 이 시장에 없는 가격(전이 원장 1,168행 중 **450행** · 479 시나리오 중
  **218건 45.5%**)이 되고 raise-only 병합이 그 좌표를 영구 고정 → 채택 판정은 raw 로 두고(새 케이스 유입 0) 채택분만
  `round_to_kr_tick(down)` 정렬·재검 → 격자 이탈 450→0행·218→0건, stop 변경 251→142건(1틱 미만 잡음 133건[53.0%] 중
  109건[43.4%]이 no-op 화). **C2 격자 정렬 소유권 공백** = `place_dynamic_ladder` 는 "조립 함수가 정렬"을 계약으로 raw leg2 를
  내는데 스캔 경로는 조립 함수를 안 거쳐 후보 파일에 그대로 각인 → 시나리오 `entry2` 격자 밖(큐 적재 286건 중 8건) → intake
  `_resolve_entry2` 가 range_frac 형제와 같은 규약으로 정렬(정렬로 range 이탈 시 range_frac 폴백 = 2차 유실 0, 나머지 278건
  byte-identical). `resolve_leg2` 자체는 무접촉(place 경로 `has_minimum_leg_gap` 입력이 바뀌면 사다리 성립 여부가 달라짐 = 기하 변경).
  **좌표 지문** `ScenarioRecord.plan_fingerprint`(적재 시 각인·좌표를 바꾸는 경로는 재계산 안 함) + `current_plan_fingerprint`/
  `plan_coords_drifted` + 전이 원장·rewrite 로그 3필드(`plan_fingerprint`/`coord_fingerprint`/`coord_drifted`, 구 레코드 = `""`/`None`
  = 판정 불가이지 "안 갈렸다" 아님). 실측 재확인(무변경 축) = 생산자 결정성·intake 재키잉·재기동 왕복·무효화 기준선 후보/레코드
  경로 일치 전부 **drift 0**(9/4 후보 412). **W2-7 커널 승격**: `trade/shared/quant/setup_geometry.py` 신설 —
  ATR 스톱 하한(widen-only)이 KR `trade_plan._finish_plan`·`risk_sizer.size_long`·US `build_us_scenario` 세 곳에 따로 있던 것을
  한 구현으로(`apply_stop_atr_floor`·`stop_atr_floor_distance`) + 좌표 지문 SSOT. **값 byte-identical 실증** = 승격 전 표현식
  monkeypatch 대조로 KR 스캔 플랜 412건·US 시나리오 274행(11파일)·사이저 54조합 **전건 diff 0**. 나머지 KR/US 기하(레벨 선택·
  사다리 배치·목표)는 같은 규칙의 두 구현이 아니라 서로 다른 알고리즘(KR=멀티TF confluence · US=전일 레인지x시드 오프셋)이라
  합치는 것이 재설계 = 승격 대상 아님으로 판정·커널 docstring 에 각인. 검증 = 신규 락 71건 + 뮤테이션 9/9 red + 영향 2,801/3,957
  통과·ruff 클린. 잔여 = ①`ladder_leg1/2` 는 **후보 파일 표시 필드**로는 여전히 raw(정렬은 시나리오 좌표 경계에서만 — 데스크
  사다리 표시가 격자 밖일 수 있음, 소유 = candidate_writer) ②`breakout_base_max_atr()` 가 호출 시점 env 를 읽어 스캐너/러너
  프로세스의 env 가 다르면 구조 stop floor 가 갈릴 수 있음(현 배선은 in-process 라 미발현·지문이 사후 검출) ③본 수리는
  **오프라인 실측만**(실가동 원장에서 `coord_drifted` 실발화 확인은 러너 재기동 후). **미수리 적발 1건(정직·
  소유 판정 필요)**: 무효화 기준선의 **경로 분열** — 밴드 패스는 `evaluate_scenario_invalidation`(레코드가 부착한
  셋업 = W2-4 규칙)로, 진입 veto·observe·shadow 는 `evaluate_candidate_invalidation`(투영 후보의 `allowed_playbooks`
  에서 **primary 재유도**)로 각각 해소한다. 공존 형제 셋업 레코드에서 두 값이 다르다 — 9/4 실측 **124/427건
  (29.0%)**, 예: 067290 SWING_TREND_FOLLOW 레코드의 기준선이 레코드 경로 1,246 vs 후보 경로 2,951.6. W2-4 가
  레코드 경로만 고쳤고 후보 경로가 남은 형상이다. 수리 = 호출부가 레코드 셋업(`primary_override` 축)을 넘기게
  하는 1인자 확장이지만, **무효화 발화 시점이 29%에서 바뀌는 게이트 변경**이라 W2-6 의 "기하 변경 금지" 밖 —
  safety 감사 동반한 별도 슬라이스로 등재.
- [x] **W9 러너 워치독 완료(6ddd5323·40bb947b)** — 판정기(`runtime_watchdog.run_watchdog_once`: desired_state·heartbeat 분류·durable
  breaker)는 이미 있었고 호출자가 macOS plist 뿐이라 Windows 에서 0회 실행 = 9/4 자동 재기동 부재의 근본. 워커 5분 슬롯으로 배선: 가동
  요구 창(KR 평일 06:00~16:30 KST·그 외는 ET 날짜가 US 개장일일 때만)·죽음 = heartbeat stale(900s prior) ∧ 프로세스 부재(cmdline 신원 —
  Windows 는 pidfile PID ≠ heartbeat PID 가 정상)·운영자 진입 스위치 ON 일 때만 재기동(pause 파일 부재 = 의도 미상 = 미기동, 생성도
  안 함)·kill 활성/손상 미기동·공식 런처 `restart_bot.py start` 위임 1곳·breaker 30분 3회 halted+경보·hung(살아있는데 심장 정지)은 경보만
  ·원장 `runner_watchdog.jsonl`+스탬프 · 워커 AST 경계 락 신설(뮤테이션 9종 red) · `/api/ops` 배선 diff 제안(W5 후 lead). 9/5(토) probe
  = `skip_no_window` 정답. 잔여 = 워커 재기동 후 실발화 확인·`runtime_watchdog.lock` 미취득(구 CLI 수동 실행 시 writer 2)·`--with-runner`
  데이터 봇은 대상 밖(설계)·`desk_bot_control.log` 에 토글 감사 라인 0(미확인).
- [x] **W1-fix 완료(0d23d1ce)** — CLOSE 후보 `trading_date` 가 관측일·대상 세션 두 의미를 겸하던 결함 → writer SSOT `us_target_session_date`
  (CLOSE 만 다음 NYSE 거래일·Labor Day 건너뜀)·`observed_trading_date` 신설·파일명/마커 관측일 유지 · 소비자 14곳 전수(reader identity·
  워커 슬롯 유효성/관심종목 수명주기 = 관측일 축, 정산기 관측일 고정으로 동결 계약 byte 불변, desk 표시 diff 제안) · 오프라인 재현
  AFTER 등록→화요일 REGULAR pending 1(승인 identity 세션 경계 일치 실증). 잔여 = 9/4 CLOSE 실파일은 구 스키마라 재스캔 전까지 미등록
  (백필 안 함)·`us_shadow_runner:731` 게이트 계약 테스트(W7 후)·CLOSE 관측 지평 H−1 비대칭(측정 소유자 결정).
- [x] **W3-T5 완료(df27bd1b)** — `fetch_minute_series`(MinuteSeries: truncated_at·reason 4종·pages)·구 API 얇은 어댑터(메타 버림 명시)·
  `IntradayBarIntegrity`(차단 = FETCH_FAILED/SERIES_TRUNCATED, 기록 = MERGE_GAP/EMPTY_SERIES — KR 1m 119/125 세션 내부 결손(15:20~
  15:29 단일가) 실측 근거)·이음매 구멍 계량·스캔 enrich 절단 시 ORB/VWAP 태그 미생성+경고 · 전제 정정: 9/4 6심볼 "중도 절단"은 fetch
  시각 스냅샷(정상) · **W3-T4a 착수**(리테스트 확증 미확증·rescue 보류·entry_deny 원장·order_loop 파리티·집계 로그 — T5 diff 5 hunk).
  ⚠️ **공유 파일 커밋 사고 2회**(lead): 6ddd5323 이 W1-fix 워커 3줄을 삼켜 HEAD import 파손(0d23d1ce 로 복원)·5ab738e9 가 S11-f
  `git mv` 삼킴 — 재발 방지 = 공유 파일(worker·paths·desk.html·us_shadow_book·공용 테스트)은 커밋 전 `git diff` 에서 타 코더 마커 확인
  후 hunk/blob 단위 스테이징. (3회째 = e7358ba3 blob 조립이 P0c hunk 를 중복 삽입 → HEAD F811, 7337c5a8 로 제거. 교훈: blob 은
  **HEAD 가 아니라 직전 blob** 위에 쌓는다.)
- [x] **W3-T1 완료(a002ebca) + 실데이터 재계보화 집행(lead)** — 근본 = `_supplement` 가 `unknown` 을 "다른 확정 기준"으로 취급해 v1↔KIS
  스윕이 영원히 `basis_conflict`(784건/98날짜) → 분기표(미상∧확정 = 겹치는 봉 대조 승격·불일치 거부+`basis_upgrade_refusal` 각인)·
  창 밖 날짜 캘린더 봉인·휴장 봉인 예산 면제·`--relineage` CLI(dry-run 기본, 뮤테이션 4/4 red). 실 캐시(백업 `C:/tmp/w3t1_live_backup`)
  dry-run = 리허설 byte 일치 → apply: **승격 339·봉인 212·거부 85** → `--rebuild-mismatched`: 수정주가로 판명된 85날짜(20260323~0724,
  구 스윕 `FID_ORG_ADJ_PRC=0` 잔재·분할 배수 0.1/50/80 어긋남)를 아카이브 원주가로 재구축 → 재실행 **ALREADY_TYPED 425·REFUSED 0**.
  계보 unknown 425→1(20260902 아카이브 미커버) · official 1→425날짜. 잔여 빈 파일 20260603·20260717 은 **KR 휴장 실측 3소스**
  (KIS 전종목 일봉 부재·Open API 0행·아카이브 `krx_days` 명시 0종목, 그날 `bars` 497행은 전부 US 종목) → `KR_AD_HOC_CLOSURES`
  (edf849c4) 로 캘린더 선판정·봉인 214. W3-T2 가 잰 후보 193/193 GAPPED 오탐의 원인이 이 2일이었다.
- [x] **W4-P0b 완료(bbe603d5·2e193d26)** — mods.go.kr 월간 HTML+연간 XLSX(실호출 fixture sha 고정·엑셀 시각 일련값 numFmt 판정·요일
  교차검증·supersede 분리)·`macro_release.v1` country=KR·**KOGL 유형 미확인 → 기본 OFF(fail-closed)+출처표시** · lead 배선: 워커 슬롯
  (24h)·공용 macro 원장 **country 필터 3곳**(KR 일정이 US 진입 보수화 게이트를 발화시키는 경로 차단·회귀 락)·surface `kr_macro_calendar`
  섹션+봇-off 미러·캐시 부재 = OFF 사유 정직. 결손 = **금통위 일정(BOK 미probe)**. owner = KOGL 유형 확인 후 `KR_MACRO_CALENDAR_ENABLED`.
- [x] **W4-P0c 완료(b6be3b33)** — `trade/shared/quant/breadth_internals`(KR/US 공용·A/D 직전종가 대비·%>MA20/50/200 분모 동봉·52주 NH/NL·
  CA 가드 주입·청크==일괄) + `us_breadth_provider`(원장 파생 콜 0·LIVE/STALE/EMPTY/BROKEN·일 원장 세션 키 불변·동결 계약 250관측/|t|≥2·
  **health 라벨 미생성 락**·가중 0). 9/4 실측 A/D 1.038·%>MA200 58.8(분모 4,420)·NH 81/NL 52 · 6~8월 NH 379→69 협소화 관측(신호 아님).
  정직 결손 = 8/26 이후 세션간 심볼 churn 300~380(원장/벌크 소관)·252세션 CA 점프 18% 제외. 소비자 배선 = **W10-A/B**.
- [x] **W7 완료(e7358ba3, owner 승인 장부)** — `trade/shared/contracts/us_core_book`(KR 자매 필드 기계 락·`screen_asof<trade_date`
  look-ahead 계약) + `us_trade/manage/us_core_rebalance`(월 1회 등가중·counterfactual·실주문 0 AST 락·보통주 자격 게이트 = 9/4 스크린 상위
  10 중 GOOG 의무전환 우선주 2슬롯·PBI $0.00 종가 미상 편입 차단·재시도/backoff) · 러너 레인 배선 · 성과 리더 CORE UNSUPPORTED→실집계
  (표본 0 = INSUFFICIENT_SAMPLE) · 슬리브 스탬프 전략 1건 지문(U-C 회전 결함) · 뮤테이션 8/8 red · 자기 결함 4건 자가 적발. 판정: CORE 는
  `US_SEED_SLEEVES` 에 넣지 않음(시드 경로 비경유·성과 행 이중 소스 차단 — `US_LEDGER_SLEEVES` 신설). 잔여 = 실가동 표본 0·동일 발행사
  이중 클래스(CIK 필요)·`preferred` 휴리스틱·데스크 CORE 필드(W10-A).
- [x] **W2-2 book 게이트 적용(e1f4593b, lead)** — `plan_stop_atr_floor` pending leg 동결·체결 후 평단 기준 ATR 하한 재판정·거부 영수증
  (계획 생존)·book 테스트 3건 + US 본전 라벨 쌍둥이 가드(스톱≥평단) + 러너 등록 등식 주석(W1-fix).
- [x] **W3-T2/T3/T6 완료(c4e0c185)** — `bar_integrity` 커널(값객체 불변식 2: COMPLETE=코드 0·비COMPLETE=코드 필수, UNKNOWN>COMPLETE) ·
  `gap_count=None` 5지점 전수 계량·coverage 실값·`BarData.bar_integrity`·US envelope v2(`price_basis=adjusted` yfinance auto_adjust 근거,
  경계 교차 MISALIGNED) · 052710 교차 TF 상수 편차 −9.08%(spread 0.005%p) = SUSPECT_CA 회귀 · D+5 precision 계약 0.80(표본 1 — 미측정)
  · 원안 정정: DART governance 에 무상증자/분할 endpoint 없음 → 공시 표제축 대조(액면분할 표제 사각 정직). dry-run: 일봉 KR 2.72%/US
  24.94% GAPPED · 분봉 213 중 42 GAPPED(흩어진 무거래 분) · US 정규장 태그로 MISALIGNED 29→5. **실데이터 envelope v2 적용(lead)**:
  511/511 migrated·재실행 0(백업 `C:/tmp/us_ohlcv_backup`). 원장 생산자(census 슬롯) = **W10-B**.
- [x] **W3-T4a 완료(5d576215)** — RETEST_ARMED ∧ 확정봉 부재 ∧ FETCH_FAILED/SERIES_TRUNCATED → 근사 폴백 확증 보류(`bar_integrity_
  degraded`·entry_deny.v1·sink 지연 생성·무사건 틱 I/O 0)·rescue 스톱 값 폐기(SL 하향 0)·observe/order 파리티·절단 집계 로그 · seam
  없는 feed byte-identical · 뮤테이션 4/4 red · 영향 1,245 통과. 판단(미실측) = SERIES_TRUNCATED ∧ 버퍼 존재는 비차단. **safety-auditor
  감사 착수**(T4a+W2-2 게이트+W7 레인).
- [x] **W6 quant 적대검수 완료(opus, `C:/tmp/w6_review/`)** — 원 파이프라인 byte 재현(IC 0.12844·t 8.189) 후 판정: 월 rank-IC 는 실재
  (정직축 V3 = KR 보통주·수정주가·CA 제외: IC 0.0955·NW t 9.2)하나 **①5분위 단조는 로그-상대 지표 아티팩트**(단순수익은 Q5<Q3, 원인 =
  `vol_20` 역변동성 정렬) **②롱온리 net 초과수익 = −0.016%p(t −0.08)** — 동결 계약(rank-IC t≥2)을 12배 통과하면서 실현 알파 0 →
  **F19: 계약에 비용 후 초과수익 팔 부재** ③가격축 원주가(주석 "수정주가" 거짓) ④유니버스에 US 500·ETF 1,249 혼입(제거해도 IC 유지)
  ⑤10피처 증분 0.004(vol_20 단독 0.0915) ⑥시총 Q5 IC 0.041 ⑦MDD −45.7%·9개월 연속손실 미보고 ⑧"중앙값 초과" 허들 아님(중앙값 −1.68%/월)
  ⑨KST 격자 오류 ⑩자기상관 t 팽창 = **기각**(ρ₁≈0) ⑭US "15개월 t 0.39" 는 basis UNKNOWN·CA 가드 부재라 미측정. **W6-b/c/d 착수 조건
  (lead 판정)**: 2차 팔(비용 후 초과 단순수익 vs 같은 스캔 또래 등가중 — `CONTROL_SAME_SCAN_PEERS` 재사용) 사전 등록·min 24관측 또는
  `UNDETECTABLE_AT_THIS_N`·adj_close/KR ST/|Δlog|>0.27 omit/KST 월말·vol_20 직접 투입 금지·2~3축 축소·**"확률" 숫자 노출 금지(등급/분위
  + 단순수익 축 reliability + MDD/연속손실 병기)**·규모 구간별 IC 병기·US 는 W6-f 백필 전 판정 금지.
- [x] **W6-a 완료(b1051e84)** — 41.3% 의 정직한 번역 = 레인별 41.9/41.1%·**세션쌍 기준선 대비 가중 +2.4pp·코호트 평균 −5.4pp·독립 관측
  6 세션쌍(하한 12)·부호 혼재 = 판정 불가**. `session_baselines` 보조 테이블(user_version 2 유지)·정산 패스 안 기준선(같은 reader·look-
  ahead 0 뮤테이션 락)·방향 구성 반영 expected_hit_rate·Brier `NOT_A_PROBABILITY`(calibration null 실측). 선택 효과 미분리(발행 모집단 ≠
  원장 유니버스 — 각인). 가동 중 원장에 빈 테이블 생성됨(무해·가역). 데스크 `scorecardSkill` = W10-A.
- [x] **W4-P0a 완료(9ad5e7a3·2f73b6c3)** — VIX 기간구조(caret 8종 전부 200: VIX 14.53/VIX3M 17.61 콘탱고·`^VXN` 미배선·6회/일 예의·일
  원장·사실시트 소축 순서 락) + BEA 발표시각 파서(**기본 OFF** — GDP/PCE 를 이벤트 게이트에 넣는 것은 거래 동작 변경 = owner 판정) +
  ForexFactory 다통화(비-US 는 슬러그만·kind 승격 0 — "German Prelim CPI"→CPI 오승격 실측 차단·기본 US) + **ADP 유령 NFP 차단**(부분
  문자열 매칭 누수) · lead 배선: refresh 슬롯 1h. 잔여 = Yahoo/BEA robots 원문 미열람(owner 노출 등급)·W6-e 정산 필드명 정합 미확인.
- [x] **W6-e 완료(af66d1b2)** — 폴백 market_context 가 breadth 를 통째 버리던 결함(재료는 디스크에 있었음) → 캐시-백드 build(네트워크 0·
  세션당 1회·fingerprint) · `above_ma200_pct`(27.0/17.8)·`concentration_hhi`(0.1295/0.0056)·`index_up_breadth_down`(같은 세션 봉만 —
  세션 혼합 결함 자가 적발) · 두 writer 강등 경합 차단 · 수급 미조회 사유 각인(수급 캐시는 스캔 코호트 5.7% 라 시장 수급으로 날조 기각)
  · vkospi UNSUPPORTED · confidence 2/7→3/7(분자 부풀림 없음) · 중복 커널 자진 폐기 후 P0c 공용 커널 위 재구현 · `market_direction_
  forward` 정산기(DAY·60일 하한·Brier 확률 있을 때만·t/p 미산출) · GBM 재계산: 워밍업 0채움 268행 교정해도 헤드라인 불변(KOSDAQ 소엣지
  BSS 0.008~0.011·KOSPI CI 0.5 걸침 = 판정 불가). 소비자(워커 슬롯·스캔 경로·표면 화이트리스트) = **W10-A/B**. 계약 인스턴스 2벌
  (KR/US `*_BREADTH_MEASUREMENT_CONTRACT`) 공용 승격 = lead 잔여.
- [x] **safety-auditor 감사 완료(T4a·W2-2·W7, opus read-only)** — accepted: **A1 S2(선재)** `file_lock.try_lock_exclusive` seed-write/flush 가
  경합 처리 밖 → PermissionError 를 `scenario_queue._guard` 가 삼켜 **인스턴스별** RLock 로 degrade(같은 프로세스 3 writer 미직렬화) —
  probe 40회 중 8회 enqueue 유실·저장소 테스트 간헐 red · A2 S3 T4a deny 원장 매 틱 과기록+`would_trigger=True` 거짓(되돌림 미발생 틱
  포함) · A3 S3 rescue 행이 `entry_deny.v1` 계약(armed·would_trigger True)과 어긋남+주석 미갱신 · A4 S3 "주문 경로 배선" 표현 과장(실효
  = IMMEDIATE→QUEUE 라우팅 강등; 발주 권위는 would_trigger/fire_gate 불변) · A5 S3 관리 경로 `live_swing_low` 무가드 비대칭(raise-only
  라 SL 하향 0·조기 상향 가능). rejected 6(leg2 자기거부·영속 유실·ABORT 뒤집기·본전 라벨·CORE 이중 편입·주문 능력) 전부 근거 확인.
  uncertain = deny sink 락 중첩·CORE 동기 폴 예산·`entry_size_mult` 미전달·crash-tail 영구 정지 무알림(U4). **수리 코더 착수**(A1 file_lock
  +scenario_queue diff 제안·A2 정직화+dedup·A3 계약 현행화+stage 필터·A5 seam·U4 알림·R4 톨러런스). 감사자의 "러너 미가동" 관측은
  오류(pythonw 35108 ALIVE·heartbeat 10s — `/api/ops` 실측).
- [x] **W4-P1 완료(3820f771)** — EDGAR FTS 8-K 사건유형 색인(SEC 정책 원문 "10 requests/second·declare your user agent" 인용 → 기본 ON·
  기존 10 req/s 파일락·PIT = `sec_submissions` 수리시각 exact 또는 제출일 22:00 ET 상한 basis 동봉·look-ahead 락) · SPDR 섹터 ETF
  holdings(robots 허용·약관 미확인 → 기본 OFF; XLK 74종목 vs NASDAQ 라벨 **불일치 17/73 = 23.3%** 실측 — 분류 체계 차이 가능, 잣대
  owner) · AAII 설문(13:27 robots 허용 → 21:40 Imperva 403 봇 벽 = 기본 OFF·우회 0). 가중 0·소비자 무배선 락·diff 제안 3건(us_scan S05
  provenance·섹터 SSOT 교체·사실시트 소축). owner = SPDR/AAII 약관 확인·섹터 잣대. ⚠️ 전수 pytest 는 W2-4 WIP(`strategy_spec`
  invalidation non-empty) 로 일시 collection error — 코더 진행 중.
- [x] **W10-A 완료(819fd79d)** — 9종 표면 배선(KR breadth 3축+내부지표 분모·US breadth 카드·봉 무결성 배지·스코어카드 스킬 줄·CORE 축·
  대상세션/관측일 라벨·/api/ops 러너 워치독[정정: 원장은 일자 파티션 아님 — 스탬프 1차·사건 원장 폴백]·KR 지표 캘린더 카드·/api/market/
  vix_term) + `briefFactLeaf` [object Object] 수리 · 915 passed · 인라인 스크립트 10블록 node --check. 잔여 = `tests/conftest.py:55`
  실 스냅샷 트립와이어 신원 `(size, mtime_ns)` 가 Windows 시계 tick 안 재쓰기에서 충돌(probe 200회 중 116) — 가드 자체의 잠재 결함
  (소유자 판정) · 실브라우저 레이아웃 미확인.
- [x] **W10-B 완료(4c107e13)** — US 스캔 breadth(콜 0·fail-soft·evidence·일 원장)·후보 `provenance.market_context`(None=키 부재 byte 락)·
  KR 스캔 breadth_internals/hhi(warm memo 재사용 — 첫 패스는 None, 다음 패스 채움)·워커 슬롯 3종(market_direction_forward·bar_integrity
  census·SUSPECT_CA D+5 대조 = 관심종목 공시 피드만 대조 상대라 표본 협소, 미장 미대조) · 461 passed. lead 후속(0c-후 커밋) = W6-b 워커
  슬롯 + `iter_breadth_builds` 공개 seam.
- [x] **W6-b/c 완료(b6a79ff3)** — `sdg.r1` 계약 동결(피처 3축 역행 prior·vol_20 배제·날짜별 5분위+시총 5분위·KR 보통주·SSOT 가격 경로·
  PIT 진입가·**2팔 = rank-IC NW t≥2 ∧ 비용 후 Q5 초과 단순수익 NW t≥2·min 24**·확률 어휘 AST 락·weight≠0 생성 거부). 검수 컷 |Δlog|>0.27
  은 **기각**(log(0.70)=−0.357 라 합법 하한가 전량 오판 = 2026-08-04 패자 소멸 편향 재발) → 저장소 ±31% 가드 위임 + 등급별 탈락 수 동봉.
  실데이터 17/24 관측(전건 BACKFILLED_SNAPSHOT 생존편향) = **UNDETECTABLE_AT_THIS_N**: IC +0.040(NW t 1.8)·net 초과 −0.92%p/월(NW t
  −1.6)·MDD −51.7%·Q1 평균 +0.56% vs 중앙값 −4.09%(rank 축과 돈 축이 반대 부호 — 2팔 계약이 잡는 함정). 데스크 카드 의도적 미제안
  (표시할 사실 = "17/24 축적 중"뿐). PIT 관측은 워커 슬롯으로 월 1건.
- [x] **safety 감사 수리 완료(1475fb3f — 코더 429 종료 후 lead 가 회귀 2,277건 통과 확인·커밋)** — A1 `file_lock` seed-write 경합 처리
  (Windows sharing/lock violation 5/32/33 = 계약 반환, bounded 재시도, 그 외 OSError 는 raise) · A2 deny 원장 `would_trigger` = "근사
  폴백이었다면 이 틱에 확증됐을까" 를 `_retest_hold_verdict(bars_degraded=False)` 로 재판정(규칙 재구현 0)+심볼×사유×거래일 dedup ·
  A3 `entry_deny.v1` `features.stage` 1급 좌표(entry_gate 기본/rescue_stop)+`filter_deny_stage` 판독·`full_chain_replay` 합산 분리 ·
  A5 관리 경로 `live_swing_low` 무결성 seam(degraded 면 None = 트레일 미갱신·raise-only 불변·사유 로그) · U4 CORE 저널 UNTRUSTWORTHY
  alert(영수증 alert 블록·CRITICAL·러너 stdout 최우선 조각) · R4 US 본전 라벨 `isclose` 톨러런스. **A1 후속(lead, 27c2e436)**: 시나리오
  큐 프로세스-내 락을 인스턴스별 → lock 경로별 공유 RLock(`_process_lock_for`) — 두 인스턴스 동시 enqueue 테스트 10/10 통과(종전 간헐 red).
- [x] **W2-3/4/5 완료(27c2e436 — 코더 세션 종료 후 lead 가 592/2,277건 회귀 확인·커밋)** + lead 잔여 = `manage_resim_replay` 를 W2-5 floor
  SSOT(`resolve_structure_stop_floor`, 계획 앵커·일봉 ATR 동일 입력)로 정렬(돌파 코호트 재현이 실행 경로와 갈라지던 1줄).
- [x] **owner 포괄 승인(2026-09-06 02:40 KST, 원문)**: "필요하면 전부 승인할께 … 수익·데스크·데이터 수집·전략 시나리오 생성판단에 도움되는것들은
  그냥 전부 너 판단해서 설치하고 수집하고 해 … 개인 데스크앱 … 배포 안해". lead 집행 = `env/trade.env` 에 `KR_MACRO_CALENDAR_ENABLED`·
  `SPDR_SECTOR_HOLDINGS_ENABLED`·`AAII_SENTIMENT_ENABLED` 추가(append-only) · 루트 잔재(구 shared 디렉터리의 kill_switch 사본) 삭제(실 kill =
  `data/state/kill_switch.json`, DATA_STATE_DIR 절대경로 실측). 여전히 별도 = 실주문·prod 점화·kill 해제·Phase 승격.
- [x] **KRX MDC 공매도 순보유잔고(KR 마지막 UNSUPPORTED 축) — 수집·임포트·provider 완료(W11-C 16179d1e)**: owner 크롬 확장 페어링 후 lead 가 로그인
  세션으로 실측 — `getJsonData.cmd`(bld `dbms/MDC/STAT/srt/MDCSTAT30501`, searchType 1, mktTpCd 1/2)는 무세션 400 LOGOUT·세션 200, 공표
  지연 T+2(9/5 최신 = 20260902). Chrome 다중 다운로드 권한 벽(2파일 후 .tmp 정지)·`a[download]`/폼 POST 다운로드 차단 → **루프백 수신기**
  (`scratchpad/mdc_receiver.py`, 127.0.0.1:9199, CORS, MDC CSV 형식 cp949 재현)로 페이지 JS fetch → POST 하여 `data/inbox/krx_mdc/
  short_balance/<KOSPI|KOSDAQ>_<date>.csv` **482파일 = 241세션(20250905~20260902, 46MB)** 적재(사이트 CSV 와 헤더·따옴표·숫자 형식
  동일 실측). 비밀번호는 lead 가 입력·저장하지 않음(owner 기존 세션만). 재수집 = 같은 JS `window.__ingest([dates])`.
  **W11-C**: 인박스 임포터(cp949·영숫자 종목코드 `00104K` 실측 교정·멱등·CONFLICT 보존)·공표일 원장 `short_balance/`(구 `short/` 와 분리 = 두 writer 회피)·
  판독 provider(네트워크 0·LIVE≤3세션)·스캔 번들 `short` 주입·종목분석 실 provider. **실 임포트(lead)**: 482파일 → `IMPORTED 482`·11.8s·원장 241파일
  (20250905~20260902)·processed 482·인박스 0. 잔여 = 워커 인박스 드레인 슬롯(diff)·near-zero base SURGE floor(가중 전 필수)·원장 보존 정책·
  `short_interest.py:20` 낡은 서술.
- [ ] **W11-B(진행)**: Alpha Vantage 무료 키 provider(NEWS_SENTIMENT·EARNINGS_CALENDAR 후보 — 예산 원장·키 마스킹 락).
- [x] **W11-A 완료(2c4ee612)** — EDGAR 8-K 사건축(스캔 seam·provenance byte 락·EOD ≤8콜·데스크 열)·SPDR 관측 슬롯+불일치 리포트
  (소속 교체 없음 = owner 잣대)·AAII 사실시트+주간 슬롯·**BEA 발표시각 ON**(GDP/PCE 당일 US 신규 진입 보류·KR ADD 거부 = 유일한 거래 동작
  변경, `PUBLIC_MACRO_BEA_SCHEDULE_ENABLED=false` 로 취소)·ForexFactory 다통화(브리핑 US 필터 SSOT·표면 foreign 분리) · 1,366 passed ·
  뮤테이션 6/6. 실물 = 워커 재기동 후 durable 3파일(`us_8k_event_index`·`us_sector_etf_holdings`·`aaii_sentiment`).
- [x] **W6-f 완료·실적용 완료(lead, 2026-09-06 03:5x KST)** — 도구(0f9574ae) + diff A(`ohlcv_issue_values` 상대 허용오차, d5415543) 를 **fetch 전에**
  적용(첫 fetch 는 구 코드 로드라 중단·새 spool 재fetch) → fetch 요청 6,170·수집 5,913·seam 제외 252(역분할 최대 log 5.3)·미확인 55·결측 5·행
  10.9M → merge 커버리지 0.9583(게이트 0.90)·신규 2,003날짜 → **실원장 2,514파일(20160906~20260904, 1.03GB) 캘린더 결측 0·초과 0·
  price_basis adjusted 2,514/2,514·기존 501 불변**. 프로덕션 판독기 실측: AAPL/MSFT 10년 COMPLETE(임시휴장 등재 효과)·ACCO GAPPED 3(구 16 —
  ULP 수리 효과). ⚠️ `C:/tmp/us_ohlcv_backup` 은 **v1 envelope 스냅샷**(봉 동일·price_basis 없음) — 롤백 시 `migrate_envelope_price_basis`
  재실행 필수. 잔여 = 1~2% 드리프트 253심볼 잔여 봉합면(2% prior)·seam 252심볼 2024-08-22 이전 결측(정직)·생존편향(2016 커버리지 51.5%)·
  US 방향 등급 자매 seam B(심볼당 판독 16.7~22.9s 실측 → 벌크 판독 필수·CA 가드 소비자 측·USD 비용 함수화).
- [ ] **W13 데스크 재정립(owner 2026-09-06 06:2x 원문)**: "국장탭이랑 미장탭 나뉘어져있는데 한 페이지 안에서 탭구분 … 자동매매 페이지에 어울리는 화면 …
  각 페이지 화면안에 어떤 탭이 들어가야할지, 그 탭에는 어떤 정보가 들어갈지, 어떤식으로 보여줘야할지 개발명세서 … 모바일에서 사이드바를 아래로
  가로로 … 빈공간 많은 박스 배치 … ai티나지않게, 30년차 전문 트레이더 관점". 절차 = ①현 11화면 인벤토리(researcher, `C:/tmp/desk_inventory/`)
  ②개발명세서 **완료**(lead — `flow_V2/surface/plan.md` §W13 a6d4fb2a + owner 아티팩트 https://claude.ai/code/artifact/84944136-a060-4742-afef-e70c76915026) ③구현 코더(모바일 하단 레일·KR/US 탭 통합·자동매매 화면·빈칸
  재배치, impeccable 스킬) ④실브라우저 390/768/1440 검증. 결정(lead) = **US 섹터 SSOT 는 NASDAQ 유지·SPDR 은 교차검증** · US 등급 계약
  `usdg.r2` 시총 하한 $300M(W6-h) · owner 요청 채널 신설(W12-A: `owner_requests.json` → 헤더 알림 + 지도 탭 요청사항).
- [ ] **데스크 헤더 DEGRADED 사유(실브라우저 실측 05:5x)** — `instrument_workspaces` PARTIAL(SCENARIO_CANDIDATE_MISMATCH 47·SCENARIO_EVIDENCE_MISMATCH 6·
  CANDIDATE_NOT_PINNED 41) · `trading_scenario_views` PARTIAL(ANALYSIS_IDENTITY_MISSING 53 — `auto-evaluation-*` 요청의 exact analysis
  revision 부재) · `sector_rs` 낡음(8/28, 주말). 오늘 스캔 0 이라 9/4 이전 산출의 identity 드리프트로 추정(**미확인** — 월요일 첫 스캔·평가 후
  재측정하고 지속되면 identity 재키잉 슬라이스). `kr_macro_calendar` 소스헬스는 24h cadence 라 익일까지 DISABLED_BY_CONFIG 표기 잔존(캐시는 36행 실존).
- [x] **W13-C1 완료(588b1814)** — IA 8화면·단축키 1~8·`NAV_REDIRECT`(us→auto/US 전환기)·`marketTabs` 공통 부품·모바일 <820px 하단 탭바 5칸+더보기
  시트(실브라우저 375px 확인: 레일 소멸·콘솔 에러 0)·레일 @media 상충 정리·구조도 링크 부활·pf-row 고정 높이 폐기·`emptyCard`·폴링 15/30s·
  `loadSurface(sections)` seam(VIEW_SECTIONS 비활성 — C2 가 nav 와 함께 활성). 잔여 = 상태줄 375px 가로 잘림(C2)·부팅 splash 연출 유지·단축키 9/0/- 무동작.
- [x] **lead 후속(f6bde993)** — KR 보유 관리 축 2종(`atr_at_entry`·`structure_lo`) 표면 화이트리스트 통과 → 자동매매 reader 실값(러너 재기동 후 반영).
- [x] **W13-C2 완료(4374c8e3)** — 자동매매 8블록(`/api/auto` 단일 소스·`block_order` SSOT·빈 블록 사유 유지)·`us` 화면 폐기→브리핑/포트폴리오 US 탭
  흡수(`renderUs`·`usAutoBody`·`obsCard` 삭제, `NAV_REDIRECT` 만 생존)·시장 후보 서브탭(후보/관심/검색식·태그 — 시장 칩 폐기)·섹션 폴링 활성
  (`VIEW_SECTIONS`·`NOT_REQUESTED` 사유 분리 · 실측 자동매매 14.3MB→413KB·시스템 11.5KB)·상태줄 flex-shrink 수리·`table.cardify` 카드화. lead 후속 =
  하단 탭바 불투명·단축키 숫자 숨김·cardify `min-width:0`(dense 980px 잔존이 원인) — 실브라우저 390px overflow 0·콘솔 에러 0·1440px 정상.
  잔여 = `SCREEN_SECTIONS["auto"]`→`()`·`screener` 키·AAII/put-call 표면 섹션(→ S2/C3)·포트폴리오 US 성과 축 중복(→ C3).
- [x] **W13-C3 완료(6dcdf926)** — 포트폴리오 3탭 그룹 5(목표·성과·CORE·복기 접힘·학습)+드리프트 경고·US 성과 축 중복 제거(`usEntryDenyBlock`·
  `usSleevePerfBlock` → 자동매매 미장 탭 링크, 슬리브 계보는 `autoSleeveRevisionNote` 이식)·종목분석 입구 4장·계좌 시장별 3칸+합산(서버 `by_market` SSOT·
  통화 혼합 합산 거부)·시스템 순서(요청사항→알림→프로세스→소스헬스→접힘, 지도의 요청 카드 이관)·지도 서브탭 3(지식 회로·학습·자료실 — `renderLearn` 신설)·
  심리 카드 `market_sentiment` 소비(값/결측/섹션 부재 3경로)·운영 명령·경로·enum 라벨 사용자 문장화(grep 가드)·`SCREEN_SECTIONS` auto→()·us 제거·screener 추가·
  계약 대조 분모를 `_SURFACE_SECTION_KEYS` 로(어느 화면도 안 읽는 섹션이 분모에서 빠지던 구멍 — 뮤테이션으로 적발). lead 후속 = 폰 KPI 스트립 2열 격자
  (NAV "19,9…" 말줄임 실측 → 해소·델타 줄바꿈). 실브라우저 390px: 7화면 overflow 0·콘솔 에러 0 · 1440px 계좌 정상. 잔여(정직) = 방향 등급 카드가
  포트폴리오 학습 그룹과 지도>학습 양쪽(같은 로더라 값 불일치 불가·표시 중복) · 계좌 UNKNOWN 버킷 실계좌 발생 여부 미확인(토스 보유 0) · 종목분석 입구 매 폴링
  재렌더(깜빡임은 실사용 관찰) · `SCREEN_SECTIONS["auto"]=()` 실가동 확인은 재기동 후.
- [x] **W13-S2 완료(c196399d)** — 표면 섹션 `market_sentiment.v1`(AAII 주간 + SPY put/call 만기별 — 생산자 실존·소비자 0 이던 §3-O 갭) surface_export/
  reader/briefing 투영 배선 · health 어휘 DEGRADED→PARTIAL·MISSING→UNSUPPORTED(없으면 LIVE 로 낙하하던 거짓 정상) · lead 후속 = AAII 신선도 임계를
  생산자 `FACTS_STALE_AFTER_DAYS`(8일) 단일 소유로(코더가 둔 10일 사본 제거 — 사실 시트/화면 판정 이원화 방지). 실물 = put/call LIVE(9/4 세션 1.21·33만기)·
  AAII 파일 부재(첫 슬롯 = KST 목) → 섹션 DEGRADED 정직. 계약 주의(C3) = 하위 블록은 null 아닌 객체(`status`로 분기)·`regime` 항상 null(라벨 임계 미측정).
- [x] **DK-19 owner 결정 항목 → lead 결정(owner 2026-09-06 15:1x "전부승인 너 판단하에 미친듯한 수익을 뽑는 방향으로")** — ①KR 지표 캘린더(mods.go.kr) ON 유지: 개인 비배포 데스크·출처표시 유지(KOGL 유형은 재배포 시에만 재확인) ②BEA GDP/PCE 이벤트 게이트 ON 유지(유일한 거래 동작 변경 — 발표 직후 슬리피지 회피가 표본 손실보다 크다는 판정, 효과는 `entry_deny` stage 로 측정) ③SPDR/AAII ON 유지(개인 조회·봇 벽 우회 0) ④US 섹터 SSOT = NASDAQ 유지·SPDR 은 교차검증 열(불일치 23.3% 는 분류 체계 차이 — 등급 정산에는 NASDAQ 한 잣대) ⑤Yahoo/BEA robots: 읽기 전용·저빈도 캐시 현행 유지 ⑥CORE 자본 정책: 3-슬리브 배분(단타 15·스윙 30·장투 35·현금 20) 현행 유지, US CORE 는 월 1회 등가중 counterfactual 장부 그대로(실자본 편입은 Phase 게이트) ⑦discord 표면 상시 가동 유지(무키) ⑧루트 구 `shared/` kill_switch 잔재 = **실물 부재 확인(디렉터리 없음) → 항목 소멸**, `trade/risk/kill_switch.py` docstring 의 옛 경로만 정정 ⑨W13 기본값(하단 탭바 5칸·`us` 화면 폐기·"지식 회로") 유지. 실물 대조로 닫은 낡은 등재: SH-4.3-plan-sizing(계획 사이징 미배선)은 `trade/infra/scan_orchestration.py:1328` 에서 `plan_sizing.risk_budget_krw` 를 넘기고 있어 배선 완료 상태.
- [x] **DK-19 수익 지렛대 4팀 완료(2026-09-06 23:3x → 09-07 01:0x KST)** — **L1 17928f28** SH-2.7 유동성 하한 월별 재교정(20세션 공식 거래대금 횡단면 분위, anchor 0.6513 = 2026-01 코호트에서 50억이 놓이던 분위 중앙값 · 클램프 [10억,50억] 넓히기만 · 원장 `data/state` kr_liquidity_floor · 소비자 3곳 동일값 계약 · 실측 8월 50억→28.1억 = 통과 381→465 +22%, 1~5월 구 동작 동일) + 참여율 상한(휴면 `compute_liquidity_cap` 프로덕션 배선 1% ADV, ADV 결손 = NaN 스탬프·clip 미적용, 1주 미만 = 무진입) — safety-auditor 감사 진행 · **L2 05969ff5** identity 드리프트 근본(researcher 확정: candidate_id 매 스캔 재발급 + 분석 종목당 1파일 덮어쓰기 = 정상적 시간 공존인데 health 규칙이 시나리오 링크에서만 error — 후보 링크엔 이미 warning) → 시간 공존 warning 이식·종결∧만료 행은 `expired_lineage` 분류 → 실원장 두 구획 BROKEN→LIVE(47/6/53→0). 잔여 = R3(pin 분석의 소비자 계약 사본 동결 `pinned_analysis` — diff 제안 보유, 스키마 변경이라 별 슬라이스)·warnings 94건 데스크 미노출 · **L3 de97a25c** 실가동 세션 자동 감사(KR 9·US 6 항목 커널 → 워커 EOD 슬롯 15:40 KST/16:10 ET → `/api/live_session_audit` → 시스템 화면 ③ 카드; 임계 3종 UNMEASURED prior) · **L4 41c79268** 이벤트 창 태그(커널 14종·DAY_LEVEL 구획·진입 스탬프 would_block 기록만, 행동 변화 0 락; MSCI 발효일 RULE_PRIOR·창 폭 UNMEASURED; US 대칭 미배선·측정 소비자[창 안/밖 net R] 미배선). 실브라우저 미확인(L3 카드·L1 atlas 행) = 재기동 후 lead. 발견 = 루트 구 shared 디렉터리의 kill_switch 사본이 **테스트 실행이 만드는 누출**(L1 전수 실행 후 재생성 확인 → 삭제; CWD 상대 기본 경로 생산자 미특정 = 잔여).
- [ ] **L1 safety 감사(opus, 17928f28)** — EXIT/보호/rescue 경로 무접촉·ADV 결손 예외 0·손상 원장 fail-closed·`participation_cap_below_one_share` 현 코호트 도달 불가(최저 ADV 7.38억 → 738만원 주가 필요) = 기각 4건. **accepted S2 3건**: ①사다리(눌림/리테스트 `INTRADAY_PULLBACK_RETEST`·`SWING_PULLBACK_BUY`) 경로가 참여율 clip 우회(order `_build_ladder_for_candidate` 조기 return·shadow consider_plan_entry/consider_breakout_retest_plan 인자 부재; 2천만 기준 clip 대상 18/440 종목) → **개장 전 수리 코더(L1-fix) 진행** ②**X-1 발화 확인 게이트 `turnover_min` 도 50억→28.07억(−44%)으로 같이 완화됨**(설계 의도 = 두 게이트 한 잣대; 커밋 메시지에 누락돼 여기 명시 — 장중 누적 거래대금 하한이 낮아진 만큼 저유동 단일체결 튐 방어가 얇아짐, 효과는 세션 감사 `entry_deny_stage_mix` 로 관찰) ③**롤백 노트: `41c79268`(L4)은 `17928f28`(L1)의 심볼(`average_daily_turnover_krw`·`load_kr_liquidity_floor`)을 최상위 import 하므로 `git revert 17928f28` 단독은 러너 부팅 불가** — 코드 되돌리기는 두 커밋을 함께, 운영 롤백은 env `KR_LIQUIDITY_FLOOR_MODE=fixed` 로만. S3(표본 축적 후): clip 사실(`participation_pct`·`capped_by`)이 로그에만 남고 저널/deny 원장 미영속 · shadow 무진입 사유 `not_sizable` 고정(L1-fix 에 포함) · `capped_by` 덮어쓰기(L1-fix 포함) · 부팅 1회 `load_entry_confirm_params` vs 매 스캔 재교정 = 월 바뀐 첫 세션 두 잣대 공존(보수 방향) · 정책 계보 해시에 적용 하한 미편입(다른 잣대 표본이 한 코호트에 섞임) · `entry_confirm.py:108` "100억 = 2배" 낡은 주석·`retest_bypass_turnover_krw` 배수 관계 · 재교정 60파일 재판독 + 최근 세션 공식 거래대금 결손 시 매 스캔 반복(프리마켓 지연 요인) · ADV 분모 수정주가×원시 거래량 조정기준 혼재(KIS 거래량 조정 여부 미확인) · `orb_min_turnover_krw` 50억 4번째 잣대(데스크 방법론 두 값 병기).
- [x] **lead 결정(owner "남은 위험 전부 해결" 2026-09-07 02:1x)**: ①참여율/유동성 클램프 비대칭(뜨거운 장에서 50억보다 엄해지지 않음) = **유지** — 표본 수집 국면에서 기회 축소는 손실이고 상한 50억 자체가 구 동작이라 회귀 0(대칭은 실측 후 재판정) ②`ENTERED` 종결 행도 `expired_lineage` 분류 = **유지** — 포지션 계보는 `position_refs`·`originating_scenario_*` 가 따로 소유해 손실 0 ③MSCI 발효일 = 규칙이 아니라 **MSCI 공표 표**로 교체(5132a6da — 실물 대조: 2025-08 리뷰 8/26·2026-11 리뷰 12/01 이라 '마지막 영업일' 규칙은 틀렸음) ④`broker_report_intake` PDF 업로드 tmp→replace 에 fsync 추가. 나머지 잔여는 C-A(유동성/참여율 6건)·C-B(US 북 리플레이·LOST_TO_CRASH·ATR 거절 원장·이벤트 창 US)·C-C(데스크 warning 노출·등급 카드 한 자리·재렌더·UNKNOWN 행)·C-D(이벤트 창 측정·pinned_analysis·shared/ 누출·로그 회전·텔레그램 sink)·C-E(W2-8 토큰 축 83/427) 5팀 병렬 진행.
- [x] **잔여 위험 종결 5팀 + safety 2차(2026-09-07 02:2x~03:3x KST)** — **C-A 69d9fa7b**(발화 하한 stat 캐시 재판독·ADV 공식 거래대금 우선 basis 스탬프·참여율 스탬프 저널/deny 영속+감사 항목·정책 계보에 적용 하한 편입·bypass=하한×2·방법론 잣대 라벨) · **C-B bedfe6db**(US 북 저널 리플레이 `replay_journal`+도구, 비교 팔 RPRX 는 계획 좌표 저널 부재로 재구성 거부→LOST_TO_CRASH 분류·근본 = ENTRY_SNAPSHOT 에 plan_target/time_stop 영속·체결 게이트 거절 durable 원장 stage FILL_GATE·이벤트 창 US 대칭·소비자 2곳 수리) · **C-C aa95a566**(계보 warning 94/expired 53 노출·방향 등급 카드 한 자리·폴링 digest 가드 21곳·참여율 문장·계좌 미상 N건) · **C-D 49f1dae4**(이벤트 창 코호트 비교기+워커 슬롯+API·pinned_analysis v2 동결·루트 디렉터리 오염 트립와이어[shared/ 생산자는 감사 훅 전수 0 = 현 트리 미재현]·워커 로그 회전[3.99GB→.log.1 실측]·owner 요청 텔레그램 sink) · **C-E 4b04ae74**(무효화 토큰 축 셋업 1소유, 83/427→0, 진입 veto byte-identical). safety 2차(4b04ae74·69d9fa7b·bedfe6db) = **개장 전 차단 없음**; accepted S2 3건 → **3490c5cf** 로 종결(bypass 문턱 50억 바닥·일봉 파일 negative cache·--apply 백업+러너 생존 거부) + S3-A 로그·S3-D 명시 lost_trade_ids. 전수 게이트(49f1dae4): a–k 1건 red(정산 데몬 슬롯 등록부, 4af1af04 종결)·l–z+integration exit 0. 6차 재기동 03:31 러너 31904·대시보드 41004·워커 41348. **C-D 자진 신고 사고**: ①테스트가 실 텔레그램 자격증명으로 notifier 를 조립해 신규 요청 문구(MDC 재수집·AAII 약관)가 owner 텔레그램에 최대 4건 발송됐을 가능성(배달 미확인) → 조립을 main 소유로 이관해 구조적 차단 ②`git stash` 30초 후 pop 복구(유실 0 대조). **잔여(등재·개장 후)**: S3-B 정책 계보 지문이 부팅 1회 평가 vs 장중 하한 변경(코호트 오염 잔존 → 원장 변경 시 계보 재해소 또는 entry_meta.liquidity 에 적용 하한 스탬프) · S3-C `KR_LIQUIDITY_FLOOR_MODE=fixed` 에서 틱 재판독이 원장을 읽는 경로(현재 미도달) · S3-A typed verdict 승격 · match-set 인테이크 파일 동결 어휘 승계(417/427 pre-W2-4 — W2-6 지문 트레이드오프, safety 동반) · US perf reader 팔 파티션 글롭 실원장 대조 · 이벤트 창 코호트 데스크 카드(C-D diff 제안) · KR 보유/why-not 행의 참여율 표시(저널 ENTRY_SNAPSHOT↔표면 조인 필요) · `data/observe/stock_analysis_worker.log.1`(3.99GB) 삭제 여부 owner.
- [x] **실사고 2026-09-07 08:26 KST PC 수동 종료(이벤트 1074, 사용자 ddolm) → 18:31 재부팅 — 국장 첫 실가동 세션 통째로 비움(섀도우, 손실 0)** — 재부팅 후 데스크·워커는 올라왔으나 러너는 설계상 미기동 → lead 18:50 재기동(PID 11804, US 22:30 대비). 세션 감사 `KR_2026-09-07.json` 18:50 생성: PASS 5·FAIL 3(runner_liveness 심박 0·breadth 세션 행 없음 = PC 꺼짐 · bar_integrity 결함 76% = EXPECTED_BARS_UNKNOWN 777건 — 장전 06:30 스캔 시점 판정, 온전한 세션에서 재판정)·INSUFFICIENT 2(진입 0). 유동성 하한 실값 = 06:37 원장 28.07억 `quantile_recalibrated`(첫 실물 확인). 07:31 CRITICAL 장전 LLM 계획 10회 연속 실패(gemma4:12b JSONDecodeError 빈 출력 + 출력 계약 불일치) → 코더 재현·수리 진행. **owner 승인("ㄱㄱ") 집행 = 로그온 자동 기동(778d1f66)**: `stock_desk.py --boot` = 데스크 보장 + 러너는 마지막 토글 ON(`entry_pause.json` active=False)일 때만(부재·OFF·손상 = 미기동) · 등록 = 사용자 Startup 폴더 `STOCKBOT Desk Boot.lnk`(schtasks ONLOGON 은 권한 거부) · 절전 타임아웃은 AC/DC 이미 0 확인. 실 dry-run: 토글 ON 상태에서 러너 이미 가동 → 재spawn 0·pause 보존. 잔여 = 항상 켜진 호스트(미니PC/클라우드) 이전 검토(owner) · 3.99GB 구 워커 로그는 owner 승인으로 삭제 완료.
- [x] **장전 LLM 계획 10회 연속 실패 근본 수리(19412d22)** — 실재현: gemma4:12b 사고(thinking) 9,256자가 num_predict 3000 을 전부 소진 → 본문 빈 문자열(done_reason=length) = 로그 문구 완전 일치. 9/5 에 형제 7곳이 받은 `think:False` 가 스키마 JSON 호출 3곳(desk_trader_advisor·strategy_extraction·thesis_draft)에 누락(누락 유도 = local_llm 낡은 주석 "호출부 수정 불필요") → 3곳 수리 + 판독 SSOT(빈 본문 사유 명명·조용한 폴백 0) + 거짓 "출력 계약 불일치" 이중 기재 제거 + 클래스 가드 테스트. 실모델 E2E: think:False → stop·validate PASS·7시나리오 배치 1,602/3,000 tok. 오늘 세션 LLM 판단 0건(결정론 baseline 은 정상 발행). 러너 20:23 재기동(PID 34048)으로 적용. 잔여 = 시나리오 12건 날의 예약 근접(이제 사유가 원문으로 남으므로 실물 후 판단) · `premarket_plan_recovered` 첫 발화 확인(화 06:30).
- [x] **장전 LLM 계획 2차 실패(09-08 07:02~07:50 KST 10회, `ShadowApprovalError: scenario_revision is required`) 근본 수리(77f6e39c)** — 어제 빈 출력 결함이 가리던 잠재 결합: advisor 가 사실 시트·선택 행 투영에서 `scenario_revision` 을 떨어뜨려 승인 매니페스트 10필드 pin 이 항상 거부(= LLM 계획이 승인까지 닿은 적 0). 트리거 행 = 장중 rescue 재산출 시나리오(190510, coord_source intraday_rescue, revision·match_set 없음). 수리 = revision 통과 + identity 없는 행은 LLM 에 미제시 + 승인은 그 행만 `identity_skipped`(사유 동봉)로 빼고 계획 유지 + 드리프트 가드. 러너 08:08 재기동(PID 45332). 확인 = `premarket_plan_recovered` 발화·`premarket_trader_plan.json` model≠None.
- [x] **LLM 계획 3차·4차 실패 근본(09-08 09:37·12:39 KST)** — 3차 `PromptBudgetExceeded`(19,073tok>22,528): 배치 편성이 바이트(≤48,000)로 재고 게이트는 토큰으로 재서 같은 배치가 창을 걸침(초과 55tok, 사다리 미발동) → 편성 수락 = 요청 토큰 단일 계량·사다리 실효·과대 행 스킵·배치 상한 4→32·시간 예산 2,400s·READY 우선 정렬(6560ec01, 실모델 E2E 169지원 19배치 143심사) + 승인 매니페스트 행 단위 드리프트 스킵(장중 큐 churn 4분 13→9건 INVALIDATED) · 4차 `12/32 배치 출력 계약 불일치` 가 pass 전체 폐기 → 실패 배치만 사유(위반 필드 명명)와 함께 미판단, 부분 결과 캐시 0(52a132f2). 러너 13:03 재기동(PID 39780). 잔여 = 데스크 조언 버튼 동기 호출 최대 40분 블로킹(`dashboard/app.py:1382` — 비동기화 또는 짧은 pass 예산) · 시간 예산이 스캔 슬롯 경계 미인지(08:00 pass 가 09:06 스캔과 겹침 가능) · 장중 pass 는 READY 우선 정렬로 churn 노출 ↑(승인 행 스킵으로 흡수) · `tail -f` 모니터가 Windows 에서 이벤트를 놓침(폴링 루프로 대체).
- [x] **observe 루프 crash-loop 실사고(09-08 21:5x KST, `ValueError unsupported scenario setup 388210:SWING_BREAKOUT` 반복 재시작·supervisor backoff)** — 발원지 = 장중 rescue(`intraday_rescue`)가 match-set 이 REJECTED 한 셋업(388210 SWING_BREAKOUT)의 시나리오를 22:08 재적재 → observe 루프 `_dry_run_entry` 의 projection 불가 raise(09-02 bcff2d1d 기원)가 후보 1건으로 루프 전체를 죽임. 수리 a6f51a35 = rescue 적격에서 REJECTED 셋업 제외(`_match_set_rejects`, outcome 부재는 유지) + `UnsupportedScenarioSetup`(ValueError 하위, scenario_matcher 소유)만 골라 observe/order 루프 후보 단위 skip(심볼당 1회 WARNING) + 데스크 SECTION_BROKEN 755건(장중 재스캔 bar_revision 드리프트) → `SCENARIO_FROM_EARLIER_BARS` warning. 회귀 락 7616a568. 러너 22:18 재기동(PID 17812, US 22:30 직전). 잔여 = 큐에 남은 388210 rescue 레코드는 만료(5일)까지 skip 로그 1회 · rescue 가 REJECTED 셋업을 재적재한 것이 09-02 이후 처음인지(이전엔 왜 안 터졌는지) 미확인 — 내일 세션 감사 `entry_deny_stage_mix`·`candidate_setup_unsupported_skip` 건수로 관찰.
- [x] **장전 LLM 계획 3차 실패(09-08 09:37 KST `PromptBudgetExceeded` — 4배치 중 3배치 사망) 근본 수리** — **근본 = 편성과 게이트가 서로 다른 수량을 봤다**: 배치 편성은 사실 시트 **바이트**(≤48,000)로 맞추고 발사 직전 `plan_prompt_budget` 은 **토큰**(≤22,528)으로 판정했다. 한글 3B/token vs ASCII 4char/token 이라 두 수량의 비가 내용 혼합비에 따라 흔들려, 같은 48,000B 배치가 22,484~22,641 토큰으로 창(22,528)을 **걸쳤다** — 실측 재현(09:40 스냅샷) 4배치 중 3배치 초과·1배치 통과(74s 정상 응답). 배치 크기·시나리오 수가 아니라 **판정 수량의 분리**가 원인이라 사다리는 한 번도 발동하지 않았다(편성은 자기가 맞췄다고 믿었다). **수리** = ①편성 수락 조건을 게이트와 같은 수량으로 통일(`llm_prompt_budget.prompt_required_tokens` 단일 정의 · `desk_trader_advisor.build_llm_request`/`request_context_tokens`/`_sheet_fits`) — 편성이 통과시킨 배치가 호출에서 죽는 경로가 구조적으로 소멸 ②배치 천장 4→32(안전 천장) + **pass 시간 예산 40분**(`DESK_TRADER_PASS_BUDGET_SEC`, 실측 배치당 74~242s) — 구 4배치는 지원 145 중 28 만 심사하고 117 을 미판단으로 버렸다 ③심사 순서를 결정론 우선순위로 고정(READY → 스캔 랭크 → 심볼 → scenario_id) ④최대 압축에서도 창을 넘는 행은 **그 행만** 사유와 함께 미판단(구 계약은 raise → 계획 전체 사망: 77f6e39c 와 같은 결합) ⑤조언·pin 이 **한 편성**을 공유(살아 있는 분석 store 때문에 재편성이 배치 경계를 흔들 수 있었다). **실모델 E2E**(gemma4:12b, tmp state_dir): 지원 169 → 24배치 편성 → 19배치·143/169 심사·2,454s, `PromptBudgetExceeded` 0, stance SELECTIVE·selected 139·avoided 4, 시간 예산 초과분 26건은 `LLM_PASS_TIME_BUDGET` 사유로 영수증에 남음. 뮤테이션 3종 red(토큰 조건 제거·사다리 무력화·배치 심볼 필터 제거). **잔여(다른 소유자)** = ⓐ `shadow_approval.py:641` 은 선택 행 1건의 큐 조인 실패로 **매니페스트 전체를 raise** 한다 — 장중 실측에서 10:39 스냅샷의 READY 13건 중 9건이 4분 만에 `INVALIDATED` 되어 큐에서 빠졌고 매니페스트가 통째로 거절됐다(결정론 baseline 은 유지 = `FAILURE_DOMAIN_LLM` fallback). 장전(장 마감 상태)엔 이 churn 이 없지만, pass 가 길어질수록 장중 LLM 팔이 통째로 날아간다 — 77f6e39c 의 `identity_skipped` 와 같은 '행 단위 스킵'으로 내리는 판단이 필요(safety 소관) ⓑ `dashboard/app.py:1382` 데스크 조언 버튼은 동기 호출이라 이제 최대 40분 블로킹(데스크 코더 소관 — 짧은 `pass_budget_sec` 주입 또는 비동기화) ⓒ 시간 예산은 스캔 슬롯 경계를 모른다(08:00 슬롯 pass 가 09:06 스캔과 겹칠 수 있음) — 슬롯 인지 예산은 러너 소관.
- [x] **실사고 2026-09-06 20:28:03 KST 정전성 재부팅(researcher L2 가 발견, lead 실측 확인 23:46)** — stockbot 프로세스 5종 전멸(대시보드·워커·러너·discord·토스 폴러) + 20:27:39~46 에 쓰인 JSON 8개가 전량 0x00: surface 스냅샷 2(22MB)·`heartbeat_observe`·`quote_poll`·`owner_requests`·**US shadow book 3(main+비교 팔 2)**. 근본 = `write_json` 이 temp fsync 없이 rename(메타데이터만 커밋) → **20503f85 수리**(fsync→replace 순서 락 테스트). 조치 = US book 3개를 빈 v2 북으로 복원(main 은 크래시 직전 open=0·pending=0·$0 라 손실 0 — 복원 파일 147B 가 손상 전과 동일 크기로 대조됨; 비교 팔 2개는 **RPRX 잔여 레그(TP1 후) OPEN 이 유실** = trade_id 275da7396e70/f90004b154f8, 저널에 TRADE_CLOSED 가 영구 부재) → 손상 바이트는 `*.nul-20260906` 로 보존, 사유 영수증 `data/us/state/us_shadow_book.incident-20260906.json`. 나머지 5개는 생산자 재기동으로 자가 복구. 잔여(등재) = ①비교 팔 성과 판독기가 위 2건을 LOST_TO_CRASH 로 분류(현재는 영구 미종결로 보일 것) ②US shadow book 저널 리플레이 재구성 도구 부재 ③`broker_report_intake.py:1076` 등 write_json 밖 tmp→replace 사이트 fsync 대조 ④3.8GB `stock_analysis_worker.log` 회전 부재.
- [x] **W13-S1 완료(f7fcec9b)** — surface `?sections=`(auto 13.7MB→408KB·system 11KB)·`/screens` 계약·ops 5초 캐시(0.9s→3ms)·`/api/auto`
  8블록(KR/US 동일 순서·blank_reason 강제·US 왜 못 샀나 reader 신설)·계좌 `by_market`. 잔여 = KR 보유 관리 축 3종(`daily_atr`·`trail_source`·
  `breakeven_armed`)이 표면 화이트리스트(`surface_export._shadow_position_view`) 결손 → `unsupported_axes` 정직 표기(생산자 수정 = lead).
- [x] **W12-A 완료(직전 HEAD)** — owner 요청 채널(`trade/infra/owner_requests.py` → 워커 슬롯 3생산자 → `/api/owner_requests` → 헤더 배지·지도 탭
  요청사항·절차 문장). 첫 실발화 예상 = 월 9/7(공매도 잔고 gap 4세션). 텔레그램 sink 는 seam 만(워커 토큰 스코프 확대 = 보류). 실사고 수리 = 워커
  루프 테스트가 실 `data/` 를 건드리던 누수(`worker_dirs` tmp 주입).
- [x] **W6-h 완료(adaf1fa1)** — owner 결정 "미장 시총 범위 크게" → `usdg.r2` 시총 하한 $300M(스몰캡 이상 전부·거래대금 $10M 유지·UNMEASURED_PRIOR)·동결
  임계 가드·revision 분리 정산. probe: 자격 심볼 −2.5%(거래대금 하한이 이미 마이크로캡을 걷어냄)·S1 IC +0.012→+0.007(둘 다 |t|<2)·판정 FAIL 유지.
  "US 섹터 나스닥 기준?" → **NASDAQ SSOT 유지·SPDR 교차검증 전용** 각인. r2 관측은 워커 재기동 후 다음 ET 슬롯에서 등록(원장 52→103MB).
- [x] **W6-d 완료(직전 HEAD)** — `dashboard/direction_grade_reader.py`(KR/US 공용·판독 SSOT 재사용)·`/api/direction_grade`·성과 화면 카드. 실 payload
  node 렌더: KR UNDETECTABLE 17/24(수치 0) · US FAIL 116/24(IC +0.002 t 0.22 · 월 초과 −0.32% t −1.59 · MDD −43.3%). 봇-off 미러 불필요
  (learning 리포트 직독).
- [x] **W11-B 워커 슬롯(e6f866ba) + KR 지표 캘린더 1회 강제 수집(lead: 36행 CAPTURED — 워커 cadence 24h 라 플래그 반영이 익일이던 것)** ·
  첫 실물: VIX 기간구조 7종 CONTANGO·8-K 색인·SPDR 11펀드·KR 등급 원장 17/24 UNDETECTABLE·US 등급 원장 생성. ⚠️ `--ensure` 가 워커 stale
  판정에서 "PID 49644 identity mismatch — no signal" 로 1회 실패(죽은 PID 를 가리키는 워커 pidfile 잔재 추정) → `--restart` 로 강제 교체.
  근본(pidfile 드리프트) = 잔여 조사 항목.
- [x] **W6-g 워커 슬롯(815cc1f9) + 워커/대시보드 재기동(04:5x KST, diagnosis OK)** — ET 게이트 슬롯·실패 회차 스탬프 없음. **W6-d 착수**(KR/US 공용
  DirectionGradeReader·/api/direction_grade·데스크 카드 — UNDETECTABLE 진행도만·PASS/FAIL 만 수치·확률 숫자 금지·생존편향 배지).
- [x] **W6-g 완료(US 방향 등급 자매)** — 커널 `trade/shared/quant/direction_grade`(KR digest 3회 byte 동일) + `us_trade/learn/measurement/
  us_stock_direction_grade`(`usdg.r1` — KR 축 그대로 옮긴 prior·USD 비용 함수·시총 하한 0·벌크 판독 관측당 2.3s → **W6-h `usdg.r2` 시총 하한 $300M**(adaf1fa1)).
  **10년 116관측 2팔 판정 = FAIL**: rank-IC +0.0020(NW t 0.22)·비용 후 초과 −0.32%p/월(t −1.59)·등급별 수익 평탄(Q1 +1.00 ~ Q5 +1.13%)·규모별
  |t|<1.3·연도별 부호 반전·Q5 MDD −43%. 즉 **KR 에서 본 역행 모멘텀 정렬은 미장에 없다**(생존자 표본에서도 신호 0 — 보수적 방향). 잔여 =
  워커 슬롯(ET 게이트)·두 시장 공용 DirectionGradeReader 데스크 카드(UNDETECTABLE 는 진행도만·PASS/FAIL 만 수치)·미장 시총 임계 owner.
- [x] **W2-8 완료(커밋 직전 HEAD)** — 무효화 기준선 경로 분열 근본 = 후보 경로가 union `allowed_playbooks` 에서 primary 를 재유도 → 호출부 4곳 전부
  셋업 식별자를 이미 보유 → 재유도 삭제·`setup_playbook` 필수. 런타임 실경로 재현 시 사다리/plan 경로 불일치 **152/427(35.6%)→0**(W2-6 의
  124 는 raw 아이템 기준). 진입 veto 경로는 before/after 동일(진입 결정 변화 0). 9/4 실발화 변화 0(당일 토큰이 구 registry) — 현행 registry
  counterfactual 20건. 잔여 = 토큰 축 primary 소유 83/427(어휘 게이트 변경 → 별도 슬라이스+safety) · `_setup_playbook` vs `record.playbook`
  선택 규칙 잠재 불일치(9/4 무증상).
- [x] **W2-6/7 완료(3c23b5e8)** — 상세는 아래 코더 각인(C1 격자 이탈 450→0·C2 entry2 8→0·커널 byte diff 0·뮤테이션 9/9). 미수리 등재 = 무효화
  기준선 경로 분열 124/427(29%) — 게이트 변경이라 safety 감사 동반 별도 슬라이스.
- [x] **W10-A/B 소비자 배선 묶음 완료(819fd79d·4c107e13, coder 2팀 — 파일 disjoint)**: A = 데스크·표면(breadth 내부지표·US breadth 카드·bar_integrity
  배지·scorecardSkill·CORE 필드·observed_trading_date 라벨·/api/ops watchdog·KR 캘린더 카드·VIX 소축) · B = 워커 슬롯(market_direction_
  forward·bar_integrity census/D+5)·스캔 경로(scan_orchestrator breadth·us_scan/writer market_context·us_scan_runner 원장 주입).
- [x] **W6 방향성 예측 조사 완료(researcher, `C:/tmp/w6_direction/`)** — 현황: 국면/방향 생산자 8종 중 **측정 있는 것 = 스코어카드 1종뿐**
  이고 그마저 기준선 팔 없음(41.3% 적중 = 그 3세션의 시장 상승비율 72/38/36% 대비 스킬 −10.9/+6.1/+0.9%p, 독립 관측 3) ·
  `open_gap_forecast` 는 학습기 부재+야간 피처 영속 0(KR 내생 대안 BSS −0.0017 → honest blank 유지) · `market_context` 7축 중 라이브
  5축 null(confidence 2/7) · LLM 시황 해석은 확률·지평·정산 대상이 없어 캘리브레이션 불가(관습해 기각). **walk-forward(아카이브
  3,354일)**: KOSPI/KOSDAQ 지수 방향 h1/5/21 × 로지스틱/GBM 전부 기저율 대비 BSS ≤ 0(선행 산출은 breadth 내부지표로 KOSDAQ 만 BSS
  ≈+0.01 소엣지, 워밍업 0 채움 결함 있음) → **시장 방향 확률 카드는 v1 배송 제외**. **종목 횡단면 상대방향**(21세션 수익 > 유니버스
  중앙값, 릿지 로지스틱 피처 10, 2016~2026 127개월): 월 rank-IC 0.128·t 8.19·IC>0 75.6%·Q5−Q1 3.34%p gross·NEXT_OPEN 기준이 CLOSE
  보다 우수(룩어헤드 무) = 저장소 동결 계약(`candidate_schema.py:433-438`) 통과 → **W6 배송 단위를 시장 방향에서 종목 상대방향 확률로
  이동**. US 횡단면 15개월 t 0.39 = INSUFFICIENT_HISTORY. 표시 계약 = p·기준선 p₀·brier/skill·독립 관측 n(신호 건수 아님)·5분위
  reliability·금지 표현("오를 것"). 착수 = **W6-a**(스코어카드 기준선 팔·brier·독립 관측) · **W6-e**(breadth 내부지표로 null 축 채움 +
  일 단위 정산 계약) · **quant-reviewer 적대검수**(IC 0.128 의 look-ahead·NW t·섹터/규모 중립·비용·연도별) → 통과 시 **W6-b/c/d**
  (생산자·정산 축 확장·표시). W6-f(US 아카이브 백필)는 W4 종속.
- [~] **W7 CORE 슬리브 US 체결 장부(coder, owner 승인)** — us_core_screen 발굴층 → CORE 편입·체결·정산 장부(KR core_book 대응).
- [~] **W8 잔여 위험 해소(coder)** — PREMARKET 슬롯 expiry 0900·플랜 연속 실패 alert·env 노브(runner.py 이제 free)·US 시트 `_MAX_ROWS`
  (LLM 제거로 moot 여부 확인)·데스크 US 태그/등급·tag_edge 카드(W5 와 조율).

### DK-18 — 정밀 자동매매 완성 캠페인 (owner /goal 2026-09-03 · 지휘관 = lead Fable · 일꾼 opus/sonnet/codex)

owner 발화(원문): *"권고 수리순서대로 가는데 지금 하는김에 진짜 한번 제대로 하면서 개선할거 있나 파악해서
더 보완할거 보완하고 우리가 구축해둔 데이터 소스들 최대한 활용하면서 매매할 수 있도록 … 단타+스윙+장투
이 세가지를 적절하게 섞으면서 가야 … 하락장일때에도 오를 종목은 오르거든 그런 꿀종목들 골라내고 시장분석도
정교하게 하면서 단타,스윙,장투 섞은 포트폴리오 구축하고 구축 계획 브리핑도 보여주면서 보유중인 포지션은
왜 들어갔는지 어떤 시나리오인지 정교하게 풀어내는 그런 진짜 정교,정밀한 자동매매 봇이 되어야해"*

착수 근거 = 2026-09-03 4팀 검수(KRX 근본원인 / KR 체인 / US 체인 / 선별·가시성) + lead 실코드 재검증.
핵심 적발: KR 진입 0 = 3중 차단(개장 전 68% 오발화 ABORT+24h 쿨다운 → evaluation 행 만성 0 → LLM WAIT
단일실패점) · US 진입 품질 계층 부재(즉시/대기/무효 없음·6체결 중 5건 즉시 시장가·장외 $45 스톱아웃이
손실 88%) · KR/US 공통 체결가 진실성 미폐쇄 · KRX = CD007 계정 잠금(러너 재시도가 잠금 자가 연장).

**경계(불변)**: 주문 능력·kill·env·실주문 무접촉(SHADOW_ONLY) · 러너 재기동은 owner 승인 · 새 계획 파일
신설 금지(이 항목이 캠페인 SSOT) · 측정 없는 가중 금지(family_scores 등 신호 가중은 forward 후) ·
안전 불변식(SL 인하 금지·anti-martingale·계획 1회 실행)은 제거·완화 대상 아님.

**검증 게이트(슬라이스 공통)**: 실패 재현 테스트 → 최소 수정 → 영향 pytest+ruff → S1/S3/S5 는
safety-auditor+quant-reviewer(opus) + codex 모델독립 REFUTE → lead 실코드 재검증 → 커밋(슬라이스당 1).
완료 = 러너 재기동(승인) 후 실가동 실측으로만 선언.

- [x] **S0 KRX 진단층·서킷 브레이커** — 서버 `_error_code` 노출·계정상태 backoff 마커·만료 재로그인
  결함 봉쇄(커밋 fix(krx)). **owner 액션** = KRX 잠금 해제·env KRX_PW 갱신(내가 못 하는 이유: 계정·env
  소관). 잔여 = 측정 슬롯 이중 로그인(scan_orchestration:640 fail-soft vs live_providers:107 fail-loud)
  단일화 → S8.
- [x] **S1 체결·청산 가격 진실성(0순위 — 이후 모든 표본의 전제)** — 완료(커밋 2b0fd688 + 교차검수 accepted 6건 후속
  de596daf: 등록 스냅샷 look-ahead·leg2 팬텀 소비·3상태 seen_above·RUNNER 트레일 마크 가드·영수증 분리·fill 모델 v3;
  US 측 F1/F2/stale mark/revision 은 S4 후속 코더 진행) · 실가동 실측은 재기동 승인 후: ①US 장외 관리/청산 게이트 —
  `us_shadow_runner` 가 phase≠REGULAR 에 보유 심볼 관리 변이·스톱 체결을 평가하지 않는다(KR SH-10
  `is_kr_manage_session` 파리티; 실사고 PBA 19:17 ET $45.00 vs 당일 저가 $48.44, -8.95R) ②KR 계획가
  체결 정직화 — `shadow_lifecycle.py:2685` `price<=trigger` 를 계획가로 체결하던 것을 US seen_above 와
  동형(위→아래 관통 touch 만 계획가, marketable 은 관측가)으로 ③KR MFE 계획가 시딩 제거 + 본전 arm
  `armed<price` 가드(`shadow_lifecycle.py:2984`·`position_manager.py:394`·`stop_manager.py`) ④US 무효화
  계획 재등록 차단 — plan_stop 관통 reap 도 consumed 로 각인(`us_shadow_book.py:438` — probe 재현: 재등록
  후 스톱 위 2센트 회복 시 204주 전량·실현 R 1/100). 각 건 실패 재현 테스트 선행.
  **잔여 등재(S1-US 코더 발견 2026-09-03)**: `us_trade/infra/us_order_runner.py:742-749` 실주문 러너의 `_manage_exits`
  는 phase 게이트가 없다(진입만 REGULAR 게이트). 실 러너는 가격을 날조하지 않고 브로커가 거부/큐잉으로 심판하므로
  섀도우와 맹목 파리티는 부적절 — stale 강제청산의 장외 제출 가능성만 별도 판단(order-path = safety-auditor +
  owner 승인 대상, Phase 6 이전 미가동).
  **교차검수(2026-09-03, codex + safety-auditor, S1 커밋 2b0fd688) accepted → 후속 코더 배정**: [codex S1] US stale
  강제청산이 저장된 장외 mark 를 체결가로 씀(run_tick 이 on_quote 전에 force_close_stale) · [codex S1] KR 등록 스냅샷을
  "배치 후 위 프린트"로 인정(look-ahead) · [codex S2] raise-only no-op 영수증 오기록 · [audit F1 S2] US 장외 프린트가
  계획 사망(consumed)·seen_above 를 확정하는 비대칭(KR 은 observe_loop 조기 반환으로 무해) · [audit F4 S2] KR leg2+
  선마킹 후 psr≤0 skip = 갭관통 손실 삭제(live 200주 vs shadow 100주) · [audit F3 S3] 구 book seen_above={} 복원이
  매수자 유리(낙관) → 3상태(UNKNOWN=계획가) · [audit L1 S3] KR RUNNER 구조 트레일 마크 가드 부재(US 는 가드) ·
  [audit L4 S2] fill 모델 revision 미승격 → KR v3·US 확인 · [audit F2 S3] stale anchor 장외 갱신 · [audit F5 S3]
  부모 커밋 daf56403 이 S1-US 테스트 7건으로 일시 red(메시지 각인·히스토리 정정은 owner 판단). 기각 = SL 인하
  경로 0(320케이스 probe)·live 청산 차단 없음. 잔여 관찰 = mark_price fail-loud 의 live 틱 격리 여부 미확인(L3).
- [~] **S2 관측 배선(수리 효과를 볼 눈)** — ① 완료(커밋 90842f29: band_transitions-<date>.jsonl · 28필드 ·
  observe/order 러너+리플레이 sink · retention 등록 · pre-entry reeval 경로도 S3 에서 같은 원장 통합 완료) · ②~⑤ 진행:
  ①KR band ABORT 원장 — 사유(invalidation/price_stop)·마크·
  좌표를 `scenario_queue.advance_band` 전이마다 기록(현재 개별 로그 0 — 104건 몰살이 무성) ②US
  `summary["approval_gaps"]`/`scenario_gaps`(계산 후 소비 0) 러너 stdout+surface 출력 ③비교장부
  (comparison_arms) 손익·포지션을 러너 한 줄 보고와 데스크에 노출(현 `net_total=$0.00` 이 -$900.98 을
  가림) ④`analysis_job_submit_failed` 예외 사유·타입 보존 ⑤`candidate_file_expired` 과거일 노이즈 제거.
- [x] **S3 KR 차단 A 해소(진입 모수)** — 완료. 판정 SSOT = `band_advance.evaluate_setup_phase_guard`
  (archetype × pre-touch/post-touch 분기표) 하나이고 밴드 패스·pre-entry 재판정·리테스트 래치가 전부
  이것을 소비한다(이원화 0). ①상방 트리거 셋업(breakout·reclaim)의 pre-touch 에서 `trigger_level_break_*`
  를 평가 대상에서 제외 — 침묵 드롭이 아니라 `SKIPPED(setup_phase_not_applicable)` 로 사유 표면화 ·
  trigger_ref 해소를 `invalidation.scenario_trigger_ref` 로 이름 있는 함수화(구 침묵 폴백 제거) ·
  `ScenarioRecord.first_touch_at` 신설(영속·write-once)로 국면을 레코드가 소유 ②pre-touch `mark<=stop`
  ABORT 를 상방 트리거 셋업에서만 비적용(눌림은 유지 = 011070 교정 보존) ③쿨다운 앵커를 `_stamp_cooldown`
  한 헬퍼로 통일(band/retest/pre-entry/EXPIRED 4경로)하고 앵커를 `cooldown_anchors` 로 영속 —
  `_fresh_evidence_bypasses_cooldown` 의 style 역산 드리프트(DAY 6h/SWING 24h 혼재 시 최대 18h) 제거
  ④RVOL `RvolBand.UNKNOWN` 신설(None·비유한·<=0 = 측정 불가) → 밴드는 WEAK 가 아니라 UNKNOWN, outcome 은
  FAIL('확인했고 미달')이 아니라 NA('확인 못함')로 **라벨만** 정직화하고 **차단 정책은 불변**(NA 도 PENDING) ·
  표본 적재는 실측만·dedup 은 실제 적재 후에만 소진(개장 전 0 이 그날 유일 표본이 되던 것 = 157중 125개 0 →
  p45=p65=0.0 → 임계 전건 floor 고정의 근본) · 매 발생 `activation_rvol_unavailable` 로그로 정책 재론의 분모 확보.
  **비차단 전환은 실측으로 기각**: 진입은 세션 게이트를 지나는데 정규장 구간 rvol 결손은 11,484중 26건(0.23%)
  이라 얻는 것이 사실상 0인 반면, `observe_scheduler.classify_tier` 가 `activated` 하나로 HOT 을 주어 개장 전
  전 후보가 HOT 이 되고(적응형 폴 예산 붕괴) `test_null_indicator_feed_submits_no_order` 의 structural-0 가
  activation 게이트에서 리스크 사이저로 옮겨간다. 재론 트리거 = 위 로그의 정규장 건수.
  ⑤빈 candidate_type → `rvol_band.UNCLASSIFIED_TYPE` 명시 라벨·ERROR→WARN(분류기의 빈 결과는 정직한
  결과라 `CANDIDATE_TYPES` 스키마 어휘는 불변) ⑥pre-entry ABORT 를 S2 `BandTransitionRecord` 원장에 통합.
  **실데이터 A/B 리플레이**(`KR_PREMARKET_2026-09-03` 173후보→154시나리오, capture_price 마크):
  before 103 ABORT(66.9% — band `trigger_level_break_intraday` 55 + pre-entry `price_below_scenario_stop`
  48, 전건 breakout·전건 pre-touch) → after **0 ABORT**(생존 154: WATCH 77·IN_BAND 71·APPROACH 6, 쿨다운
  각인 103→0). 2패스 재실행에도 캐스케이드 0(IN_BAND 돌파는 first_touch 미각인). 마크 -20% 스트레스는
  32 ABORT(pullback pre-entry 28 · support_break 4)로 **진짜 붕괴는 그대로 발동**.
- [x] **S4 US 수익성 게이트** — 완료(커밋 daf56403 + 후속 897a5a29: 러너 게이트 주입·섹터 캡 2·gaps 수치·provenance 원장·
  체결 시점 실현 cost/R 상한 + codex/safety/quant US 항목 9건[장외 mark stale 청산·장외 판정 비대칭·stale anchor·fill 모델 v3·
  entry_deny 코호트·sleeve_revision]) · 잔여 = us_order_runner gates 미주입(LIVE·보수)·approval revision v4 · 원 기록:
  ①②④⑤ 1차(cost/R 0.35·ATR k 0.5 prior env · 계획 12→7 ·
  quant-reviewer 검수 완료 — 항등식·커널 무회귀(200k 차등 퍼즈 mismatch 0)·look-ahead 없음·§E 무위반 확인,
  accepted = 게이트 판단이 원장·측정·테스트에 미도달(env 미주입·provenance 소실·gaps detail 소실·기본 게이트
  뮤테이션 미검출)·체결 시점 실현 cost/R 무제한(잠재) → 전부 S4 후속 코더에 배정. **미고지 사실 각인**: k=0.5 에서
  21계획 중 20건 단일 leg(사다리 사실상 소멸)·leg1-only 체결 리스크 계획 대비 2.00x(총리스크는 1R 이내)·기본 게이트
  통과 7건 중 6건 여전히 notional cap 바인딩(1R 의 65~93%) — R 배수 성과 측정 시 분모 이질성. 신규 env 4종 =
  `US_SCAN_SWING_TOP_N`(20)·`US_SCAN_EVENT_TOP_N`(5)·`US_SHADOW_MAX_COST_R`(0.35)·`US_SHADOW_MIN_STOP_ATR`(0.5 —
  k=1.0 이면 19계획·k=1.5 면 18/21 RISK_BUDGET 바인딩, owner 결정점). 잔여 = 섹터 캡·러너 gates 주입·gaps.detail·
  scenario_revision v4(S5-③ 후)·`LadderSizing` docstring "normalized" 거짓(tranche_plan.py:307 — lead): ①계획 시점 cost/R 하한(왕복 0.50% 가 1R 을 먹는 계획 거부 — 12건 중
  6건 0.65~1.02) ②섹터/상관 집중 캡(12건 중 9건 단일 팩터) + 1R 예산이 실제 바인딩하도록 notional cap
  과의 우선순위 정리 ③`top_n=25` env 승격 + 스카우트 통과 835 중 적정 폭 실측 ④S02 눌림 시드 기하
  (leg2 < stop 무조건 탈락 43%) 수정 ⑤S01/S04 미발화(전 이력 0) 원인 = U7-a 분봉 생산자 실측.
- [x] **S5 승인 배선(진입 권한)** — 전 항목 완료 · ①② 완료(커밋 f72ad0c9: exact SSOT `check_analysis_candidate_consistency`
  [bar_revision 일치·as-of 순서·같은 거래일, health 는 기록만] · 3중 LIVE 게이트 전부 통일 · supply_snapshot 타입화로
  제출 전건 실패 131→0 · 멱등 재제출 · retryable 정직화 · 사유 샘플 보존 · 만료 파일 1회 계상. probe: exact 0→21,
  nominations_created 0→19). **잔여 확인(lead 2026-09-03)**: 평가행은 REQUESTED 로 생성되고
  `apply_scenario_queue_transitions`(observe_loop:3892 배선 확인)가 큐 APPROACH/IN_BAND/RETEST_ARMED→WATCHING·
  TRIGGERED→READY 로 올린다 — 즉 개장 전 매니페스트는 전건 REQUESTED 라 `EVALUATION_STATE_INELIGIBLE`(설계상
  정상), 장중 밴드 접근 후 재발행에서 적격이 된다. S3 의 pre-entry 오발화 해소 없이는 접근 전에 ABORTED→
  INVALIDATED 로 소멸하므로 S3 와 결합 실측 필요. US 동형 게이트 `us_shadow_approval.py:138 health!=LIVE` 는
  S6-① 에 편입. ③④ 완료(lead 정책 결정·커밋 — baseline 독립 발행·LLM=가산·arm 항등 붕괴 정직·US deactivate 사유 원문).
  **⑤ 완료(커밋 b3f7200b)**: 큐↔평가행 join 근본 수리 — 모수 SSOT=시나리오 큐·WATCH→WATCHING·join 1함수·장중 재발행 + safety
  감사 KR 8건(claim 승계·failure_domain·baseline 항등·settings 노브 상계·max 만료·evicted·심볼 유일). probe: join 100%·eligible
  7~9·fallback picks 5. **⑥ 완료(커밋 eac62aea)**: US 계보 날조 제거·무결성=fail-closed·baseline 오류 각인·fallback 워치리스트
  자동등록 중단.
  **검수 상태(정직)**: S5-③ 커밋 da8ccc57 은 `self-reviewed, no cross-model` — codex 사용량 한도(9/7 재개)·grok headless 는 도구
  미실행으로 검수 불가(memory 각인). 대체 = 맥락 독립 opus safety-auditor **완료**: 기각 = fallback 의 kill/pause/이벤트 hold 우회 없음
  (observe_loop:2055 gate_allowed 선행·us_shadow_runner:500 new_entries_allowed 안)·주문 경로 매니페스트 미참조(구조적 SHADOW_ONLY)·
  상태∉WATCHING|READY 선택 없음·즉시만료 무해. accepted 15건 배정 → S5-⑤(KR: deactivate manifest_id 회전이 30초 재시도마다
  COMMITTED claim 소실[S2·1회 승인 불변식]·원장 준비 실패에도 active 발행[S2·실패 클래스 분리]·fallback⊂baseline 이중 계상[S2]·
  env 노브 os.getenv 도달 불가+상한 없음[S3]·expires min·evicted 미반영·심볼 중복·낡은 주석) / S5-⑥(US: 오류 문자열 해시를
  fact_fingerprint 로 날조[S2]·무결성 실패까지 fallback[S2 정책: 무결성=fail-closed·전송/예산=fallback]·baseline 발행 오류 삼킴·
  fallback 픽 LLM actor 워치리스트 자동 등록[S3]) / S4후속(US 러너 active_by_book·entry_deny LLM_SELECTED 하드코딩). E2E 락
  test_observe_shadow_wiring 은 da8ccc57 시점 red(워킹트리 수리분 = S3 커밋에 동반). **S8 a/b quant-reviewer 완료**(200 passed·
  probe 7종·실아카이브 대조): 기각 = 캘린더 "모름→휴장" 승격 없음·시총 as-of 정합(72% 0.1% 이내)·evidence 계약 위반 없음·부분
  스윕 캐시 잔존 없음. accepted → **S8-e(purge 후 착수)**: [S1] KIS `FID_ORG_ADJ_PRC="0"` 은 repo SSOT(kis_daily_records.py:129)가
  "수정주가"로 확정 — S8-a 가 "미확인"으로 재-미확인화했고 그 수정주가 행을 "미수정" 계약 per-date 캐시에 provenance 없이 씀
  (두 writer 혼재 → 배당락·소규모 권리락이 조용히 틀린 수익률로 RS 채널 진입) → 스윕은 원주가("1")로 + 캐시 envelope 에 source/
  coverage/membership_as_of(v2) · [S2] 라이브 러너에 `configure_daily_source` 미배선 → breadth·market_context 매 스캔 유실(purge
  코더 편입) · [S2] `history()` 호출마다 date-map 재구축+전 날짜 write-through 1.7s(종목 300 = 170~500s·파일락 수만 회) →
  스윕 1회로 한정 · [S2] 이미 봉인된 빈 캐시(실세션이면) 탐지·복구 경로 0 · [S2] write-through 실패 종목 목록 미영속+모집단
  비대칭(REIT 46·신형우선주 79 가 스윕 선점 시 영구 소멸) · [S2] 잔차 모멘텀 지수 spine 이 아카이브 끝(9/1)인데 as_of 는
  latest_completed(9/2) 로 보고 → spine 끝 날짜 각인·스테일 게이트 · [S2] breadth provenance NON_TRADING_DAY 도달 불가·소비자 0 ·
  [S2] `_probe_daily_provider` fail-loud × `_with_retry` 3 × 러너 3 = 스윕 최대 9회 증폭(~24,500콜) → 스윕 실패 시 재시도 억제 ·
  [S2] turnover=close×volume 상향 편향(중앙 +0.29%·임계 flip 5~8건·공식 ACC_TRDVAL/MKTCAP 을 5필드 캐시가 폐기) → 캐시 v2 에
  공식값 보존 · S3 문서 드리프트 다수(live_providers 405/651·verdict_runner·archive_bar_source·worker 1985). **→ S8-e 완료(커밋
  921c9039·a76bab59, 코더 opus + lead 재검증)**: 스윕 원주가(`_ADJ_RAW="1"`)/history 수정주가(별도 저장소) 계약 분리 ·
  캐시 envelope v2(source·price_basis·coverage·membership_as_of·failed_symbols·official ACC_TRDVAL/MKTCAP·v1 은 UNKNOWN 판독) ·
  확정 basis 2종 혼재 → series omit + `market_ohlcv_cache_basis_mixed` · history() 재구축·write-through 제거(무네트워크 벤치
  2.2287s→0.0008s/호출, 트레이드오프 = 종목당 KIS +1 콜 계산치) · 근거 없는 빈 캐시 재fetch + 빈 응답 파일 미생성 · 선점
  우선순위 Open API > 아카이브 > KIS 스윕(덮기 금지·결손 보충만) · 스윕 프로세스 내 실패 마커 + 실패 비율 systemic(20/0.5) +
  러너 probe 쿨다운 300s(억제도 실패로 재-raise) · 공식 turnover 소비(`krx_universe` 1차·`turnover_source` 각인) · spine 지연
  1세션 초과 STALE+`FACTOR_INDEX_SPINE_STALE` · breadth `_seal()` 전 경로 계보 + `source_evidence()` + **후보 파일 배선(lead
  1줄 + 회귀 락 `test_breadth_provider_evidence_lands_in_scan_run_evidence`)** · 아카이브 `asof`=커버리지 끝 · 낡은 주석 4곳.
  실데이터 read-only probe: 캐시 639파일 전부 v1(UNKNOWN 정직) · 빈 파일 214 중 XKRX 세션일 20260603·20260717(감사 지목 일치),
  tmp 복제 마이그레이션 212 봉인(주말 182·휴장 30)·2 재판정. 잔여(정직): 기존 v1 파일 basis 소급 불가(UNKNOWN 유지) ·
  공식 MKTCAP 축 교체는 측정 후 별도 · systemic ratio·min_attempts·spine lag·cooldown = UNMEASURED_PRIOR · 실 KIS/Open API
  호출 미실측(러너 승인 대기). S2-2("trade/ 안
  authenticate_krx 잔존")는 a07e0c8d 시점 사실이나 HEAD 에선 S8-c 로 0건(lead grep 재확인): ①KR evaluation `bar_revision 일치 ∧ price_bars=LIVE(300s)` 동시
  요구 모순 해소(`prepare_shadow_evaluations.py:155` — 후보 pin 봉 기준 as-of 정합으로 재정의) ②재시도
  루프 `retryable==0` 완료 오판(`runner.py:1129`) + 멱등 job 재제출 예외(`analyze_symbol_jobs.py:337`)
  ③**owner 정책 결정 필요**: LLM stance≠SELECTIVE → 진입 0 / US LLM 실패 → 결정론 baseline 까지 0.
  권고 = 결정론 baseline 을 LLM 과 독립 발행(대조군 관측 보장) + LLM 은 선택 가산(권한 아님)으로 재정의
  — 진입 권한 설계라 owner 승인 후 착수. ④US 비교 arm 2개 항등(n=1) 정직 표기.
- [x] **S6 진입 3분기 US 이식 + 화면 배선** — ① 완료(커밋 c39dc950: us_entry_band 이식·KR 격자 파리티 802·시드별 무효화·
  wait_better·사다리 불변식[JNJ 근본]·us_band_transitions 원장) · ③ 은 S4 후속 realized_cost_r 로 대체 · ② 완료(커밋 888e6f21: 칩 필터 4줄·태그 전량·KR 단타/스윙 점수·
  퍼널 플레이북/사유 행 · surface 2필드 투영 · 재export+재기동 후 점수 반영) · ①③ 진행: ①US 에 KR `trigger_intent`(immediate/watch/queue)·
  `wait_better`·conviction 소비를 이식(현재 resting limit 2개가 전부 · JNJ 1·2차 동일 틱 동일가 체결)
  ②화면 3건 — 스캔 종류별 그룹/필터(`desk.html:6376 wlFilterChips` 패턴·`intake_by_playbook` 이미
  surface 도달)·`scan_strategies` 전량 태그·KR `candidate_types`/단타·스윙 점수 컬럼(US 표 선례,
  `surface_export.py:1843` 화이트리스트 3필드 추가) ③US-14 `risk_definition_mismatch` ERROR 상시화 정리.
- [~] **S10 실가동 실측 환류(2026-09-05 새벽 — 9/4 세션 원장 read-only 실측 → 결함 클래스 4건, 코더 3팀 + 분석 1팀)** —
  러너는 9/3 22:35Z(9/4 07:35 KST) 타 세션 restart_bot 재기동(run_id counterfactual-20260903223605, S3 이후 코드)으로 9/4
  세션을 돌고 **9/4 09:22Z(18:22 KST) 오류·종료 마커 없이 로그 종료**(외부 종료 추정·미확인). 07:07 KST 개장 전 트리거 71건은
  재기동 **전** 옛 코드 산출. 실측 = ①`band_transitions-2026-09-04.jsonl` 1,168행: IN_BAND→TRIGGERED 368 · TRIGGERED→
  ABORTED 314(invalidation 231 = 사실상 전부 `trigger_level_break_intraday`, BREAKOUT_WAIT/SWING 230; 장중 171건 TRIGGERED→
  ABORTED 지연 min 50s·중앙 144s) — **근본 = `mark_in_entry_zone`(stop<mark≤band_worst) 하방 터치 기하가 돌파 셋업에도 적용
  → 레벨 2.6% 아래에서 loose_fill TRIGGERED → 무효화 술어와 정면 모순** + ABORT cooldown 이 scenario_id 단위라 같은 심볼이
  하루 4회 재등재(000430) → **S10-a**(band_advance 기하·쿨다운 심볼 단위) ②`premarket_trader_plan_published` 2회(9/3 22:03Z·
  9/4 07:01Z) 모두 selected 0·shadow_approved 0 — reason_counts `analysis_inexact_bar_revision_mismatch` 137/151·
  `company_analysis_missing` 36/14·`exact_analysis_pending` 173/165·evaluation_jobs 0 → 장중 `shadow_entry_not_approved`
  **3,908회**, 체결 6건(FILL)·청산 2건(BREAKEVEN_STOP_HIT)뿐 → **S10-b**(분석↔후보 bar revision as-of 정합) ③`scenario_queue.json`
  `[Errno 13] Permission denied` 가 "corrupt" 로 분류 → 큐 판독 실패 2회(00:33Z·03:21Z)·`supervisor_target_crashed` 1회(03:34Z)
  → **S10-c**(atomic_json Windows 경합 bounded retry·손상/경합 분리) ④RVOL 라이브 producer 는 정상(장중 295건 raw 사분위
  0.33/0.76/1.73, 개장 전 18건 ≈0 — S3 UNKNOWN 규율 소비 확인 필요) ⑤approved manifest 16:03 KST = DETERMINISTIC_FALLBACK·
  eligible 0·LLM NOT_CALLED(큐 0 시점). **US cost/R 분석(quant-reviewer, C:/tmp/us_costr_probe/)**: 전제 정정 — cap 은 0.30
  아닌 **0.35**(코드 기본·env 오버라이드 없음)·`registered` 는 틱당 신규 등록 수(9/4 pre 창 registered=5 pending=6 실존)·
  scenario_gaps 14 = cost 10 + sector_cap 4. cost/R ≡ round_trip%/stop_dist%(순수 기하, 호가·스프레드 입력 0; commission
  0.25%/편도 = 90.5%, 공식 페이지 CONFIRMED). 분포(후보 재계산 n=211, 로그와 소수 3자리 일치): 중앙 0.438·cap 0.35 통과 35%.
  **cap 0.35→0.50 의 한계 효과 = +0/+0/+1 플랜**(슬롯이 즉시 `US_SHADOW_MAX_PER_SECTOR=2` 로 이동 — 9/4 시드 매칭 21건 중
  Finance 15) · ATR rung 하한은 R 을 **키움**(끄면 중앙 cost/R 0.438→0.654) · 실현 3건(게이트 도입 전)은 전부 손실이며 PAA 실현
  cost/R 1.322(gap-through 로 스톱거리 1.17%→0.42% 붕괴). **판정: US 진입 0 의 병목은 cap 이 아니라 "정규장 × pending>0 노출
  틱 = 0"(러너 생애가 9/3 마감 8분 전 부팅~9/4 개장 4시간 전 사망)**. 권고 = cap 불변·러너를 개장 전 가동·gap cost_r 전건
  dated jsonl 영속(현재 미영속 = F1)·단일 시드 S02 monoculture(F2)·sector 라벨 결손(F3). 미확인 = KIS 실적용 수수료율(0.15%
  면 통과율 35→70%)·환전 비용(모델 부재)·게이트 통과 계획 실현 표본 0. 잔여(등재) = F1 영속 배선(`us_shadow_runner.py` 타 세션
  미커밋 중이라 보류)·F2 US 시드 다양성·환전 비용 축.
  **진행 커서(2026-09-05 오전)**: S9-e 표면 잔여 4건 완료(커밋 91996908 — leadership_evidence 시나리오 뷰·요약 카드 등급
  화면 조인·봇-off 미러 하위키 8종+드리프트 락 실효화(기존 부채 18섹션 `_KNOWN_MIRROR_SUBKEY_GAPS` 명시)·narrative_coverage
  분자 재귀 차단 주입+데스크 소비자) · **S10-b 완료(커밋 d645a7a9)** — 근본은 경주가 아니라 `bar_set_id = sha256(bars+meta+
  as_of)` 가 스캔 벽시계로 salt 되어 같은 봉이 스캔마다 새 id(067290: 731봉 byte 동일 5 revision) → mismatch 의 76~80% 가
  "같은 봉·다른 id" · 봉 집합 content 동일성 SSOT(`compare_bar_revisions`: SAME_REVISION/SAME_BAR_SET/DIFFERENT_BAR_SET/
  UNRESOLVED)로 exact 판정·미래 봉 절대 별칭 금지 · 드라이런 9/4 PREMARKET 공천 29→170, 분석 job 121→4 · 잔여 = ①
  `nominate_candidate.py:202` `PRICE_AS_OF_BEFORE_CANDIDATE` 가 SAME_BAR_SET 에도 발동(INTRADAY 155건 전부 거부 — 1줄 수정
  lead 적용 예정) ②salt 원천(`build_chart_series.py:39`·`scan_orchestrator.py:864`) 은 blast radius(by_id 8,843) 로 보류.
  **승인 선택 0 조사(researcher, `C:/tmp/approval_probe/`)**: RC-1(S1) = 데스크 사실시트 **배치 불변 고정부 ≈51KB > 예산
  48,000B** → 시나리오 1건이라도 있으면 LLM 플랜 발행이 구조적 불가(`desk_trader_advisor.py:312-317` raise·`:626-636` 12개
  단위 분할이 고정부를 배치마다 중복) → 9/4 `premarket_plan_retry_failed` 연속 **150회**(WARNING 5회당 1회라 하루 종일 조용) ·
  16:01/16:03 "성공" 은 시나리오 0 으로 예산 검사를 건너뛴 경우 · 코드는 8/23 이후 무변경 = snapshot(193MB: chart_series 92·
  company_analysis 47·market_briefs 41MB)이 자라며 생긴 드리프트 회귀 → **S10-d**(투영 축소 사다리·바이트 기준 배치·pass 당 배치
  상한+절단 사유·정직 실패) 착수. RC-2 = "eligible 10" 은 prepare 작업 카운터이지 승인 모수 아님(manifest eligible_count 0).
  RC-3 = 16:01 pass 가 16:00 KST 만료선을 걸침(prepare 는 만료 전, manifest 빌드는 만료 후 → EVALUATION_STATE_INELIGIBLE) —
  `UNIVERSE_EXPIRED_AT_SESSION_CLOSE` 사유 각인 제안. RC-4(§3-J) = `observe_loop.py:2128` approval_gate None 이면 fail-OPEN
  (프로덕션 조립은 항상 주입 — 미래 배선 위험). **전제 정정**: 장중 승인 갱신은 0 이 아니라 결정론 fallback 이 ≈150회 재발행해
  claim 3·체결 2 를 냈다(S5 LLM 독립 발행 실가동 작동 확인) — 장중 진입이 적은 이유는 baseline 5픽(`DEFAULT_BASELINE_MAX_
  SELECT`)·선택 밖 후보의 정상 거절 3,908회. 잔여 = runner `_PremarketPlanPublisher` 연속 실패 통지(타 세션 편집 중 보류)·
  surface snapshot 193MB 다이어트(대시보드 로드·사실시트 병목 공통 뿌리 — 별도 슬라이스).
  **S10-a 완료(커밋 b2b62a9c)**: `loose_fill` 250건 전건이 트리거 아래(중앙 3.36% 아래) → `EntryZone` SSOT(상방 = 트리거~
  트리거·(1+chase_cap) — watcher 캡·ATR 정규화 재사용, 새 상수 0)·큐 항상 주입(산출 불가면 점 구간 + 경고, 구 기하 무폴백)·
  하방 기하 4,001격자 byte-identical 락·9/4 실좌표 자기모순 재현 락. 정정 = 밴드 상태기계는 order_loop 도 소비(구 "shadow
  전용" 주석 거짓)·쿨다운 키는 이미 symbol|playbook 이며 000430 4회 재등재는 `_fresh_evidence_bypasses_cooldown` 시각
  규칙(S3 계약 테스트 2건이 좌표 동일 재적재 통과를 명시 고정) → **lead 판정: S3 계약 유지** — 기하 수리로 spurious ABORT 가
  사라지면 루프 원천 소멸, 남는 "진짜 failed breakout 후 동일 좌표 재무장"(9/4 22건/일)은 측정 후 정책. 9/4 체결 6건 중 이
  결함 원인 0건(189300 레벨 아래 3건 = owner 승인 `loose_entry` 정책). 잔여 = US 이식본 `us_entry_band` 구 기하(현 시드
  전부 하방 터치라 도달 0 — ORB/PEAD 등재 시 KR/US 쌍 배선+파리티 테스트)·`full_chain_replay` watcher_params 미주입·reclaim
  trigger_ref 축 불일치(기존)·loose_entry 3% vs 무효화 버퍼 0.5% 비대칭(§3-J). **S10-c 완료(커밋 a87ab988)**: EACCES/
  winerror 5·32·33 을 경합 클래스로 bounded 재시도(6회·0.31s UNMEASURED_PRIOR·env)·`TransientAccessError`·큐
  `ScenarioStoreUnavailableError`·surface_intake 경합/손상/부재 사유 분리·kill_switch fail-safe 불변·supervisor 9/4 재현
  크래시 0(뮤테이션: 재시도 끄면 crashes=2 재현). 잔여 = `dashboard/app.py:1909` 소진 시 "손상" 라벨·run_mode sentinel 사유
  미분리. **S10-b 잔여 적용(커밋 704bfb39)**: SAME_REVISION/SAME_BAR_SET 이면 PRICE_AS_OF_BEFORE_CANDIDATE 면제(같은
  거래일 검사 유지) → 9/4 INTRADAY 같은 봉 155건 통과. 전수 게이트 = HEAD 704bfb39 재실행 중(타 세션 미커밋발 red 2건 예상:
  test_process_boundary `--stop`·test_position_advisor 기본 모델 gemma4:12b).
  **S10-d 완료(커밋 54ddce31·47b0375f)**: HEAD 재현 `TraderAdviceUnavailable (210386 > 48000)` → 고정부 축소 사다리 19단계
  (83,881→21,943 B, 목표 예산 40% UNMEASURED_PRIOR)·심볼당 분석 투영 12.9~20.0KB→2.5~2.7KB(상수 2,800 실측 근거)·바이트 기준
  배치(12→[8,4]·40→[8,8,8,8]+미판단 8)·pass 당 배치 상한 4·`LLM_BUDGET_TRUNCATED:<n>/<total>` 사유(플랜·매니페스트·데스크
  카드)·사다리 소진 시만 정직 실패(뮤테이션 락)·PROMPT_REVISION v5→v6·facts_fingerprint/자기검증 계약 불변·매니페스트/결정론
  baseline byte-identical 락. 잔여 = runner `_PremarketPlanPublisher` alert 주입·env 노브 배선(diff 제안 각인, `runner.py`
  타 세션 편집 중)·고정부 축소 강도의 판단 품질 효과 미측정. 대시보드·워커 --ensure 재기동(09:2x KST, API 200·issue 0).
- [~] **S11 US 스캔 다양화·역행 리더 이식(2026-09-05 오전 — researcher 조사 `C:/tmp/us_seed_probe/` 후 코더 4팀 병렬)** — 조사 확정: 전
  이력 903 후보 중 시드 매칭 = S02 765 / 무시드(EVENT_DRIVEN) 138 / **S01·S04 탄생 이래 0**, 승인 매니페스트·ENTRY 24건·pending 6
  전건 S02. **F2 정정**: 원인은 cost/R 게이트가 아니라(통과군 stop_dist 중앙 1.92% > 탈락군 1.04% — 방향 반대) ①`us_scout._derive_types`
  가 5타입 중 3종만 생산 ②`us_scan._intraday_shortlist` 가 저변동 상위(`risk`·`trend` 가중 = context_score 절반)를 분봉 대상으로
  선택(분봉 받은 36 심볼-일 저변동 percentile 중앙 94.5) + `intraday=50.0` 고정 → 임계(gap 2%·rvol 2·from-open 2%) 도달 0/36
  (실관측 최대 1.77/1.67/1.38) ③관측 창 하루 1회 10:00 ET 31분 ④EVENT_DRIVEN 무시드 = 매일 후보 25 중 5칸(20%) 계획 불가 점유.
  **F3 정정**: 코드층은 897a5a29 로 종결(9/3 이후 파일 라벨 전건) — 잔여는 역사 파일 150/274 None·provider 1.3% · 라벨이 드러낸
  Finance 47.6% 편중. KR↔US 축 대조: 잔차 모멘텀/역행 리더·RS_LEADER 태그·검색식·등급·리더십 근거·tag edge 측정이 US 전무이나
  **재료는 디스크에 전부 실존**(2y 조정 벌크+원장 511일×5,547·SPY 601봉·섹터 RS 수치축 이식 완료) → 신규 API 0(관습해 기각).
  CORE 슬리브 = `US_SEED_SLEEVES={"DAY","SWING"}` 선언 차단 + 편입·체결 장부 부재(발굴층·forward 등록부는 실존) — **owner 결정
  항목(자본 버킷 정책)**. 슬라이스: **U-A** 분봉 shortlist 정렬 키 교체(일중 잠재력 proxy·랭킹 byte-identical·+U-E 섹터 편중 관측
  카운터) · **U-B** 역행 강도 US 어댑터(`factor_momentum` 순수 함수 재사용·가중 0·측정 계약 등록·us_scan 배선은 lead) · **U-C**
  US-S05_EVENT_CONTINUATION 시드(lead 판정 ① — SWING·prior-first·S02 byte-identical, owner 확인 가능) · **U-D** INTRADAY 슬롯
  하루 N회(10:00/11:30/14:00 ET prior)+관측값 dated jsonl(임계 재교정 근거, 임계 불변). 완료 = 영향 pytest+ruff+lead 재검증,
  커밋 해시 각인. 미확인 = U-A 효과 크기(분봉 재수신 후에만)·US 역행 강도 발화 분포·`min_symbols/min_down_days` US 적정성.
- [~] **S12 데이터 소스 결정 경로 배선(2026-09-05 오전 — researcher 소스×소비 전수 지도 `C:/tmp/datasource_map/source_consumption_matrix.md`)**
  — 지도 요약: KR 결정 소비 = KIS 일/분봉·호가·회원사/외국계·신용·재무·상태·밸류/업종 마스터·Open API 벌크·RS/잔차/동적 모멘텀·
  breadth·DART 공시(3축)·Naver 종목뉴스·ECOS/관세/실적캘린더/야간/flow 분석/시황 해석/지식·리포트/토스(승인 LLM 시트). **표시만/미소비**
  = KIS 공매도 거래량·대차잔고(의도적 미배선)·공매도 잔고(소스 부재)·DART 거버넌스·시장/관심종목 뉴스·공인인물/포지션조언/기업리서치·
  지분 레이더·Polymarket·연계 아이디어·시가 갭 예보(8/20 동결). **투자자 수급은 결정 소비이나 `min_streak=3` 동반매수 이진 임계로 193 중
  2건 발화**. US 랭킹은 가격/거래량 7축뿐(SEC·FINRA·Finnhub·13F 는 승인 시트 텍스트만) · KR 승인 시트는 US 보다 얇음(supply/short/
  governance 축 omit). 구조 사실 3건: `family_scores` 8패밀리는 랭킹 전면 제외(emit·calibration 용) · 승인 매니페스트 = shadow 진입
  allow-list(시트 적재 = 결정 소비) · external_context 는 authority=SHADOW_DECISION 라 행동 변화 0. **조용한 폴백 표**: ①섹터 RS
  5세션 무발화(수리 639e901b 미실행) ②`external_context_features.py:708` us_shadow_book v1 핀 vs 실물 v2 → US 보유 전건 제외
  ③external_context 368심볼 전부 INSUFFICIENT_COVERAGE ④KR flow 그룹(가중 0.30·mandatory) 341 중 2건 — 어댑터가 CompanyAnalysis
  경유로만 읽어 스캐너 수급과 단절 ⑤factor_momentum STALE 인데 랭킹 소비 ⑥공매도 축 전면 공백(available-mean 벌점 0) ⑦open_gap
  8/20 동결 ⑧KR CLOSE 후보 9/3·9/4 부재(러너 정지) ⑨운영 잔재(worker.log 3.99GB·tmp 9개·lockout 파일). **측정 계단 결손**:
  `run_eod_verdict`(tag_edge 산출자)가 macOS launchd 에만 있고 워커 슬롯 0 → `verdict_reports/`·`improvement/` 부재 = "측정 후 가중"
  사다리의 측정 계단이 안 돈다(모든 알파 배선의 선행 조건). 슬라이스: **S12-b** external_context KR flow 단절(스캐너 수급 소비·PIT)+US
  book v2 핀 · **S12-c** 수급 연속 강도(5일 순매수/ADV 횡단면 percentile·단측 streak)+공매도 거래량 비중 태그(잔고 seam 분리·가중 0·
  방향 사전 단정 금지) · **S12-e** DART 거버넌스 이벤트 태그(같은 provider·가중 0·PIT) · **S12-a**(U-D 후 착수 — 워커 파일 공유)
  tag_edge/verdict 워커 슬롯 신설 · 후순위 = 거시 국면 DAY_LEVEL 계약·13F/Form4 US 가중 0 family·FINRA/FTD·뉴스 스탠스 필드(타 세션
  `public_figure_digest.py` 편집 중)·KR 승인 시트 supply/short/governance 축(S10-d 예산 안에서). 가중 부여는 전부 forward 유의 후.
- [~] **S13 surface snapshot 193MB 다이어트(2026-09-05 오전 — researcher `C:/tmp/surface_diet/measurements.txt`)** — 3섹션이 92.9%
  (chart_series 71.9·company_analysis 45.4·market_briefs 38.9MB), 나머지 53섹션 12.0MB · 원본 store 전부 실재(중복 사본) · 진입
  판단은 이미 store 직독 · `indent=2` 공백 48.5% · `market_briefs.history` 소비자 0건 · chart 전용 read API·store 폴백 실재 ·
  company_analysis 는 per-symbol GET API 부재(최난도) · 1회 export 추정 11~13s > 장중 10s(부분 실측·미확인) · `_FLOW_CACHE` 가
  문자열 1개 위해 전량 상주 · conftest 트립와이어 테스트마다 176MB×2(MemoryError 가설). 착수 = **S-1**(history 제거)+**S-2**(chart
  items → 인덱스, `app.py:367` 재배선)+동반 4건(`_FLOW_CACHE`·`_prior_network_axes`·트립와이어 스트리밍 해시·reader mtime 캐시)+
  크기 예산 락(70MB prior) · **S-3**(company_analysis 요약행 + `GET /api/stock/analysis` 신설)은 별도. 계약 충돌 = snapshot_id 값 변경
  (정상)·brief digest 변경으로 컷오버 직후 kind 당 1건 중복 발행 가능·미러 하위키 락 동기. 관습해 gzip 기각(4축 중 3축 무효·export
  CPU 역효과). 시계열 미확인(`.gitignore data/`·단일 압축 커밋 87d2017c).
  **진행 커서(2026-09-05 정오)**: S11 = **U-A 완료(f8dfe0dd)** — shortlist 정렬 키 교체로 분봉 대상 저변동 pctile 중앙 90~93→4~7(ATR% 중앙
  1.9→8.8~9.7%), 최종 25종/순위 3세션 byte-identical, `intraday` family 가중 0 락, shortlist/임계 미달/섹터 분포 영수증, 방법론 표면
  (`desk_methodology`·atlas) 현행화 — 잔여 = 발화 건수는 분봉 재수신 후에만·고변동 꼬리(GPRO·BTBT 류) 선택 시 계획층 cost/R·ATR 하한이
  거르는지 미실측·신규 상장주 쏠림·섹터 편중 관측만(Energy 11/25·Finance 14/25) · **U-B 완료(09da8289)** — US 어댑터(순수 함수
  주입·probe 500심볼 LEADER 97/LAGGARD 101·전체 창 리더와 겹침 43 = 별 축)이나 `us_trade` 계층 경계로 us_scan 배선 불가 →
  **S11-f 커널 승격 진행**(`trade/shared/quant/factor_momentum.py`·태그 커널·`_date_align` 단일화) 후 lead 가 us_scan 3 hunk 적용 ·
  후속 = US 후보 `candidate_grade` 부재라 US 정산기 0관측 + US `engine_votes` dict/str 혼합(`us_observe_reader:106` 문자열 드롭·
  `candidate_grade_forward:422` frozenset TypeError) · **U-C 완료(7064ee1f)** — S05 시드(SWING·pullback·prior_low·S02 파생 prior),
  S02 좌표 59/59 byte-identical(집합은 TYRA 1건 섹터 캡 경쟁 탈락), EVENT_DRIVEN 41→계획 32(cost/R 중앙 0.077), 총 계획 60→91 로
  `max_scenarios=10` 최초 바인딩, 시드축 `by_strategy` 신설 — 잠재 결함 = `US_SLEEVE_DECLARATION_REVISION` 이 시드 추가만으로 회전
  (현 실피해 0) · **U-D 완료(524dd4b3)** — 슬롯 3회(진짜 차단점은 마커가 아니라 산출 `expires_at`=20:00 ET)·lock 경합 시 마커 보류·
  `us_intraday_evidence-<date>.jsonl`(거절 사유 6종·threshold_hits SSOT) — 비용 = 슬롯마다 전체 퍼널 재실행(yfinance 6,164 종목
  ~348s ×3/일) → 경량 분봉 패스 후속·US 마커 retention 부재. **S12 = S12-b 완료(5ab738e9)** — flow 그룹 OBSERVED 3→210(스캐너
  수급 캐시 `krx_supply_short/supply/` 레인·더 최신 PIT 승리·도착시각 cutoff)·US book v1→{v1,v2}(보유 5건 복원)·coverage 최대 0.65<
  0.75 라 entry eligibility 여전히 전건 False(행동 변화 0) · 정책 version v1→v2 로 스코어카드 302표본 분리(워킹트리, 커밋은 S13 후
  `test_surface_export` 단언 동기) · **S12-e 완료(28bc6873)** — 거버넌스 태그 6종(소각은 typed endpoint 부재라 미발명·자사주 취득은
  DISCLOSURE_BUYBACK 과 공선이라 제외·CB/BW 분리), 표제 0콜 사전선별로 1,351→100콜/스캔, 9/4 193 중 태그 63(5%·내부자 81/86),
  DART 500 이 `()` 로 강등되던 결함 수리, `DISCLOSURE_WARN_RISK` 189/193 무정보 가설 등재 · 잔여 3건 87a37fec(워커 v1 핀·corp 맵
  공개 접근자·조회창 상수 SSOT) · **S12-a 착수**(tag_edge/verdict 워커 슬롯 — launchd 전용이라 Windows 운영에서 측정 계단 0).
  **S13 S-1/S-2 완료(3f8ec5eb)**: 스냅샷 171.6→62.6MB(−63.5%) · chart_series 62.1MB→105KB 인덱스(497행) · market_briefs 38.5→1.5MB ·
  finalize canonical 0.92→0.31s · 차트 store 판독 매 export 4~5s→memo 0.05s · `json.dump` 5.2→1.7s · 판독 peak 620→210MB · conftest
  트립와이어 122ms→0.18ms/테스트 · export ≈17.6→7.8s(구성요소 합·추정) · lead 지목 외 회귀 1건 자가 적발(`stock_chart_reader:332`
  인덱스 행이 matching 에 잡혀 전 pin 차트 CHART_EMPTY → store 직독으로 수리) · brief digest 는 `candidate:` 신원 동일이라 현 실데이터
  컷오버 중복 0(후보 0 세션만 kind 당 1건 가능) · run_retention 미참조 오판 삭제 위험 0(전수 sweep) · 예산 70MB 경고 = UNMEASURED_PRIOR.
  워커 재기동 후 첫 사이클 실측(11:35 KST): 디스크 62.6MB · `/api/surface` 89.3MB/5.06s → **37.7MB/0.45s**. 정책 v2 커밋 c836413d.
  **S13 S-3 완료(2026-09-05 정오)**: `company_analysis` 요약행 + `GET /api/stock/analysis` 신설 — 실 스냅샷 계측(read-only)
  섹션 **42.98MB→6.80MB(-84.2%)** · 파일 59.70→**23.52MB 투영(-60.6%)** · 예산 70→**30MB**(UNMEASURED_PRIOR) · 요약행 =
  `symbol/market/analysis_id/revision/evidence_set_id + quick 전량 + full{identity,market_snapshot,technicals,news,pit_cutoff,ids}
  + context 전량 + body_delivery`(축 선정 = 소비자 전수 grep) · 축소는 **스냅샷 조립 시점**에만 적용해 in-export 소비자 5종
  (`_referenced_chart_ids`·`trading_scenario_views`·`instrument_workspaces`·`_ownership_events_from_analysis`·
  `external_context_features`)은 전량 섹션을 그대로 받는다(판정 무변경 — `external_context_features` 재배선은 불필요로 판정) ·
  판독 API 실측 최대 종목(US DELL 462KB) median 12.4ms · 데스크는 6탭·공시 모달만 지연 판독(요약행의 SC-4 `context` 는 유지)이고
  판독중/부재/손상을 사유+재시도로 표시(빈 탭 금지) · `desk_trader_advisor._project_company_analysis` 는
  `producer_roots.observe_dir_resolved` 로 **허용 심볼만** 정본 본문 복원(항목별 `body_source`·복원 실패 사유 영수증, 전량 섹션이
  오는 구 스냅샷은 종전 경로 그대로) · `dashboard/app.py::_analysis_full_view` 는 `body_delivery` 선언이 있을 때만 store 직독
  (position_advisor 입력 형상 불변) · 수정 불가 소비자 2곳 호환 = `interpretation_brief`(요약행 `full.news`/`published_at` 실행 락 +
  뮤테이션 red)·`us_trader_advisor`(원래 store 직독이라 무영향 — 실행으로 고정) · 봇-off 미러·S9-e 하위키 락 동반 갱신.
  잔여 = 판독기 2개 상주 메모리(축소 후 재실측)·`_read_snapshot_sections` indent=2 형상 전제(폴백 안전)·러너 export 실가동 소요
  미실측·**S-3 실가동 미실측**(워커 재기동 후 `/api/desk/surface` 실바이트·`/api/stock/analysis` 실지연·리포트 탭 실렌더 = owner 승인 대기).
  **S12-a 완료(69273c61 + 라우트는 3f8ec5eb 동반)**: 원장은 있었고(reject_records 16일·PREMARKET 12파일·아카이브) 출력만 없었다 —
  워커 슬롯(평일 16:00 KST prior·마감 15:30 전 값 거부·`main()` in-process·스탬프 멱등·전용 스레드 격리)·`/api/tag_edge`(offline 정직·
  caveats) · probe = 8일 표본 n_tags 89·FDR family 57·유의 1(`VOLUME_MONEY_SURGE_DETECTED` q 0.032 — 스크리닝 플래그, 가중 근거
  아님). **별건 결함(S10-e 등재)**: PREMARKET 후보 파일 9/3 09:39·9/4 09:13 KST 생성 = 개장 후 → `tag_verdict` look-ahead 게이트가
  정당하게 제외 → 표본 미축적. 원인 = 러너 늦은 부팅(9/4 07:35)으로 06:30 슬롯 만료 후 08:30 슬롯이 ~40분 걸려 개장을 넘김(`_SCAN_SLOTS`
  premarket expiry 1520). 수리안 = premarket 슬롯 expiry 0900(개장 후엔 orb0906 이 대체) 또는 파일 PIT 을 마지막 완료 세션으로 각인
  — `runner.py` 타 세션 편집 중이라 보류. 같은 클래스 잔여 = `run_eod_cohort`(cohort_report 0 → `/api/cohort` 영구 offline)·
  `run_eod_review`·`run_daily_digest`·`run_eod_improvement`(⚠️ `interrupt_main`+SIGALRM 이라 in-process 금지 — subprocess 슬롯)
  워커 슬롯 부재. `/api/tag_edge` 데스크 카드 미배선(후속).
  **S12-c 완료(46e2ccee) + registry 등록(6d913c29)**: 단측 streak(동반 게이트 1.3%→FOREIGN_ONLY 10.3%·INST_ONLY 10.9%, 배타 3분할)·
  연속 강도 percentile p80/p20(참조 = **직전 세션** 코호트 — 같은 날 코호트는 캐시가 점진 충전이라 처리 순서가 태그를 바꾸는 비결정론,
  분위수 하루 사이 안정 실측)·공매도 체결 비중(잔고 seam 분리, 수급 provider 동반 능력으로 배선 — 번들 슬롯 신설은 `scan_orchestrator`
  타 세션 편집 중이라 보류) · 9/4 태그 보유 1.9%→54.5% · 랭킹 지문 byte-identical(대조군 비공허) · 공매도 축은 첫 세션 캐시 부재라
  둘째 세션부터 발화 · 콜 = 공매도 1콜×상위 N(일 캐시). registry = FLOW 8→14·FUNDAMENTAL 7→13·PER_STOCK 89→101(가중 0·방향 무등록),
  데스크 렌즈는 측정 전 방향 주장이라 보류. 잔여 = 임계 80/20 UNMEASURED_PRIOR(실측 23.1/22.4%)·`KIS_CALLS_PER_SEC` 첫 실가동 실측.
  **S11-f 완료(efa64e22)**: 순수 수학·태그 6종·`date_align`·대조군 상수 → `trade/shared/quant/factor_momentum.py`·`candidate_schema`
  (신규 파일 0), 구 경로 re-export 셔틀, 프로덕션 구 경로 import 0, 승격 전 blob 대조 4축 byte-identical(rated 56/60), 선언 단일
  지점 락·경계 밖 락, US 어댑터 주입 seam/리터럴/사본 삭제. ⚠️ 공유 인덱스 사고: 코더의 `git mv` 스테이징이 lead 의 5ab738e9 에
  삼켜져 HEAD 가 한때 셔틀 없이 rename 만 반영(efa64e22 로 복원) — 코더 프롬프트에 인덱스 조작 금지 명시로 재발 방지. 형제 이원화
  잔존 = `test_desk_methodology.py:391` US 관리 사다리 값 복사(`US_TP1_R` ↔ `ManageParams`) → 후속. **S11-g 착수**(us_scan 3 hunk
  배선·engine_votes dict/str 혼합 수리·US candidate_grade·US 정산·intraday evidence prior 필드).
  **S11-g 완료(1da8d3b8 + lead 배선 cd78b43f·fdfd9aef)**: us_scan 3 hunk 배선(선별 25종 must_include — U-B 제안 위치(score 직후)면 후보
  24 중 20 이 ADV 500 밖이라 영구 결측 → 선별 직후로 이동, rated 22/24·태그 10종·ADV 상위 500·700일 창·조정기준 점프 가드
  `has_corporate_action_jump` 재사용 28 드롭·evidence `:must<n>:cadrop<n>@0.4`)·최종 25종/순위/좌표 byte-identical(실원장 2회 스캔
  대조군 비공허) · engine_votes dict/str 혼합 잠재 결함 수리(reader `tags` 축·정산기 문자열만) · 후보 등급 커널 승격
  (`trade/shared/quant/candidate_grade.py`, KR 어댑터 동작 불변) → US `candidate_grade` 생산(US 는 screener/support 축 부재 =
  axes_missing → A 도달 구조적 불가, 9/4 = B 1/C 23) · 정산기 시장 축(US 09:30 ET 개장·US 원장·`data/us/learning/` 시장당 리포트·
  미등록 시장 fail-loud, KR 리포트 byte 동일) · 워커 슬롯 US 루트 관통 · `/api/us/candidate_grade_forward`. 잔여 = US LLM 사실시트
  `_MAX_ROWS=3` 이 태그를 자름(`us_trader_advisor` 타 세션)·데스크 US 태그/등급 렌더 미배선·US 정산 첫 판정은 등급 실린 파일 +21
  거래일 후. **S12-a2 완료(256c813e + 라우트 cd78b43f)**: EOD 배치 5종 공용 러너(03:00 cohort·16:00 verdict·16:10 review·16:20
  digest·16:40 improvement — 선행 의존은 코드 기준 verdict→review 뿐, cohort 는 trade_events 만 읽음)·improvement 는
  `interrupt_main`+프로세스 전역 timeout 오염이라 subprocess·`/api/cohort`·`/api/improvement` offline→live 실증·`/api/eod_review`
  신설 · digest 텔레그램은 env 미지정 시 OFF(**owner 결정**: 상주 워커에서 외부 발송 재개 여부) · 첫 실사격 = 9/7(월). 실측(12:5x
  KST, 워커·대시보드 재기동): 스냅샷 디스크 **193MB→22.0MB**, `/api/surface` 13.9MB/2.3s(첫 파싱)·`/api/desk/surface` 0.30s·
  `/api/stock/analysis` 150KB/16ms, 신규 라우트 4종 200. **전수 게이트 HEAD fdfd9aef 실행 중.**
- [x] **S9 소비자 배선 완결(§3-O — 생산자만 있던 4축을 매매·화면·측정까지)** — 착수 2026-09-03 22:40 KST(1차 코더 4팀 API 500
  으로 전멸 → 2026-09-05 새벽 동일 계약으로 재투입), opus 코더 4팀 병렬·쓰기 범위 서로소. **완료 커밋** = (a) 639e901b+8684ca1f
  (b) 9dfbdd18 (c) b6f20b60 (d) 9ac4c543 — 각 슬라이스 영향 pytest exit 0·ruff 클린·lead 재검증. 실측(a): 20260903 앵커
  21세션 창 · 분류 2,472/멤버 2,265 · 시총 official 2,265 · 24섹터(TOP 보험+12.1%·비금속·화학 / BOT 운송장비·부품 −7.6%) ·
  API 콜 0 · 계보 STALE(창 22일 중 21일 v1 basis unknown) · horizon 21 = UNMEASURED_PRIOR(`SECTOR_RS_HORIZON_SESSIONS`).
  (b) registry 등록으로 tag_edge_report 편입·매트릭스 근거 계층 `leadership_evidence()`(BREAKOUT_WAIT/SUPPORT_WAIT 뒷받침·
  SWING/CORE 힌트·가중 0) · 뮤테이션 락 = 순위 13필드·시나리오 좌표 18필드·매니페스트 해시 byte-identical · lead 가
  `engine_lens` 렌즈 2종(리더 양성/열위 ⚠️)으로 데스크 소비 배선. (c) 후보 카드 `candidate_grade`(PRESENT/ABSENT/BROKEN 사유·
  구 스키마 C 강등 금지)·`screener_receipts`(15종 × hit/사망 게이트 상위 3)·등급 칩 필터 축·`UNMEASURED_PRIOR · 가중 0`
  헤더 · 실데이터 9/4 INTRADAY 219 = A13/B54/C152, 검색식 3종(SUPPLY_LEADER·SHORT_SQUEEZE·EARNINGS_DRIFT) 전량 단일
  게이트 사망 · 포지션 서술 `coverage` n/6 = VALID 섹션 파생(위조 payload 복원 락). (d) 정산기 = 동결 계약 그대로,
  진입가 = 결정 시각 이후 첫 개장 시가(SC-2 근사 교정)·미도래 PENDING·price_lookup 미래 조회 0 락·대조군 = 같은 스캔 비태그
  또래(지수 소스 부재라 라벨 일치) · 실데이터: 등급 실린 파일 2건(9/4)뿐·도래 0·verdict INSUFFICIENT_SAMPLE 0/12(primary
  +21d 도래 ≈ 2026-10-08, 계약 판정 ≈ 1년 뒤). **잔여(정직)**: `surface_export` 시나리오 뷰에 `leadership_evidence` 키(새 키 —
  lead 판정 대기) · `candidates.top[]`·브리핑 요약 카드 등급 미투영(strict 화이트리스트 보존 판정) · `surface_reader` 봇-off
  미러 하위키 미확장 · `portfolio_reader` narrative_coverage(포지션 수 기준) blank 유지 · candidates payload +4.3% ·
  no_return 계수가 끝점 결손+CA omit 합산 · 실브라우저·실가동 미실측(대시보드·워커 --ensure 재기동 후 확인, 러너 승인 대기).
  원계약 = (a) 섹터 RS 수치축 복원: S8-e 캐시 envelope v2(종목 close·공식 MKTCAP)+KIS 마스터 분류로 API 콜 0
  계산(관습해 "KIS FHPUP02140000 신규 호출" 기각) → 후보 sector 태그·`exit_forecast.sector_bias` 재발화, v1-only 날짜는
  basis unknown 사유 각인 (b) `COUNTER_TREND_LEADER/LAGGARD` registry·매트릭스 등록 → 시나리오 근거 채널까지(가중 0·순위/
  사이징 byte-identical 뮤테이션 락) (c) 등급 A/B/C·검색식 영수증 데스크 투영(UNMEASURED_PRIOR 표기)+`narrative_coverage`
  분자 n/6 (d) 등급·역행 리더 forward 정산기(기존 rank-IC/5분위·NEXT_OPEN 프리미티브 재사용·워커 슬롯·look-ahead 락). 완료 =
  영향 pytest+ruff+quant-reviewer, 커밋 해시 각인.
- [~] **S7 owner 신규 요구(정밀 봇)** — 설계안 채택(신 enum·신 플랜 파일 0 · DAY/SWING/CORE 매핑 · 관습해 기각 근거 PLAN 본문
  아래) · 완료 = A1(DK-17 키 경로 d7ca7666)·A2(슬리브 3분할 336bba25)·A5(슬리브 성과 e78af054)·D1(포지션 서술 조립기
  1b3f3dbc)·A3(표면 투영 29f6fbe4)·A4/D3(갭·시드·브리핑 문장 c6048cbd)·A7(US 슬리브 ea45e2f3)·A6/D4(데스크 렌더+
  /api/position_narrative a12b7407)·**S7(b) 꿀종목 선별층 53e4c05b**(역행 강도 축 COUNTER_TREND_LEADER/LAGGARD — 잔차 루프
  하락일 파티션·전체 창 byte-identical 락 · 검색식 15종 부정 영수증 SCREENER_*_DIED_AT_* · 결정론 등급 A/B/C candidate_grade+
  측정 계약 · 랭킹/사이징 무영향 뮤테이션 락 · 오늘 A 13/B 39/C 121, 역행 리더 11·β 0.82) · 대기 = D5(LLM overlay, 기본 OFF·
  owner 승인 시만)·narrative_coverage 분자·등급/영수증 표면 투영·정산기·COUNTER_TREND signal_unit_registry 등록 · owner 결정 항목 = DAY:SWING 1:2 prior(UNMEASURED_PRIOR 각인)·KR/US 자본 분할(통합
  NAV 선결)·월 적립 원장 사건(UNSUPPORTED 유지)·슬리브 예산의 사이징 바인딩(ADVISORY_ONLY 유지): (a) **3-슬리브 포트폴리오**(단타/스윙/장투) — DK-17 regime_plan
  의 공격/코어/현금 3슬리브를 지평 3슬리브로 재정의(이원화 금지·같은 플랜 파일), 슬리브별 예산·회전
  목표·국면별 tilt, 월 적립 시나리오(owner "매달 꾸준히") (b) **꿀종목 선별층** — family_scores 입력을
  결정론 confluence(screener hit 수·candidate_types 수·support_zone_count·섹터 RS)로 채워 A/B/C 후보
  등급 산출(가중은 forward 후 — 초기는 등급 표시·측정 등재만) + `SCREENER_MEGA_MULTIDAY` 14일 0발화
  임계 실측 + **하락장 역행 강도 축**(지수 하락일 상대수익·52주 신고가 근접) (c) **시장분석 정교화** —
  국면 실판정 실측(DK-17ⓑ)·섹터 RS 수치축 KRX MDC→Open API 이관·US SPY 국면 (d) **구축 계획 브리핑 +
  보유 포지션 시나리오 서술** — 포트폴리오 탭에 "왜 이 배분인가"(국면·슬리브·후보 근거) + 보유 포지션마다
  진입 근거·시나리오·무효화 조건·다음 액션을 원장 사실(thesis_text·scenario·ladder)로만 서술(LLM 은
  요약, 날조 금지).
  **S7(b) 설계 입력(실측 2026-09-03, 11일·1,250후보·아카이브 60거래일)**: ①"꿀종목" 검색식 5종(SWING_QUALITY·
  MEGA_MULTIDAY×3·52W_HIGH_LEADER) 0발화의 근본 = 전부 `RS_LEADER` 필수인데 RS/팩터 provider 가 self-sourcing
  (`krx_rs_provider.py:32-36`)으로 KRX 유니버스를 2차 fetch 하다 파싱 실패 → 빈 맵을 warning 만 남기고 삼킴
  (`logs/trade_runner.log:13529`) — 11일 중 9일 RS 맵 공백, `VALUE_PULLBACK_BUY` 부여 0건(`candidate_ranker.py:413`
  하드게이트). **수리 = S8-a 에 편입**(스캐너 유니버스 주입·health 사유 전파). 완화 변종 2종(`_NEAR`)은 병목이 아닌
  게이트를 완화해 효과 0. ②**역행 강도 축 = 원시 상대수익 금지**(전 종목 β 중앙값 0.46 → 저베타 방어주만 뽑힘·
  실측 A표), **베타보정 잔차의 하락일 파티션**으로만: SSOT = `factor_momentum.py:277-287` 잔차 루프에 `r_m,t<0`
  분기 추가 → `COUNTER_TREND_LEADER` 태그(신규 provider·데이터 0). 오늘 후보 173 은 이 축에서 시장 대비 무차별
  (잔차 중앙값 +0.20% vs +0.11%). ③후보 등급 재료 교차표: screener hit≥1 34건·types≥3 52건·szc≥2 113건(결측
  60)·sector_leading 0 → "3축 이상 = A" 시 13건(7.5%). A 그룹은 역행 잔차 ≥75분위 비율 58% vs 나머지 32% —
  약한 양의 관계·독립 정보. ④검색식 레벨 부정 영수증(`SCREENER_*_DIED_AT_Gn`) 부재 → 신설 대상. 아카이브 생존편향
  각인(폐지종목 0). forward edge 는 미검증 — measure-then-weight 사전 등재 필수.
- [~] **S8 KRX 완전 제거(owner 2026-09-03 "krx 완전히 빼고")** — S8-b(전시장 캐시·breadth·팩터 → Open API 1차·
  아카이브 2차 · Open API probe 9/2 KOSPI 943·KOSDAQ 1,822행) · S8-c(측정 도구 4종+리플레이 아카이브 단일 경로·
  PENDING 정직·analyze_stock 공매도 UNSUPPORTED) 코더 완료·lead 통합 검증 대기 · S8-a(라이브 봉 경로 KIS 승격·멤버십
  SSOT·RS/팩터 provider 유니버스 주입) 진행 · S8-d(EOD 래퍼 --bars-archive 배선·resim/entry_selection·probe 삭제)
  완료(커밋 daff3198 — EOD 래퍼·resim/entry_selection --bars-archive·probe 삭제·overfitting 테스트 키 정정) · **a/b 커밋
  a07e0c8d · c 커밋 3cbdac8a** · **S8-e 최종 purge 완료**(삭제 5파일 = 커밋 4e3d9d36 · 나머지 코드·테스트는 워킹트리): `krx_session`·`probe_krx_auth`·
  `krx_short_interest`·`test_krx_session`·`test_krx_short_interest` 삭제 · `KrxShortInterestProvider`
  와 `build_short_interest_provider` 제거(공매도 잔고 = provider 부재 + 매 스캔
  `SHORT_INTEREST_SOURCE_UNAVAILABLE` 사유) · `krx_sector` 를 **KIS 마스터 단일 분류 어댑터**로 재작성
  (KRX 업종명 폴백·프레임 파서 삭제) · `krx_bar_provider._default_calendar_fn` → XKRX 로컬 세션
  (XKRX 부재 시 fail-loud — 요일 폴백 금지) · `paths.krx_auth_lockout_path` 제거 · pyproject 에서
  `pykrx`·미사용 `finance-datareader` 선언 삭제 · containment 테스트 **허용목록 → 저장소 0 강제**로 반전 ·
  LAB 실험(`run_experiment`/`run_stock_lab`)에 `--bars-archive` 배선(구 배선은 봉 소스 없이
  `load_and_replay` 호출 → 영구 FAILED 영수증).
  **미해결(등재)**: ①**섹터 RS 수치축 이관** — 분류는 KIS 마스터로 살아 있으나 세션 등락률·시총
  소스가 없어 `build_sector_rs_provider` 가 `SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE` 로 항상 omit
  한다(후보 sector 태그·`exit_forecast.sector_bias` 전면 무발화). 후보 소스 = 아카이브 `index_bars`
  (KOSPI 업종 22종·KOSDAQ 미수집) 또는 KIS `FHPUP02140000`. ②공매도 잔고 대체 소스 부재는 계속
  실측 확인 상태(KIS 334 TR·Open API 미제공). ③`data/state/krx_auth_lockout.json` 실 파일은 남아
  있다(코드 소비자 0 — 삭제는 owner 소관).
  **S2-1 동반 수리(quant-reviewer)**: `configure_daily_source` 프로덕션 호출부가 warmup CLI 1곳뿐이라
  러너/스캔 프로세스에서 KRX Open API 1차가 통째로 빠지고(`openapi_key_absent` → 아카이브 →
  `SOURCE_STALE`) breadth omit → 후보 파일 `market_context` 결손이 화면에는 정상으로 보였다. 설치
  지점을 `live_providers.build_kis_daily_provider` 로 올리고 회귀 락 + 키 부재 경고를 넣었다.

## 3. Phase 4 자동매매 후속 backlog — 현재 비활성

아래 SH-1~SH-9는 삭제하거나 완료로 위장하지 않는다. 기존 Shadow 안전·전략·체결·성과 작업계약으로
보존하되, Phase 1 Research 데이터 큐를 앞지르지 않고 대표님이 자동매매 재개를 별도 승인한 뒤 다시
활성화한다. 데이터 정본 결함이 SH 항목에서도 발견되면 RD 소유 계약에서 먼저 근본 해결한다.

### SH-1 — 원하는 매매 체계의 범위 잠금

- [ ] **SH-1.1 전략 인벤토리:** 모든 스캔 전략·진입 playbook·관리·청산을 `필수/보류/제외`로 분류
- [ ] **SH-1.2 1:1 추적:** 필수 전략마다 detector → scenario/plan → watcher → trigger → risk → shadow consumer 연결표 작성
- [ ] **SH-1.3 불완전 기능 판정:** `NOT_IMPLEMENTED`, placeholder, unwired producer를 구현/제외/삭제 중 하나로 귀속
- [ ] **SH-1.4 대표님 승인:** “원하는 매매 시스템”의 필수 범위와 제외 범위를 문서로 확정

상세: [`strategy/plan.md`](strategy/plan.md), [`entry/plan.md`](entry/plan.md),
[`manage/plan.md`](manage/plan.md), [`FLOW_MAP.md`](FLOW_MAP.md).

### SH-2 — Observe·데이터 공급 완결

- [x] **SH-2.1 KIS limiter 단일화:** 완료(2026-07-19) — TraderEnvGuard 에 cap 일치 부트 검증 추가. main key == quote key 인데 `KIS_CALLS_PER_SEC`≠`KIS_QUOTE_CALLS_PER_SEC`(parse 정규화 후)면 fail-closed. quote-split 별도 키는 무충돌. 콜 경로 `shared_limiter` fail-soft warn 은 runtime backstop 으로 유지(무회귀). 테스트 5건 신설(`test_env_loader.py`)
- [~] **SH-2.2 장중 provider:** foreign-member/short/sector/microstructure 생산자 실배선과 평일 응답 검증
  - [~] **⚠️ SH-2.2-krx-outage(2026-07-20 장중 실사고 — 스캔 데이터 소스 이중화):** KRX 데이터포털이 스크래핑을 차단(직접 재현: 세션 쿠키 받아도 HTTP 400 "LOGOUT")해 pykrx 1.2.8(최신) 전면 사망 → **오늘 스캔 슬롯 전멸**(premarket~intraday2, `KeyError('지수명')` 3-try gave_up). 관측은 별건으로 KIS 간헐 500(EGW00215·분당 1~4회)이 패스를 죽임 → transport 5xx 읽기 재시도로 해소(d03d1a5·주문은 즉시 raise 불변). 대응 = **KrxBarProvider seam(by_ticker/history/calendar)에 KIS 폴백**: 캘린더=FHKUP03500100 지수 일봉, 종목 history=FHKST03010100(top-N만), 유니버스=최신 캐시 티커 리스트 × 종목당 1콜 전종목 스윕(~2651콜·limiter 경유)→per-date 맵 합성+`market_ohlcv_history` write-through 백필. krx-first·KIS-fallback·정직 provenance. pykrx 는 원래 취약한 스크래핑 의존이라 이 폴백이 항구 이중화다. **⚠️ 근본원인 재확정(2026-07-21 06:5x — 아래 07-20 판정은 오진이었다)**: KRX 는 우리를 차단한 적이 없다. `data.krx.co.kr` MDC 는 **원래 로그인이 필요**하고(2026-05-31 확인·`krx_session.authenticate_krx` 도 그때 구현됨), 실패 원인은 **스캔 경로에 그 로그인 호출이 없었던 것**이다(호출부가 verdict/replay 계열뿐). probe 실측: 자격증명 있음 → 로그인 성공 → 지수명 '코스피'·지수 일봉 4행·전종목 943종목 정상. 07-20 의 `KeyError('지수명')` 은 익명으로 MDC 를 두드린 결과였다. **수리 = `execute_live_scan` 에 `authenticate_krx` 배선**(fail-soft·회귀 락 2). lead 의 07-20 진단이 틀린 이유 = 프로덕션 조건(로그인)을 재현하지 않은 맨 pykrx 테스트로 '차단'을 단정(PRINCIPLES §3-N 사례). KIS 폴백은 이중화로 유지(로그인 만료·KRX 장애 대비)하되 **필요했던 것은 로그인 한 줄**이었다. 구 판정 원문 ↓
  ~~근본원인(14:16)~~: pykrx 에러 메시지 실측 — "KRX 로그인 실패: KRX_ID 또는 KRX_PW 환경 변수가 설정되지 않았습니다" = **KRX 데이터포털이 스크래핑에 로그인 계정을 요구하기 시작**(비로그인 = 간헐 차단). 13:36 재시작 봇이 차단 완화 창(13:40~44)에 4개 슬롯 전부 완주(provider=krx·후보 64/63·큐 07-20 4건 유입) → 오늘 스캔 데이터는 확보됨. 잔여 = ①KIS 폴백 실발화 검증(다음 KRX 차단 창에서 자동) ②owner 선택지: KRX 계정 만들어 KRX_ID/KRX_PW env 주입(정식 로그인 경로 — credentials 라 owner 소관) vs KIS 폴백만으로 충분한지 관측 후 판단
  - [x] **foreign_member(외국인 거래원 수급) 실배선 완료(2026-07-20)**: provider(`KisForeignMemberProvider`·probe-verified FHKST644400C0)는 이미 완성돼 있었고 `run_scan_once` 배선만 빠져 스케줄 스캔에서 구조적으로 안 켜졌다 → build 함수+bundle+param 배선(broker 동형·INTRADAY_HOT 전용·additive). **월요일 장중 평일 응답 확인(2026-08-03 12:5x)**: FHKST644400C0 rt_cd=0 + `bsop_hour`/`frgn_ntby_qty_icdc` 실필드 수신(신용잔고·거래원 TR 도 동반 OK, VI 는 rt_cd=0·행 0 = 대상 종목 미발동). 잔여 = 스캔 태그(외국계 순매수) 실발화는 봇 ON 상태의 INTRADAY_HOT 스캔에서 확인
  - [x] **supply(기관 매집)·short(공매도) provider 구현 완료(2026-07-21)**: KRX MDC 로그인 수리 후
  provider 2종 배선 — 기존 파서 재사용·(symbol,date) 일 캐시·상위후보 한정(전 유니버스 금지)·
  연속실패 breaker·로그인 실패 시 None. **신선도 한계선 신설**(supply 6일·short 12일 초과 시 미발화):
  이 신호들이 `SCREENER_SUPPLY_LEADER`→T05_SUPPORT·`SCREENER_SHORT_SQUEEZE_SETUP`→T01_OPEN_UPSIDE
  로 **진입 기하를 고르기** 때문(as-of 태그는 사후 측정용이지 사전 차단이 아니었다). 근거 = 실측
  지연 수급 T+1·공매도 T+6(구 probe 스크립트(2026-09-03 삭제)) + 국내 연휴 상한. prior 이며 ASOF
  태그 누적으로 재교정 대상. 적대검수 F1(빈 응답이 성공 경로 → breaker 무력화+일 캐시 오염 —
  verdict_runner 와 동일 결함 클래스)·F2(short 창 부족으로 lookback 조용한 폴백)·F4(게이트 fail-open
  무음) 봉합. **잔여 = 라이브 실발화 검증**(다음 daily 스캔에서 SUPPLY/SHORT 태그 확인)
  - [ ] **F3 ASOF 태그 카디널리티(적대검수 S3)**: `SUPPLY_DATA_ASOF_*`·`SHORT_DATA_ASOF_*` 가
    engine_votes 의 첫 무한-카디널리티 태그다(거래일마다 새 태그 2개). `backtest_overfitting_runner.
    discover_configs` 가 태그당 DSR/PBO trial 을 만들어 100% day-clustered 퇴화 trial 이 생긴다.
    스케줄 소비자(tag_edge_report·improvement_loop)는 registry-gated 라 현재 무영향이지만, as-of 는
    votes 가 아니라 provenance 필드로 옮기는 것이 옳다. 소유 = quant-reviewer 스코프: 파싱 함수는 실측 완료(`krx_investor_flow.fetch_investor_flow`·`krx_short_interest.fetch_short_balance` — 2026-05-31 authed probe)이나 **provider 클래스+build 함수가 없어** foreign 보다 미완성. KRX 데이터(KIS 아님)라 인증·캐시 설계 동반. 켜지면 `SCREENER_SUPPLY_LEADER`·`SCREENER_SHORT_SQUEEZE_SETUP` 도 함께 발화. **삭제 아닌 구현 대상**(KR 수급은 정밀 트레이더 필수 축 — owner 2026-07-20)
- [x] **SH-2.3 NXT 범위 판정:** **보류 확정**(owner 위임 판단 2026-07-19). Phase 1은 정규장 shadow 완성이 목표이고 NXT 프리/애프터는 미시구조가 더 얇아 리스크가 크다. 제외가 아니라 보류이며 Phase 1 완료 후 재판단한다. dangling 경고는 실재하지 않았다 — `scan_profile.py`가 `runnable=False` + `not_runnable_reason`으로 이미 정직하게 fail-fast 한다(경고 스팸 아님·코드 무변경)
- [ ] **SH-2.4 데이터 품질:** 완료봉·watermark·stale·provider provenance를 후보와 판단 기록에 유지
- [ ] **SH-2.5 호출 예산:** 벌크 시세 probe 후 실제 앱키 단위 calls/sec·tick 예산을 고정
- [ ] **SH-2.6 매크로 오버레이:** BOK 금리·환율 1차(전면 부재축) — 설계 후 owner 1회 승인
- [ ] **SH-2.7 유동성 임계 재교정 주기:** 코스닥 일평균 거래대금이 2026 상반기에 반토막(01월 14.9조 → 07월 6.9조)이다. `KR_MIN_TURNOVER_KRW` 류 임계를 고정값이 아니라 월별 재교정 대상으로 승격

상세: [`observe/plan.md`](observe/plan.md), [`levels/plan.md`](levels/plan.md).

### SH-3 — 시나리오·진입 계약 완결

> **⚠️ SH-3.0 진입 경로 3중 잠금 해제 (2026-07-21 실사 발견 — 진입 0건의 근본, owner 승인 완료).**
> 2026-07-20 진입 평가 4,904건이 **전부** `would_trigger=false`. 시장 탓이 아니라 **즉시 진입 경로가
> 세 겹으로 잠겨 있었고**, 셋 다 담당 SH-ID 가 없어 아무도 보지 않았다. 공통 뿌리 = **"기능을 만들어
> 놓고 실제 매매 경로에 안 꽂음"**(aibrain PRINCIPLES §7-9② 위반 — 업그레이드는 전면 교체이지
> 플래그 뒤 병행이 아니다). owner 지시: "매매 관련된 건 기본으로 켜놓는 거고 env로 껐다 켰다 하는 게
> 아니라 기존 매매 방식을 업그레이드."
>
> - [x] **SH-3.0a loose entry 전면 배선(2026-07-21):** `decide_loose_entry`("널널한 1차 진입" —
>   owner 2026-07-09 비대칭 공격 지시의 구현)가 **프로덕션 호출부 0건 · `enabled=False`** 로 방치돼
>   있었다(저장소 전 매매 모듈 중 유일한 소비자-0). on/off 플래그·`LOOSE_ENTRY_ENABLED` env 제거 →
>   기본 거동화, live/observe 양 경로에 동일 순수함수·동일 순서로 배선, 1차 1/3 트랜치 + 나머지는
>   **기존 사다리**(TranchePlan/LadderTrigger) 편입. gross/heat 는 1차가 아닌 **사다리 전체 약정**으로
>   선검사(작은 1차로 한도 우회 방지 = 더 보수적). 튜닝값(트랜치 비율·근접밴드·등급)은 env 유지
>   (하드코딩 금지 — on/off 스위치가 아님).
> - [x] **SH-3.0b RVOL 적응형 임계 부활(2026-07-21):** `RvolBandClassifier.record()` 호출부가 저장소
>   전체에 **0건**이라 표본 로그가 영원히 비었고 분류기가 항상 cold start → 설계된 p65/p45 적응형이
>   한 번도 발동 못 하고 **고정 fallback(1.5/1.2)** 으로만 동작(07-20 하루 cold_start 9,830회).
>   코스닥 거래대금 반토막(1월 14.9조→7월 6.9조) 국면에서 고정 임계는 활발한 종목까지 WEAK 로
>   떨어뜨린다. `ActivationEngine` 이 **(거래일, 종목) 1건**으로 적재(매 패스 적재 시 자주 폴링된
>   종목이 백분위 지배 — 07-20 은 36종목이 4,904 평가를 생성). SH-2.7(유동성 임계 재교정)의 형제 축.
> - [ ] **SH-3.0c conviction A등급 도달률 소유:** `grade_a_min=3`(5축 중 3점) 미만이면 IMMEDIATE→QUEUE
>   강등(`demote_immediate_for_conviction`). rvol 축이 막히면 남은 4축 중 3개가 동시에 맞아야 A라
>   **B/C 가 기본값이 되고 IMMEDIATE 가 구조적으로 소멸**한다. 이 게이트의 임계·도달률을 소유한
>   SH-ID 가 없었다. **선행 = SH-3.0b 표본 축적** — rvol 축이 살아난 뒤 A등급 도달률을 실측하고
>   그 결과로 판단한다(표본 없이 임계부터 만지지 않는다).
> - [ ] **SH-3.0d 강등·loose 사유 영속:** `intent_demoted_by` 가 EntryEvalRow 에만 있고 **디스크로
>   안 내려간다**(프로덕션 소비자 0) → 07-20 강등 305건을 durable 산출물에서 재구성 불가(그 수치는
>   `unverified`). shadow 경로엔 강등 로그조차 없다(order_loop 만 log.info). SH-3.4 의 구체 인스턴스.

- [ ] **SH-3.1 시나리오 완전성:** 필수 전략의 entry/stop/target/invalidation/wait/expiry가 진입 전에 결정 가능
- [~] **SH-3.1a 시나리오 현실성(owner 2026-07-21 "싹 다 뜯어라" — 011070 −43% 대기 실사고):** 결함
  클래스 C1~C7 전수·수리 계약 = `flow_V2/entry/plan.md` §SH-3.1a. 슬라이스 A(band FORCE IN_BAND
  한정 + TRIGGERED 좀비 TTL) ✅ 가동 반영(07-21 15:07 재기동·좀비 소멸 확인). 슬라이스 B(도달성
  게이트 min(1.5ATR×TTL, 30%가격) → 워치리스트 라우팅) ✅ 구현·당일 68건 재판정 실측 — **다음
  재기동에 반영**. C7(발주≠체결)은 SUBMITTED 전이와 보유/미체결 분리 reconcile로 구현 완료.
  C4/C5도 `select_pullback_support_zone` 단일 SSOT로 종결(전체 pullback 현재가 아래 최근접 zone,
  live/Shadow 동일 entry=zone high·`support_floor`=zone low; 011070 회귀 테스트). **잔여는 현재 구
  Shadow 프로세스 재기동 반영과 실데이터 관측뿐**이다.
- [ ] **SH-3.2 사건 기반 발화:** 단순 점수 임계가 아니라 전략별 확인 사건과 무효화로 YES/WATCH/DISCARD 결정
- [~] **SH-3.3 평일 발화 검증:** RETEST·LIMIT_UP·DAY_SCALP·종가 계열의 실데이터 발화와 skip 이유 확인
- [ ] **SH-3.4 미진입 정직성:** block/reject/wait/expire 이유를 누락 없이 영속하고 Dashboard에서 재생 가능
- [ ] **SH-3.5 parity:** Shadow와 향후 Live가 동일 입력에서 같은 진입 intent를 생성하는 계약 테스트
  - [~] **11전략 Shadow 관통은 완료(2026-07-21):** 실제 producer→rank→writer→Observe→Shadow→
    전략별 관리→청산→dashboard/promotion 단일 흐름을 11전략 모두 검증했다. 잔여 parity 1건은 loose
    사다리 조립 실패 시 Shadow가 원 `PULLBACK_LIMIT`을 복원하지만 live는 `no_submit`으로 끝나는 차이다.

상세: [`entry/plan.md`](entry/plan.md), [`strategy/plan.md`](strategy/plan.md).

### SH-4 — 체결 충실도·리스크·포지션 관리

- [ ] **SH-4.1 체결 모델:** 호가/분봉 기반 touch, gap-through, 지연, 부분체결과 거래비용의 보수적 Shadow 모델 확정
  - [x] **SH-4.1-partial(2026-07-21):** L1 수량까지만 BUY/SELL 체결하고 잔량·누적체결·fill seq를
    D7 영속한다. 재시작 누적, 사다리 잔여 risk/gross, 최종 closed_qty, depth 미상 `UNKNOWN_DEPTH`
    표기를 회귀 테스트로 고정했다. 전체 SH-4.1은 gap-through·지연 모델과 실런타임 관측이 남아 열린다.
  - **SH-4.1a 상·하한가 lock-up(±30% 반대호가 소멸 시 shadow가 관측가로 체결 = 손절 과소계상, KR 고유):** Codex 설계(2026-07-19) — CONFIRMED(`shadow_lifecycle.py:3239-3247` 관측가 fill·`test_exit_fill_price_is_observed_not_target`). **전체는 오프라인 불가** — 현재 세션 상·하한가가 fill 스냅샷에 없고 `KeyLevels.prior_close`/`limit_up_price`는 완료봉 `hist[-2]` 기준이라 이름만 보고 재사용하면 잘못된 밴드(§3-A). 3분할:
    - [x] **SH-4.1b 현재 세션 가격밴드 plumbing — 필드 확정(2026-07-20 실측):** probe 실행 결과 `inquire-price` output 에 **`stck_mxpr`=상한가 · `stck_llam`=하한가 · `stck_sdpr`=기준가** 확정. 검산 완전 일치(삼성전자: 상한 331,500 / 하한 178,500 → 기준가 255,000, ±30% 정확히 부합)·tick 격자 정렬 확인(상한 tick=500·하한 tick=100). **장 마감 후에도 조회 가능**(당일 세션 밴드 유지) = 장중 전용 작업 아니었음. 구 계약 원문 ↓
    - [ ] ~~SH-4.1b(구)~~: 당일 상·하한가·기준가 권위 소스. KIS 필드명 미검증 → **발견 probe 스크립트 배치 완료**(`scripts/probe_kis_price_band.py` — 검증된 inquire-price+orderbook 로 전 필드 덤프+밴드 후보[`stck_mxpr`/`stck_llam`/`stck_prdy_clpr` 등] 하이라이트, 후보명은 "미검증" 정직 라벨·kr_tick 격자 적용). **실행=월요일 장중**에 실필드·의미 확정. tick rounding·board(KOSPI/KOSDAQ ±30%) 포함
    - [ ] **SH-4.1a 체결 defer 상태머신:** SH-4.1b 데이터 후. lock 시 no-fill/defer, 첫 tradable에서 `min(반등가,최초block가)` fill(개선 금지), D7 영속·재시작 복원. 구현가능 코어(bid/ask 10단 잔량 파싱 `None≠0.0` = lock 신호 재료)는 Codex diff 확보(`feed_models.py`·`kis_feed.py`) — 소비자(밴드) 착지 시 함께 적용
    - [ ] **SH-4.1c KONEX ±15%:** 현재 universe(KOSPI/KOSDAQ) 밖 — KONEX 편입 시 board 계약 + 밴드 소스 동반
- [ ] **SH-4.2 리스크 불변식:** 1R·gross·heat·동시 포지션·daily/DD would-halt를 모든 진입/추가매수에 적용
- [ ] **SH-4.2b 표본 수집기 분리:** daily/dd 완화+would-halt 마킹은 **R1(owner 2026-07-19)으로 이미 구현**(`_capital_halt_note`·`capital_halt_episodes`·`capital_halt_mode=record`). 잔여=①episodes 대시보드 노출 ②heat/max_positions 거절의 deny_ledger 흐름 검증. heat/max_positions는 **구조제약이라 shadow도 enforce 유지가 옳음**(완화 시 반사실-무효 표본) — 상세 [`risk/plan.md`](risk/plan.md) §표본 수집기 계약. **정정(2026-07-20)**: ①"episodes 노출"은 배선돼 있었으나 `capital_halt_summary`가 book 최상위를 읽고 persist는 equity 하위에 써서 **실런타임 항상 count 0**이었음(658fed2에서 `_equity_block()` 통일 + 실 _persist 배치 락). 손수 픽스처가 프로덕션 중첩 미재현으로 거짓통과 → [[feedback-redesign-mustfix-inheritance-20260717]] 재확인
- [ ] **SH-4.2c 누적 DD 서킷 재검증:** `cumulative_drawdown_limit_pct=8.0`(`risk_engine.py:51`)은 E[MDD]=1.2533·σ·√T 기준 σ연20% 가정 시 3개월이면 12.5%로, 참 엣지가 있는 전략도 조기 차단한다. **owner 결정(2026-07-19) = 실측 σ̂ 재측정 후 상향**. 표본 부족(현 CLOSED 7건) 동안은 문헌 prior + 소표본 shrinkage 잠정값
- [ ] **SH-4.3 계획 추가매수:** 사전 계획된 사다리와 수익 중 증량만 허용하고 `pyramid_add_unwired` 제거
  - [ ] **SH-4.3-plan-sizing(2026-07-20 발견):** EB-1 worst-case 1R **계획 사이징이 미배선**이다. `scenario_intake.py:209` 의 사이징 블록은 `risk_budget_krw`·`account_equity` 가 둘 다 주어질 때만 실행되는데 프로덕션 유일 호출부 `scan_orchestrator.py:837-840` 이 그 인자를 넘기지 않는다 → `plan_qty_leg1/leg2`·`plan_risk_krw` 가 **라이브 46/46 행 전부 None**, `SKIP_RISK_BUDGET_INFEASIBLE`(`:222`)은 프로덕션 도달 불가(라이브 `skipped_by_reason` 에 부재로 실증). **진입 사이징 자체는 정상**(shadow=`_risk_budget_krw`·live=`order_loop.py:3052`) — 미배선인 것은 **시나리오 시점의 계획 사이징 투영**이다. 대시보드 "계획 리스크" 컬럼은 항상 빈 값이라 제거했다(코어가 계산 안 하는 걸 화면에 두지 않음). 배선 시 = scan 경로에 budget/equity 주입 + 컬럼 복원 + `getattr(rec,...,None)`(`surface_export.py:504-506`) 의 조용한 삼킴 제거. 착수는 **개장 후**(scan 경로 변경이라 첫 관측일 전 금지)
  - [ ] **SH-4.3-net-denom(quant-review F7):** net_r(영속 denom=`pos.per_share_risk`)과 gross_r(재계산 denom=`entry.initial_risk_per_share_krw` leg1)이 대시보드/`/pnl`에 나란히 표시된다. 생산자(`shadow_lifecycle.py`)는 피라미딩 시 `pos.per_share_risk`가 leg1에 고정된다고 주장 — 이 불변식이 사다리/불타기에서 실제 성립하는지 검증(깨지면 net_r>gross_r로 net이 gross보다 좋아 보이는 표시 사고). 피라미딩 배선 시 denominator parity 테스트 동반
- [ ] **SH-4.4 동적 관리:** stop 단조상승·부분익절·time-stop·뉴스/패턴 무효화·EOD 정책 관통
- [~] **SH-4.5 상태 복구:** 손상 Shadow book은 원본 백업 후 `BROKEN`으로 신규 노출을 fail-closed하고,
  deny/closed-trade 조립 손실을 typed health counter로 승격했다. persist 전후 전 크래시 창·실런타임
  손상 주입과 Live parity가 남아 전체 완료로 닫지 않는다.

상세: [`risk/plan.md`](risk/plan.md), [`execute/plan.md`](execute/plan.md),
[`manage/plan.md`](manage/plan.md).

### SH-5 — 측정·자가개선 폐회로

- [ ] **SH-5.1 net 성과:** 세금·수수료·슬리피지·갭 손실을 반영한 trade/strategy/regime별 net-R
- [ ] **SH-5.2 귀인:** 진입 당시 데이터·전략·상황·관리 결정과 MFE/MAE·청산 사유 연결
- [~] **SH-5.3 거절 코호트:** 미진입 후보의 반사실 성과와 과필터 여부 측정
  - [x] **forward 소스 사망 수리(2026-07-21):** KRX by_ticker 가 로그인 차단으로 빈 프레임 반환 시
    fail-loud 가드가 "예외"만 잡고 "빈 성공"(빈 dict 도 succeeded 계수)을 못 잡아 **전량 UNKNOWN 을
    조용히 산출**했다(07-17 실증: 2553건 전량 UNKNOWN·rate null·baseline 부재 — 6월엔 정상).
    수리 = ①빈-성공 = 실패 계수 → fail-loud 실발동 ②ForwardSource 공용 계약 + KIS 어댑터
    (kis_krx_fallback 재사용·krx-first) — verdict/improvement **동일 인스턴스** 주입 ③KIS 는
    --kis-env-file opt-in(TraderEnvGuard·account-less) ④partial sweep 미사용 fail-loud.
    실측(07-20): KRX 가동 창에서 완주 — tag_verdict **known 458** 산출(정지 이전 6월 수준 복원).
    eod 리포트 07-20 은 미산출이 **정상**(어제 KRX 사태로 premarket 스캔이 13:40 catch-up →
    premarket 코호트 부재·git_sha 추론 불가 — 코드 결함 아님). 잔여 = ①KIS 폴백 실발화는 다음
    KRX 차단 창에서 검증 ②launchd 재활성화 = owner 소관(설치본 Disabled 상태)
- [ ] **SH-5.6 공매도 레짐 단절 표기:** 공매도가 2025-03-31에 전면 재개됐다. 2020-03~2025-03 구간은 공매도 부재 레짐이라 그 데이터 기반 하방꼬리·MDD는 현 레짐에서 과소추정 — 측정 산출물에 레짐 단절을 명시
- [~] **SH-5.4 prior 환류:** 일일 edge 산출을 누적하고 주기적 조정 절차를 실데이터로 첫 실행
  - [x] **improvement_loop 첫 실데이터 실행(2026-07-21):** runner `scripts/run_eod_improvement.py`
    신설(기존 EOD 4종 공통 패턴 복제) → 첫 promotion record 생성
    (`data/learning/improvement/KR_improvement_2026-07-20.json` — 디렉터리 자체가 처음 생김).
    판정 = **INSUFFICIENT EVIDENCE·promoted 0** — 사용 가능 코호트 1 < min 2 라 승격 거부.
    이것이 올바른 동작(§G — 얇은 증거로 가중치 뒤집지 않음). 폐회로는 개통됐고 일일 누적으로
    조여진다. EOD LaunchAgent는 등재됐으나 07-21 실행은 외부 일봉 read hang으로 결과 파일 없이 종료됐다.
    requests/socket timeout과 일반 `except Exception`이 삼킬 수 없는 전체 deadline을 추가했으며, 잔여는
    수정 코드 반영 후 성공 실행 증거다.
- [~] **SH-5.5 정책 경계:** 비밀 제외 config+소스 fingerprint의 policy lineage, 단일 정책 cohort 승격
  게이트, `APPROVE/EDIT/REJECT` 감사 마커를 구현했다. 승인은 전략 파일을 자동 수정하지 않고 Shadow
  trial 계약만 동결한다. 잔여는 재기동 후 stamped 신규 cohort와 실제 승인/rollback 한 사이클이다.

상세: [`learn/plan.md`](learn/plan.md).

### SH-6 — 장기 무인 Shadow 운영

- [x] **SH-6.1 active runtime manifest(정적 검증):** mode·boot ID·PID·OS 시작시각·expected loop/thread·
  generation을 `active_runtime.json`에 atomic 영속. PID 재사용/start mismatch·clean stop 테스트 통과.
- [x] **SH-6.2 외부 watchdog(2026-07-21 운영 실증):** current manifest와 OS process identity를 대조하고
  alive-stale는 경보만, proven-dead만 재기동한다. 설치 LaunchAgent를 `runtime_watchdog`으로 교체했고
  `AbandonProcessGroup=true`로 one-shot 종료가 복구 러너를 죽이던 근본 원인을 제거했다. controlled
  SIGKILL 후 새 PID·boot ID·fresh heartbeat까지 71초에 자동복구, 중복 러너 0개를 확인했다.
- [x] **SH-6.3 자동복구(2026-07-21 운영 실증):** 5회/300초 durable breaker·선기록·flock 단일실행과
  새 manifest/OS identity 30초 bounded 재검증을 적용했다. restart 스크립트 exit 0만으로 성공 처리하던
  거짓 양성을 회귀 테스트로 차단했고, healthy 재확인이 durable `last_result`를 정정한다.
- [x] **SH-6.4 알림 신뢰성:** durable 기록 후 전송, 실패 재시도, 성공 후 dedup
  - **코어 배선은 완성**(2026-07-20 실사): notifier 실전송(httpx POST·비차단 큐·flush·httpx 로거 음소거)·
    `make_alert_sink` durable-before-notify(log.critical → alerts.jsonl → fan-out)·두 루프 producer
    (live ~40 sites·shadow 전이/로드실패/워치승격)·컴포넌트 테스트 39+. chat_id 실값 설정됨.
  - [x] **① 토큰 gate 해소(owner probe 2026-07-20)**: `TelegramNotifier.from_settings(...).enabled`
    = **True**(실토큰). 배선이 실제 폰 전송으로 이어짐이 확정됐다.
  - [x] **② heartbeat_check 배포 완료(2026-07-20)**: `com.stockbot.v3.heartbeat.plist` 신설·사용자
    LaunchAgent 설치. 60초 주기·threshold 180s·`--env-file env/trade.env`·Shadow `--loops observe`로
    등록했고, 최초 실행 `exit code=0`·`observe=fresh`·`alerted=false`를 launchctl/로그에서 확인했다.
  - [x] **③ digest.plist env 배선 완료(2026-07-20)**: 저장소·설치본·launchctl ProgramArguments 모두
    `--env-file /Users/ljm/STOCKBOT_V3/env/trade.env`를 포함한다. 즉시 테스트 발송은 하지 않았으며 다음
    평일 16:20 예약 실행부터 실제 발송 결과를 운영 로그로 확인한다.
  - [x] **④ runner supervise alert 배선 완료(2026-07-20)**: shadow·live 양쪽 supervise 에 partition
    기반 alert sink 주입 → HALT 시 log.critical + alerts.jsonl durable + 텔레그램. SupervisorReport
    구조화 로깅 + flush(10s). lead 실측: runner 조립 partition.log_dir 이 실제 봇 경로
    (`data/ledger/counterfactual`)와 일치 확인·테스트로 박제(shadow/live parametrize).
  - [x] **⑤ watchdog 실전송·terminal receipt(2026-07-21)**: controlled hard-death 복구 incident가
    `ENQUEUED → SENT`로 영속됐고, healthy 반복 실행은 receipt를 추가하지 않았다. 메시지 ID는
    boot ID+판정으로 episode dedup된다.
  - [ ] **⑥ (owner 정책) shadow would-halt 알림**: 현재 `capital_halt_episodes` 는 record+표면 노출만이고
    텔레그램 fan-out 없음. 폰에서 would-halt 를 받고 싶은지 owner 판단 후 배선.
- [x] **SH-6.5 환경 위생:** 완료(2026-07-19). 토큰 캐시(access_token=비밀 at-rest)는 mkstemp 로 이미 0600 이었으나 회귀 락이 부재 → atomic_json primitive + KIS 토큰 캐시 E2E 양쪽에 0600 락 신설(chmod 0644·비-mkstemp 리팩터 시 world-readable 회귀 차단). 비밀 redaction 은 기존 다층 커버(`test_kis_config` repr/redacted·`test_live_boot`·`test_order_loop` boot_redacted·`test_logging`), httpx 라이브러리 로거 음소거는 [[feedback-http-client-secret-leak]]로 기배선. env/*.env 는 사용자 소유(앱 미기록)
- [~] **SH-6.7 kill 경로가 취소에 의존하지 않을 것:** KRX CB 3단계(−20%)는 취소호가 포함 전 호가 접수 불가. **현재 shadow 시스템은 코어 만족(2026-07-20 직접 조사)** — `kill_switch.py` 에 cancel/flatten 로직 전무(상태 플래그일 뿐), kill=**신규 진입 동결**(거래소 수락 무의존 → CB-3 에서도 작동), resting BUY 는 phantom-flat 주장 없이 CRITICAL 수동취소 알림(`order_loop.py:5139-5152`). 테스트 락 = `test_kill_switch_blocks_entry`·`test_kill_switch_alerts_on_resting_buy`(자동취소 L3 deferred 명시)·`test_risk_engine` KILL_SWITCH_ON. **잔여=L3 자동취소 slice(라이브 점화)**: 그때 CB-3/하한가 lock 거부를 phantom-flat 로 처리 금지(거부=여전히 위험·재개 시 재시도·operator 알림·브로커 truth reconcile) — 요구사항 [`execute/plan.md`](execute/plan.md) 등재
- [x] **SH-6.6-coverage 품질게이트 사망 교정(2026-07-21):** `[tool.coverage.run] source` 가 flow_V2
  재설계로 **삭제된 3패키지**(engine·v3_discord·v3_trader)를 가리켜 coverage 가 아무 파일도 계측하지
  않았고 `fail_under=70` 이 공허하게 통과해 왔다. 현행 경로(trade·us_trade·surface·dashboard)로 교정 →
  **실측 92%**. 2026-07-21 현행 전체 mypy 재검증은 **100파일 556건** 실패(아래 SH-6.6 본항).
- [ ] **SH-6.6 품질 게이트:** 2026-07-22 pytest **12,387 collected/full run exit 0(2 skip)**,
  변경파일 Ruff·import smoke·문서/상태 게이트는 통과. 전체 Ruff는 기존 probe unused-noqa 7건,
  mypy는 100파일 556건으로 실패하므로 본항은 열어 둔다.

상세: [`infra/plan.md`](infra/plan.md), [`surface/plan.md`](surface/plan.md),
[`SYSTEM_CHECKLIST.md`](SYSTEM_CHECKLIST.md).

### SH-7 — Shadow 성과 승격 기준

**2단 구조 (owner 승인):** Tier 1 = Phase 1 졸업(정확히 작동하고 파산하지 않는가) · Tier 2 =
실자본(엣지가 우연이 아닌가). Phase 1 완료는 **엣지의 통계적 증명이 아니다** — 검정력 기준 필요
표본이 155~619거래라 Phase 1 완료 조건이 될 수 없다. **owner 결정(2026-07-20)**: Tier1 표본 30 ·
Tier1 net expectancy≥0 · Sharpe 0.4·편중 50/40·cushion 절대값 유지 · MDD k 보수적 조임 안 함
(잠정·Tier1 shadow 조정 가능·Tier2 관측 前 고정). 승인 상세 = [`learn/plan.md`](learn/plan.md) 조정 정책.

- [x] **SH-7.1 표본 계약:** 고정 완료 — [`learn/plan.md`](learn/plan.md) §표본 계약
- [x] **SH-7.2 성과 계약:** 고정 완료 — [`risk/plan.md`](risk/plan.md) §승격 판정 계약
- [x] **SH-7.3 안정성 계약:** 고정 완료 — 같은 절(가용성 = 안전 운영 시간 비율, raw uptime 아님)
- [~] **SH-7.4 판정 리포트:** 기준별 PASS/FAIL/INSUFFICIENT 자동 리포트.
  - [x] **지표 1-5(순수 측정):** `promotion_metrics.py`(2026-07-20) — 연속손실(GSW E·x95+관측)·
    P&L집중도(HHI h⁺/h⁻·effN)·최대편중·회전 cushion·net-R MDD(E[MDD]=1.2533σ√T). hand-computed
    13테스트·독립검증. net 기준 MDD 포함(재작성 완료). `shadow_trade_summary` net 승격도 완료(00c5d98).
  - [~] **지표 6(안정성) = 6축 중 "누락 event" 착수(2026-07-20)**: 결함 클래스 = "생산자는 있는데
    누적기가 없다"(조사 2트랙 독립 수렴). 6축 판정: 가용성비율=MISSING · heartbeat 단절수=PARTIAL
    (writer·180s 임계 있음·**스케줄러 plist 부재**·회복 시 마커 삭제로 누적 불가) · supervisor HALTED=
    PARTIAL(supervise 실코드·`runner.py:514`가 shadow 경로서 반환값 폐기+alert 미전달 = live 대비 관측
    비대칭) · 상태손상=MISSING(감지 8곳 전부 log만·카운터 0) · 누락event=MISSING → **일부 착수**.
    - [x] **누락event 비가역분(658fed2)**: `_emit` 원장 기록 실패를 `journal_emit_failure_total`(단조)
      +표본 200캡으로 세어 D7 영속·`performance.journal_health` 미러. 비-dict book 복원 무로그 return
      정직화. **부수 실사고**: `capital_halt_summary`가 최상위 읽어 would-halt 패널 항상 count 0
      (persist는 equity 하위) — `_equity_block()` 통일 + 배치 락 테스트(실 _persist 산출물).
    - [~] **가용성 비율(복합 계측 코드·리포트 배선 완료, 운영 증거 잔여)**: 명시적 실제 세션 open/close
      분모, same-boot·seq+1·wall+monotonic 순증·bounded-gap GOOD 구간만 분자로 인정하는 보수 rollup과
      progress heartbeat JSONL을 `<partition.log_dir>`에 구현했다. stale/reconcile/order-rtt raw 입력을
      저장하고 rollup 때 derived state를 불신·재계산하며, Shadow 무주문은 attempt=0∧outstanding=0∧
      telemetry_complete일 때만 N/A다. 대시보드 `promotion_report`도 이를 소비한다. 세션 권위/체크포인트
      부재·부분 coverage·불완전·손상은 INSUFFICIENT라 PASS 불가. KRX 공식 09:00~15:30 규정과 KIS
      CTCA0903R 전 날짜 개장/휴장 실측으로 2026-06-30..07-22 coverage authority를 생성했다.
      **2026-07-21 운영 반영 완료**: 현재 boot 첫 reconcile 전 입력은 UNKNOWN, 완료 후만 GOOD으로
      승격됨을 확인했다. 잔여는 **정규 개장 전체 구간의 실측 간격으로 bounded-gap 임계 확정**이다.
      원 계약: 분모=확정 KRX 세션표(관측파일 아님 —
      죽은 시간이 100%로 계산되는 함정 차단) · 분자=같은 boot_id·seq+1·Δ≤120s 연속 체크포인트가
      증명한 GOOD 구간만. tri-state(stale/reconcile/order-rtt): UNKNOWN은 분자 0(GOOD 승격 금지). shadow
      무주문 order-rtt는 검증된 attempt=0∧outstanding=0일 때만 N/A-중립. 30s 주기 체크포인트를
      `availability-YYYY-MM-DD.jsonl`(append_dated_jsonl)로. 상세 = [`infra/plan.md`](infra/plan.md).
      선결 3건 중 ①계측 대상=observe 파티션, ②reconcile cycle 완료+blocking/divergence count, ③Shadow
      HALT alert/receipt 소비는 코드·테스트로 종결. 운영 반영은 owner 승인 재기동/LaunchAgent reload 소관.
    - [ ] **상태손상 카운트 = SH-4.5**. heartbeat 스케줄+availability 누적과 supervisor HALT 영속·
      alert는 **2026-07-21 운영 실증으로 종결**. builder ENTRY-없는-EXIT(`closed_trade_builder.py:96`)
      typed diagnostics = SH-5.2 — **경고는 남기되 미집계**가 정확한 서술이다(적대검수 정정: "조용히
      drop"은 부정확). 전부 사후 창 판정 가능(관측일 유실 위험 0)이라 개장 후 배선. 부재 데이터로
      지표 날조 금지.
    - [x] **deny 원장 손실 계측(2026-07-21):** `DenyLedger.record` 실패를 health sidecar와 pending retry,
      단조 counter로 승격했고 promotion은 `TRACKED` 및 손실 counter 0이 아니면 fail-closed한다.
    - **집계 경계(오독 방지)**: `journal_emit_failure_total` 은 **emit 호출 실패**만 센다. ENTRY-없는-EXIT
      가 emit 실패가 **아닌** 원인(파티션 reader span 경계·retention eviction)으로 생기면 두 표면 어느
      쪽도 집계하지 않는 **공유 사각**이다. 또 이 수치는 "손실 거래 수"가 아니라 0/비0 방향성 경보다
      (ENTRY_SNAPSHOT 실패만 실제 거래 소멸 · TRADE_CLOSED=OPEN 고착 · FILL=체결 회계 열화).
  - [x] **리포트 생성기 + 대시보드(2026-07-20):** `promotion_report.py`(a0e6b4a) — gross% adapter·
    정렬 소유(생성기)·Tier 임계 config(owner 값)·None≠PASS·표본부족=INSUFFICIENT·net SSOT·테스트 7.
    대시보드 "Tier-1 승격 판정" 패널(74defe3) — 종합+기준별 verdict·측정만·날조 0. owner 결정 반영
    (cost_cushion 절대값·MDD k 잠정·Tier1 30).
  - 잔여 = 지표 6(안정성)만. Tier-2(실자본)는 config·층화 별도(Phase-6·확장점 명시).
- [x] **SH-7.5 대표님 승인:** 2026-07-30 RD-3.3 인수와 대표님 구현 전환 승인으로 Phase 1 완료·Phase 2
  착수를 확정했다. 이 과거 승인 사실은 Phase 4 자동매매 재개 승인을 뜻하지 않는다.

수치 임계는 데이터가 나온 뒤 유리하게 바꾸지 않는다. 먼저 기준과 변경 규칙을 고정하고 측정한다.
임계 변경은 owner 승인 + 변경 시각·사유 기록 + 변경 이후 표본으로만 재판정한다.

### SH-8 — 개발 루프 가속·판단 계층 (owner 지시 2026-07-21)

owner 문제제기 3건에서 등재. ①"뭐 하나 수정하면 다음날 기다리고, 또 결함 발견하면 또 다음날 —
한 달이 후딱 간다" ②"작업만 하고 plan/phase 기록을 안 한다" ③"내가 일일이 확인 못 하는 부분을
LLM 이 브리핑해달라". 근본 원인은 동일하다 — **수정과 검증 사이에 하루가 끼고, 진척이 손기록에
의존한다.**

- [x] **SH-8.1 오프라인 검증 하네스(2026-07-22 완료):** `scripts/replay_candidates.py` — 저장된 후보를
  현재 코드의 `build_trade_plan` 에 재투입해 4분류(불변/좌표변경/신규차단/신규허용)로 diff. 테스트 4건.
  **첫 사용에서 실결함 검출**: 눌림 앵커가 현재가를 걸치는 존을 버리고 -72.5% 단일선 존을 채택 →
  도달성 게이트가 차단 → 시나리오 소멸(217590 실증). 그 수리의 전후 비교도 이 하네스로 5초에 했다.
  **적용 대상** = 순수함수 계열(시나리오 좌표·랭킹·진입 판정·리스크·사이징). **대상 밖** = 체결·호가·
  세션 경계·외부 데이터 가용성(실장중 필요).
  실증(2026-07-21): 도달성 게이트(dd555aab, 15:39 커밋)를 당일 08:44/11:44 후보 131건에 소급
  적용해 5초 만에 판정 — 병리 3건(-55.2%/-37.1%/-35.4%) 차단·정상 56건 통과·과차단 0.
  적용 대상 = 순수함수 계열(시나리오 좌표·랭킹·진입 판정·리스크·사이징). **대상 밖 = 체결·호가·
  세션 경계가 개입하는 것**(슬리피지·부분체결·장중 타이밍) — 이건 실장중이 필요하다고 명시한다.
- [x] **SH-8.2 개발상황 자동 도출 표면(2026-07-22 완료):** `dashboard/progress_reader.py` +
  `/progress`·`/api/progress`. **손기록 미참조**(plan/PHASES 를 읽지 않음 — 기록 누락이 화면에
  재현되는 것을 구조적으로 차단). 3섹션 = ①계층 11개 실증(코드 규모·테스트 참조수·런타임 산출물·
  최신 mtime·최근 커밋 → 가동/정체/미가동/매핑미정의 판정, 계층→산출물 매핑은 producer `file:line`
  근거 주석 명시) ②자동 검출(호출부 0건 후보 10건·자백형 dead code) ③계측 완결성(원장 필드 채움률).
  검증 = lead 독립 측정값과 일치(07-21 policy_version 0/2 · excursions 1/1 · 07-02·07-13 excursions 0/N).
  **잔여**: `execute`·`risk` 의 "미가동" 판정이 이벤트-조건부 산출물(kill 토글·reconcile 발생시에만
  생성)이라 오독 소지 — 문구 세분화 필요. 자백 키워드 `deferred` 가 정상 용어와 충돌해 241건 오탐.
- [ ] **SH-8.3 로컬 LLM 장마감 브리핑:** 실시간성을 포기하고 로컬 14b 를 **장마감 후 배치**로
  한정한다(실측 근거: M4 에서 판단 1건 57~91초 — 장중 불가). ①당일 매매 복기 ②자가 회고
  ③owner 브리핑(코드 어디가 문제인지·어디서 데이터가 안 들어오는지·무엇을 보완할지).
  SH-8.2 산출 위에 얹는다. **모델 하한 = 14b**(실측: 7b 판단 정확도 1/8 vs 14b 7/8, Fisher p=0.0101).
  **기계적 비교(밴드 안/밖·임계 초과)는 LLM 에 시키지 않고 코드가 계산해 넘긴다** — 14b 도 1/8 틀렸다.
- [ ] **SH-8.4 LLM 판단 계층 (하드웨어 선행):** 진입 파라미터 산출·시나리오 구체화. RTX 3090 24GB
  도착 후 착수. 출력 계약 = **2단계**(도구 루프는 자유형식·최종 수치만 스키마 강제 — 같은 턴에
  둘 다 요구하면 도구 호출이 0으로 붕괴, 실측). 코드가 받을 때 **교차 불변식 검증 필수**
  (action=WAIT ⇒ size_fraction 무시·entry 는 밴드 안·stop 은 계획값 일치, 위반 시 fail-closed).

- [x] **SH-8.5 코스닥 인덱스 일봉 공급 수리(2026-07-22 완료):** 결손 실측 = kosdaq 5거래일 연속
  (마지막 값 07-14 · 292 평일 중 23일 8%) · kospi 19일(7%). 이 결손이 `market_context` 의
  trend/volatility/composite 를 전부 null 로 만들어 "오늘의 판"이 "—" 였다 — **계산 결함이 아니라
  입력 부재.** 근본원인 = `refresh_cache` 가 `d not in cache` 로 재시도 판정하는데 `_fetch_one` 이
  실패도 `None` 으로 반환해 **한 번 실패하면 영구 고착**(주석은 "재시도 가능"이라 잘못 믿고 있었다 —
  두 함수의 가정 불일치). 수리 = `FetchFailed` sentinel(예외·빈 응답 = 실패 → 캐시 안 함) + 최근
  10거래일 창의 기존 None 강제 재시도(마이그레이션 없이 자동 복구·139건 중 10건 전환) +
  `failures` envelope 영속(SH-8.7 이 소비). **잔여**: KRX 실응답 형태 가정(빈 응답=실패)은 미검증 —
  재기동 첫 관측에서 `failures` 필드로 확인.
- [~] **SH-8.6 워치리스트 시세 마크 수리(2026-07-22 부분):** 실측 = 50행 중 47행이 39.8시간 경과
  (이틀 전 종가 표시) · 25행은 `current_price == capture_price`(등록 후 한 번도 마크 안 됨).
  소비 구조(라이브 마크 → EOD 폴백 2단)는 정상 배선돼 있었다. **원인 2건 중 1건만 수리**:
  ②EOD 마크가 장 마감 후 갱신 안 됨 — 정규 스캔 마지막 창이 15:20 마감이라 당일 완료봉을 못 잡고,
  16:10 MEASUREMENT 슬롯은 `watchlist_store` 가 Q6(코호트 오염 방지)로 **구조적 미주입**이라 마크 훅
  자체가 안 돌았다. 수리 = `watch_marks_store` 신설(등록/제거는 여전히 미주입 — Q6 불변식 유지,
  `run_measurement_scan_once` 시그니처에 `watchlist_store` 부재를 테스트가 강제) + `run_scan` 에
  상호배타 `elif` 분기 + read-only `store.load()` 만. 날짜 판정은 provider 층
  `latest_completed_session` 재사용(이원화 0). **미수리 = 원인 ①** 라이브 마크가 프로세스 메모리라
  재기동 시 소실·장중 최신성 미개선(별도 SH 필요). **미검증**: 안전 검수기 불가로 테스트 실행·실
  데이터 시뮬레이션을 lead 가 재현하지 못함(코드 리뷰만 완료) — 검수기 복구 후 재검증 필요.
- [x] **SH-8.7 데이터 사망 검출기(2026-07-22 완료):** owner 문제제기 — *"실시간이 없어진 채로
  남아있는게 너무 많아, 내가 일일이 다 찾아야 하냐"*. 근본 원인 = **정직-실패 규약(`blank_reason`)이
  반만 적용**. `us_market` 은 쓰지만 죽은 경로들은 아무것도 남기지 않아 화면의 "—" 가 "정상적 부재"인지
  "사망"인지 구분 불가. `dashboard/progress_reader.py` 에 `data_health` 섹션 신설(read-only ·
  `/progress` 최상단) — A 신선도 위반(섹션별 근거 기반 임계, 워치리스트 eod_close=33h·라이브 마크는
  producer 의 기존 `current_price_stale` 승계·candidates/sector_rs/intake_funnel 은 producer
  `scan_freshness()` 승계·us_futures=600s) B 결손 연속일(평일만·기본 2일·env
  `DATA_HEALTH_HISTORY_GAP_MIN_DAYS`) C blank_reason 미설정(상단 10섹션 + `market_context` regime
  필드 특칙) D `krx_index_history.py` 의 `failures` envelope(SH-8.5 가 남긴 것 — 이전엔 아무도
  안 읽었다) 소비. 실 저장소 재현(2026-07-22): A=워치리스트 47/50행(39.8h대 경과) B=kosdaq 5거래일
  연속(마지막 값 07-14) C=`candidates.market_context.{kospi,kosdaq}` regime 필드 전부 None 인데
  blank_reason 은 None(SH-8.9 폴백 데몬이 아직 가동 프로세스[PID 14070]에 미적용이라 실제로 계속
  발생 중인 증상 — SH-8.9 항목의 "잔여" 참조) · 위반 0건(오탐 미관측, 임계는 전부 producer 코드
  file:line 근거 또는 파생 evidence). 잔여 위험: 워치리스트/결손-연속일 임계는 KRX 공휴일 캘린더를
  모른다(주말만 제외) — 공휴일 인접 주에는 과탐지 가능(문서화된 한계, 미해소).
- [ ] **SH-8.8 KR 지수선물 실시간:** 코스피200·코스닥150 선물. **신규 기능**(사라진 게 아니라 미구현 —
  코드 심볼 참조 0건 확인). 현재 실시간 선물은 US(ES=F·NQ=F·Yahoo)만 존재. KIS 선물 시세 가용성은
  `scripts/probe_kis_futures.py` 계열로 먼저 판정한 뒤 착수.
- [x] **SH-8.9 시장 레짐 스캔-비의존 폴백(2026-07-22 완료):** owner — *"비어있으면 알아서 채워넣게
  해야하는거 아니야? 봇이 스캔 안하고 나중에 켜지면 그 다음날은 스캔전까지 계속 빈칸으로 있냐?"*.
  근본원인 = `market_context`(코스피/코스닥 trend/vol/composite)의 유일 producer(`build_market_context`)
  가 scan_orchestrator 안에서만 호출돼, 스캔이 안 돈 동안(재기동 직후·야간) 계산할 데이터
  (`index_history_cache_path` 캐시 264봉↑)가 이미 있어도 아무도 계산을 안 시켰다 — 계산 결함이 아니라
  스캔 종속. 수리 = `market_context_builder.refresh_market_context_cache_fallback`(저장된 지수 캐시만
  으로 네트워크 0 재계산·fingerprint 캐시) + 러너 상시 데몬(`_MarketContextFallbackScheduler`, 기동
  즉시 1회 + 300s 폴, env `MARKET_CONTEXT_FALLBACK_SEC`) + `market_context_fallback_path`(SSOT
  `trade/shared/paths.py`, `data/state/market_context_fallback.json`) + `surface_export._read_market_context`
  가 후보 파일에 market_context 가 없을 때만 이 폴백을 조회(**후보 파일 산출 우선 — 스캔 시점 사실이
  캐시 재계산보다 정확**)해 `source.kind="index_cache_fallback"`+계산시각+봉수를 스탬프. 대시보드
  "오늘의 판" 메타 문구가 스캔 산출과 캐시 폴백을 시각적으로 구분(`index.html` mcMeta). 실측(2026-07-22
  scratchpad 복사본): kospi 273봉→trend_state=bull·kosdaq 269봉→trend_state=sideways, blank_reason=None.
  **잔여**: 가동 중 프로세스(PID 14070)는 재기동 전까지 신 데몬 미적용(무접촉 제약 — owner 재기동
  승인 후 반영) · 스캔이 돌았으나 board index bars 만 결손인 경우(전량 null)는 이 폴백이 개입하지
  않음(현재 진단된 결함 클래스 밖 — board_context_provider[pykrx]는 별도 데이터 소스).

- [x] **SH-8.11 지수 소스 KIS 1차 전환(2026-07-22 완료 — SH-8.12 의 첫 조각):** SH-8.5 의 재시도
  로직은 방향이 틀렸다 — **KRX 가 애초에 안 주면 재시도로 못 고친다.** 그래서 소스를 뒤집었다.
  `krx_index_history.py` 에 KIS 1차 fetch(`build_kis_index_fetch_one` — 날짜범위 **1콜**을 메모이즈해
  KRX 의 "날짜당 1콜" 백필비용을 제거) + 실패 시에만 KRX 폴백(`build_kis_then_krx_fetch_one`) +
  출처를 날짜별로 `provenance` envelope(`{date: "kis"|"krx"}`)에 기록. 캐시/재시도/저장 스켈레톤을
  `build_regime_bar_source_from_fetch_one_factory` 로 추출해 KRX전용·KIS+KRX합성이 **단일 소스를
  공유**(이원화 0). `live_providers.build_krx_regime_bar_source` 가 기존 `_shared_quote_client_or_none`
  (P2-5 limiter 공유·자격증명 없으면 None fail-soft)로 KIS client 를 얻어 있으면 KIS 1차, 없으면
  KRX 단독으로 강등. 미래 캘린더일이 "확인된 비거래일"로 고착되는 SH-8.5류 회귀는 KIS 범위조회에
  `max_date` 상한을 구조적으로 강제해 차단. 기존 공개 계약(`build_regime_bar_source`·`refresh_cache`·
  `save_cache`·`load_cache`) 불변 = 기존 23개 테스트 무수정 통과, 신규 6개 추가.
  **검증(lead 재실행)**: `pytest tests/` **12199 passed / 2 skipped / 0 failed** · `ruff check` 통과.
  **실측(에이전트, KIS 콜 총 1회·원본 무접촉 사본)**: 결손 10건 중 5건(20260713/15/16/20/21)을 KIS 가
  메움 — 20260721 close=**753.34** (lead probe 값과 교차 일치). regime 재계산 BEFORE→AFTER:
  kosdaq `vol=None·composite=None` → **`vol='elevated'·composite='bear_elevated'`** (269→274봉),
  kospi 대조군 불변. **owner 가 지적한 "코스닥만 빈칸"이 실제로 해소됐다.**
  **잔여**: ①`KIS_RANGE_CHUNK_CAL_DAYS=120` 은 1콜당 실제 row cap 미확인 상태의 보수값(초과해도
  다음 청크가 이어받아 유실 0, 다만 백필 콜 수가 예상 ≈4회보다 늘 수 있음 — 실측 필요)
  ②`kospi_regime_feed.py` 의 KOSDAQ ISCD "1001·미확인 prior" 주석은 이번에 실측 확정됐으므로 정정
  대상이나 범위 밖(별도 SH) ③가동 중 PID 14070 은 재기동 전까지 미적용.

- [ ] **SH-8.14 실시간 축 전면 정직화 (owner 2026-07-22 지시):** *"봇이 실시간으로 보는게 뭔지 제대로
  확실히 하고 … 봇이 읽는거 확실하게 하자 코스피 코스닥 야간선물 변동성, 미국지수 변동성, 미국 우량
  섹터 (이거도 실시간) 진짜 좀 제대로 실시간으로 하라고"*. 화면의 미장 블록이 `표시 전용(코어 미소비)`
  라벨을 달고 있던 것이 발단 — **표시가 아니라 봇 소비가 본체**다.

  **⛔ 해외 지수선물(ES·NQ) = KIS 불가 확정 — 재조사 금지(2026-07-22, 20+콜 소진)**
  근거 전문 = `scripts/probe_kis_realtime_global.py` docstring. 요약:
  · 심볼은 **정확했다** — KIS 공식 마스터 `ffcode.mst`(`https://new.real.download.dws.co.kr/common/
    master/ffcode.mst.zip`) 대조 결과 `ESU26` = `E-mini S&P500-202609 · exch=CME` 실존.
  · TR·path·파라미터명도 KIS **공식 예제**(`examples_llm/overseas_futureoption/inquire_price`)와 완전 일치.
  · **공식 예제 심볼 `BONU25/BONU26` 조차 `rt_cd=0 "정상처리"` + 유효필드 0개**(빈 응답).
  · 앱키 2종(`KIS_QUOTE_*` 시세전용 · 주 키[계좌 보유]) **둘 다 동일**. 15+ 심볼 × 만기월 4종 시도 →
    응답은 둘뿐: 수용 심볼 = rt_cd=0 + 빈 데이터 · 비수용 = http 500.
  → **API 는 붙는데 데이터를 안 준다** = 계정 측 해외선물 **실시간시세 신청**(거래소별 유료 시세료 —
    해외선물 *거래* 권한과 별개) 미개통. **owner 만 해결 가능**(내가 코드로 뚫을 수 없다).
  → 그때까지 미장 선물은 **Yahoo 유지**. 억지 전환하면 화면이 빈칸이 된다.
  ⛔ **국내 지수선물**도 동일하게 불가 — `FHMIF10000000`+`101W09` 는 `output1`(선물) 이 비고 지수만
    준다. 다만 owner 의 "장중 실제 지수값·마감 후 마감값 유지" 요구는 **실시간 지수로 충족**된다.

- [x] **SH-8.20 대시보드 3화면 불일치 — owner "감시상태 개판" (2026-07-22 · 전수 실측·1건 수리):**
  owner 지적 3건을 실데이터로 전수 추적. 각각 성격이 다르다:
  - [x] **① "미스탬프" = 표시 결함(수리 완료)**: 반사실 오픈 포지션 "전략" 컬럼이 `strategy_id`
        부재를 "미스탬프"로 렌더(`index.html:1617`)하는데, `shadow_perf_reader._open_row`(:361)가
        **오픈 행에 `strategy_id`/`policy_version` 을 안 실었다**(청산 행 `_closed_row`:406 은 실음).
        원장엔 실값이 있는데 표시만 빠졌다. **수리 = `_open_row` 에 두 필드 추가**. 실측 확인:
        002020→`S06_trend_follow`·policy `policy-v1-5e979a…`(스탬프됨) · 012690→`S04_swing_breakout`·
        스탬프됨 · 413630→`S04`·policy None(구코드 진입분). 즉 정책은 실제로 대부분 스탬프돼 있었다.
  - [ ] **② 두 목록이 다른 종목 = 다른 시스템(정상 설계 + 좀비 1건)**: "반사실 오픈 포지션"
        (shadow_book·`positions`)=002020·012690·413630 **체결 포지션** vs "진입 후"(scenario queue·
        `scenarios.entered`)=261520 **SUBMITTED 미체결**. 둘은 다른 것을 추적한다(체결된 반사실
        포지션 vs 미체결 시나리오 상태) — 002020·012690 은 **정상 체결돼** shadow_book 으로 넘어가
        scenario_queue 에서 정상 evict 됨(좀비 아님). **261520 만 진짜 좀비**(현재가 None·SUBMITTED
        고착) = SH-8.18 이 설명하는 종목, 봇 구코드(PID 17012)라 미반영. **잔여**: 화면이 두 목록을
        나란히 놓아 "같은 것의 안 맞는 두 목록"으로 오독됨 — UX 구분 라벨 필요(체결/미체결).
  - [ ] **③ 워치리스트 "감시상태 개판" = 로테이션 5시간 밀림**: 95종목 중 현재가 값있음 71·None 24
        (24종목은 오늘 장중 **한 번도 폴링 안 됨** — EOD마크만·라이브마크 0). age 최소 0~**최대 340분**
        (5.6시간), 대부분 stale. `WatchSweeper`(observe_loop.py:883)는 owner 설계 "60분에 한 바퀴
        로테이션"인데 **실측 340분 = 5바퀴 넘게 밀림**. 원인 후보 = `due_symbols`(:942)의 버스트 캡
        `k=min(3, elapsed/step)` + step 게이팅(`step=interval_sec/n_total`≈38초 > 패스간격 20초라
        대부분 패스 k=0)이 로테이션을 설계보다 훨씬 느리게 함(이론상 11분인데 실측 340분 = 30배).
        세션 게이트는 `True`(장중 정상)라 게이트 문제 아님. **미수리 — 로테이션 속도 로직 수리 필요**
        (SH-8.6 워치마크 수리가 못 잡은 축). 정밀 원인(step 게이팅 vs 큐 재정렬)은 수리 시 확정.

- [~] **SH-8.19 leg2 fire idempotency 가 큐 원장을 우회 — 실거래 중복발주 위험 (2026-07-22 수정 ·
  safety 검수 대기):** SH-8.18 safety 검수가 잠재결함으로 짚었고, owner 가 *"발견하면
  해결해야지 얼렁뚱땅 넘기지 마라 · 내가 안 만들었다고 이 프로젝트 결함이 아니냐"* 고 지시 →
  별건이 아니라 **해결 대상**이다.
  **결함**: `fire_entry`(observe_loop.py:2775)의 double-fire 가드는 `scenario_id_for`→`_side_map`
  으로 큐 레코드를 찾아 `record_fire` idempotency 를 태운다. 그런데 `_side_map` 은
  `records_watching`(=**pre-position only**)에서 빌드된다(observe_loop.py:2691·2702). leg1 발화로
  종목이 `SUBMITTED_LEG1` 이 되면 **pre-position 이 아니라 side_map 에서 빠진다** → leg2 시도 시
  `scenario_id_for=None` → **line 2788 `return True`(발주 진행)로 idempotency 가드를 우회.**
  **영향**: shadow 는 ShadowBook dedup 이 막지만, **live 로 가면 leg2 재발화가 큐에서 안 막힌다**
  (pre-patch 부터 존재 — SH-8.18 이 만든 게 아니나 이 프로젝트 결함). 계획 사다리 2차가 중복 발주될
  수 있다 = 리스크 예산 초과.
  **수정 완료(2026-07-22, 2 hunk)**: ①`scenario_queue.ScenarioQueueStore.records_fireable()` 신설 =
  `_PRE_POSITION | {SUBMITTED_LEG1}`(leg2 는 SUBMITTED_LEG1 에서만 발화 — 전이표). `records_watching`
  (pre-position only) **불변**. ②`observe_loop` side_map 빌드를 `records`(=records_watching) →
  `self._store.records_fireable()` 로 변경. **`_cache`(candidate_view 재투입)는 여전히 records_watching**
  — 물리 분리(fireable 확대가 재투입에 안 샌다).
  **safety-auditor 재검수 결과(2026-07-22)**: **S0 없음 — 승인**. Q1(재투입 double-fire)·Q2(leg1
  오재발화) 반증 성공: SUBMITTED_LEG1 은 `candidates`(fire 루프)에 안 들어가고(재투입 불변), leg1
  재시도가 SUBMITTED_LEG1 에 도달해도 `mark_triggered` 가 불법전이 raise → `fire_entry` except →
  **return False(fail-CLOSED)** = 구 `return True`(fail-OPEN)보다 **안전 강화**. 238 테스트 통과.
  ⚠️ **정직 정정(S3 — lead 자기정정)**: 최초 "leg2 fail-CLOSED 두 번째 방벽 **달성**" 주장은
  **거짓이었다.** 검수가 잡았다 — **현 런타임 leg2 발주(`_submit_ladder_leg2`, order_loop.py:6378)는
  `fire_gate`/`record_fire(LEG2)` 를 아예 안 부른다**(`fire_gate` 는 leg1 에만 배선 — :3570·:4365,
  LEG2 는 order_loop 에 import 조차 안 됨 :110). 즉 큐 방벽은 **store·unit 에서만 참**이고 실제
  leg2 중복은 여전히 `ladder_leg2_markers`(fail-OPEN·마커 유실 시 이중매수) **단독** 방어다.
  이번 수정은 leg1 재시도 축의 안전 강화 + 미래 leg2 배선 대비 **defense-in-depth** 로만 실효.
  **실측**: 261520(SUBMITTED_LEG1) records_fireable 복구(25) · records_watching 24 불변 · 회귀 2건 ·
  전체 12387 통과·lint 통과.

- [~] **SH-8.19b leg2 큐 방벽 런타임 배선 (2026-07-22 배선 완료 · safety 검수 대기):**
  SH-8.19 가 store 층 방벽을 준비했으나 런타임 leg2 발주(`_submit_ladder_leg2`)에 배선 안 됐던 것을
  **실제로 배선**했다(4단): ①`import LEG2` ②`_submit_ladder_leg2` 게이트 체인에 `fire_gate(symbol,
  trig.strategy_id, LEG2)` 추가 — 모든 리스크/노출 게이트 통과 후·마커 persist **직전**(fire-after-risk,
  leg1 :3570 동형), 막히면 `reason="leg2_refire_blocked"` no_submit ③`_tick_ladder` 파라미터 + 두
  leg2 호출(leg2_fill·leg2_early)에 전달 ④`order_tick` 의 `_fire_gate`(leg1 이 쓰던 것) 정의를
  `_tick_ladder` 호출 위로 이동(구 위치가 아래라 UnboundLocalError — 테스트가 잡음) + 전달.
  이제 leg2 재발화가 `ladder_leg2_markers`(fail-OPEN) + **큐 record_fire(fail-CLOSED)** 두 겹으로
  막힌다 — 마커 유실 시에도 큐가 이중매수를 봉쇄.
  ⚠️ **첫 배선(위 4단)은 런타임 no-op 이었다 — safety 검수가 적발(2026-07-22)**: leg2 만
  `trig.strategy_id`("S01_orb")를 넘기는데 side_map 은 **playbook**("INTRADAY_ORB") 키라 항상 miss →
  `fire_entry` 가 "큐 무관"으로 `return True` → leg2 큐 idempotency **한 번도 안 탐**. 내 회귀 테스트가
  `fire_gate` 를 직접 람다로 주입해 **실경로를 우회**한 탓에 통과로 보였다(거짓 실효). owner 지시로
  진짜 해결 = **3건 묶음(하나만 고치면 latent S0 — 정상 leg2 전량 차단)**:
  · **(a) side_map 축 이중 인덱싱**(`observe_loop` side_map 빌더): 각 record 를 `(symbol,playbook)`과
    `(symbol,strategy_id=resolve_strategy(playbook).strategy_id)` **두 키**로 등록 → leg1(playbook)·
    leg2(strategy_id) 둘 다 HIT. 두 문자열 서로소라 충돌 0·leg2 호출부 무변경.
  · **(b) fire_entry leg2-aware**(`observe_loop`): `leg==LEG1` 일 때만 `mark_triggered` 호출. leg2 는
    이미 SUBMITTED_LEG1(발화 완료 지점)이라 mark_triggered 를 부르면 SUBMITTED_LEG1→TRIGGERED **불법
    전이**로 정상 leg2 전량 차단됐다(검수 latent S0). 스킵 후 `record_fire(LEG2)` 직행(SUBMITTED_LEG1
    요구 충족·멱등은 record_fire 첫 줄이라 무관하게 작동).
  · **(c) persist 순서 대칭**(`_submit_ladder_leg2`): fire_gate 호출을 **마커 persist 성공 후·broker
    발주 전**으로 이동. 구 위치(마커 前)면 record_fire 가 큐 SUBMITTED_LEG2 를 먼저 커밋한 뒤 마커
    persist 실패 시 큐만 오염돼 정상 재시도가 영구 차단됐다(검수 S2). fire_gate=False 면 방금 쓴 마커
    롤백+re-persist+no_submit.
  · **(파생) records_fireable 확대**: `+SUBMITTED_LEG1` → `_PRE_POSITION | _SUBMITTED`(LEG1+LEG2).
    E2E 가 잡음 — 첫 leg2 fire 후 SUBMITTED_LEG2 가 side_map 에서 빠지면 재시도가 다시 우회. LEG2 도
    매핑해야 record_fire 멱등이 재시도를 막는다. terminal 만 제외(handoff 는 별도 조회·직교).
  **실경로 E2E(검수 지적 테스트공백 봉합)**: `test_fire_entry_leg2_hits_queue_idempotency_via_
  strategy_id` — leg1 발화→SUBMITTED_LEG1→**strategy_id 축**으로 leg2 fire_entry: 첫 True(SUBMITTED_LEG2
  커밋)·재시도 False(멱등 차단). `fire_gate` stub 이 아니라 **실제 fire_entry→record_fire** 를 구동한다.
  + `test_side_map_indexes_both_playbook_and_strategy_id_axis`(양축 HIT) + fireable 테스트 갱신.
  전체 **12390 통과·lint 통과**. **잔여**: safety-auditor 3건 최종 재검증(진짜 fail-CLOSED·persist 대칭)
  대기 → 통과 후 봇 재기동 일괄 반영. live 무발주(Phase 4)에서 실증.

- [x] **SH-8.20③ 워치 로테이션 5시간 밀림 수정(2026-07-22 완료):** SH-8.20③ 결함(설계 60분인데 실측
  321분)의 근본 = `WatchSweeper.due_symbols`(observe_loop.py:942)의 `k=min(3, int(elapsed/step))` 이
  `step=interval/n`(≈38초) > 패스 주기(≈20초)라 절반 이상 패스가 0종목을 냈다(실측: 첫 66분 200패스
  중 142패스가 0종목). **수정 = 진도 기반 방출**: 사이클 시작 시각·크기·방출누계를 추적해
  "경과비율×사이클크기" 목표 진도에 못 미친 만큼 방출(패스 주기·k=0 반복과 무관하게 interval 완주).
  버스트 캡은 유지(콜 폭증 방지)하되 진도 따라잡기 허용. **실측 시뮬: 321분 → 60분(설계 목표 일치)**.
  회귀 테스트 1건(실제 20초 패스 주기로 전 큐가 interval 안 완주 — 기존 테스트는 25분 큰 스텝이라
  이 결함을 못 잡았다). 전체 통과·lint 통과.

- [~] **SH-8.18 SUBMITTED 좀비 — 시세 폴링이 pre-position only 라 제출 종목이 시세를 잃음
  (2026-07-22 · owner 화면 발견 · safety 검수 통과):**
  owner 화면 "진입 후 3건"(002020·261520·012690)이 **전부 미체결·현재가 빈칸**. 실측 추적 결과:
  · 세 종목 다 `SUBMITTED_LEG1`·`fired_legs=['leg1']` 인데 체결 안 됨(shadow 인데도).
  · 라이브 마크(`data/state/marks.json`): 002020 = 5시간 전(00:02) 멈춤·`stale` · 261520/012690 = 마크
    아예 없음. 같은 파일에 방금 갱신된 종목(005380 등 36개)은 멀쩡 → 관측 루프는 살아있는데 이 셋만 빠짐.
  **근본원인**: 시세 폴링 심볼 집합(`observe_loop.py:1095` `entry_ledger.watching_symbols()`)이
  `ScenarioReloader._records_fn`(=`records_watching` = **pre-position only**)에서 왔다. 종목이
  `SUBMITTED_LEG1` 이 되는 순간 폴링에서 빠짐 → **시세 갱신 정지 → shadow 체결 판정 불가 →
  SUBMITTED 영구 고착(좀비)**. 화면엔 "진입 후"인데 현재가 빈칸. **2026-07-20 스윙-후보이탈 실사고와
  같은 병의 SUBMITTED 판**(그때는 후보이탈만 부분 수리하고 상태-이탈은 안 잡음).
  ⚠️ owner 질문 *"닿았는지 반등했는지"* = **판정 불가가 맞다** — 애초에 장중 시세를 안 받았으니
  진입가 도달 여부를 알 데이터가 없다. lead 최초 "가격 미도달" 단정은 **틀렸다**(현재가 한 점으로 넘겨짚음).
  **수정(2 hunk)**: ①`scenario_queue.ScenarioQueueStore.symbols_live_for_polling()` 신설 —
  `state not in _TERMINAL` 인 모든 레코드의 **심볼만** 반환(pre-position+SUBMITTED+IN_POSITION).
  ②`observe_loop.ScenarioReloader.watching_symbols()`(폴링용)가 `_records_fn`(리로더) 대신 store 의
  새 함수를 **직결** 호출. **리로더 경로(`current()`→`_records_fn`=records_watching)는 불변** —
  재진입 double-fire 방지 유지(두 관심사 물리 분리).
  **실측 증명**: 구 폴링 22종목(SUBMITTED 3종 빠짐) → 신 폴링 25종목(002020·261520·012690 복구),
  리로더는 22 그대로. 회귀 테스트 2건(SUBMITTED 폴링 포함·리로더 제외 · terminal 폴링 제외).
  **safety-auditor 검수 통과(2026-07-22 · SH-8.18)**: **S0 없음**. 적대 검증 5축 전부 accepted —
  ①리로더/재투입 경로(`current()`→`records_watching`) 불변 ②폴링 확대는 `get_snapshot()` 순수
  시세조회에만 닿고 게이트(`candidate_symbols`)·진입 dry-run(`candidates`)·fire 루프는 안 닿음
  (lead 코드 재확인: observe_loop.py:1103-1104 폴링→시세만 · :1124 게이트=candidate_symbols ·
  :1114 no order client) ③`_scn_syms`(2516)는 대시보드 현재가 표시 전용 ④4중 방어는 observe 루프가
  아예 주문 능력 없음(order_loop 소관·폴링 메서드 미참조) ⑤shadow fill 은 별개 경로라 오가격 체결
  없음. **검수가 짚은 잔여 2건은 이 수정이 만든 게 아님**: (S2 잠재) leg2 fire idempotency 가 큐가
  아닌 ShadowBook/order_loop dedup 에 의존 — pre-patch 와 동일(회귀 아님·S5-4 큐 소관) · SUBMITTED
  상태기계 도입은 이 worktree 의 더 넓은 변경이나 double-fire 속성은 보존(SUBMITTED 도 ENTERED 처럼
  `records_watching`·`_PRE_POSITION` 양쪽에서 제외).
  **잔여**: 전체 pytest·봇 재기동 반영 = SH-8.16 완료 후 일괄. **"진입 후" 표시 구분**(제출 vs 체결)은
  별건(아래).
  이 폴링 수정으로 좀비가 풀리면 SUBMITTED→ENTERED 로 자연 전이돼 대부분 해소되나, owner 가 원한
  "제출/체결 화면 구분"은 `surface_export.py:1369`(`records_pending_reconcile` 을 entered 로) 별도 판정 필요.

- [x] **SH-8.17 STRONG breadth 모순 조사 — 거짓 경보(2026-07-22 종결):** lead 가 후보 파일에서
  `provenance.market_regime="STRONG"` vs `market_context.breadth_health=None` 을 "모순"이라 의심했으나
  **파일 스키마 오독이었다.** `build_market_context` 가 만드는 `MarketContext` 에는 `breadth_health`
  필드가 **애초에 없다**(board별 sub-state[kospi/kosdaq]만 담음). breadth 스칼라는 별도로 provenance
  최상위 `market_regime` 에 실린다(`scan_orchestrator.py:683` `market_regime=breadth_health`,
  `:684` `market_context=market_context_dict` — **다른 슬롯**). `mc.get("breadth_health")` 가 None 인
  것은 정상이고, 찾을 위치가 틀렸다.
  **STRONG 은 진짜 산출값이다(로그 실증)**: `market_breadth_regime health=STRONG · ad_ratio=2.132 ·
  members=2650`. **2650 종목 전량 tape** 에서 계산됐고 ad_ratio 2.132 는 SH-8.12-B 가 경고한 30행
  붕괴값(30.0)과 전혀 다르다 — **그 함정은 터지지 않았다.** 시장이 실제로 강세(상승 2:하락 1)여서
  STRONG 이 나온 것.
  **KRX 죽음 ↔ breadth 생존 공존 해소**: 오늘 죽은 `KRX data blocked→KIS fallback` 은 **스캔 종목
  bars 경로**(membership)이고, breadth(등락종목수 2650)는 별개 KRX 엔드포인트라 살아남았다. 즉
  오늘 실제로 빈 것은 board_context(지수+수급) 한 축뿐이고(=SH-8.16 대상), breadth·사이징 레짐은
  살아있었다. **측정 코호트 오염 없음 — 심각도 없음.**

  **✅ 가능 — 미국 지수·섹터 실시간**: KIS 해외주식 `HHDFS00000300` ·
  `/uapi/overseas-price/v1/quotations/price` · `{"AUTH":"","EXCD":"AMS","SYMB":...}` → `output.last`.
  실측 **SPY 748.07 · XLK 180.73**(같은 시각 Yahoo SPY 746.70 과 달라 실시간 반영 확인).
  대상 = 지수 SPY·QQQ·DIA + SPDR 우량섹터 11종(현재 화면의 섹터 로테이션과 같은 구성).
  ⚠️ 14콜/주기라 **TTL 을 축별 분리**(지수 짧게·섹터 길게) — rate-limit 은 앱키 전역·러너와 공유.

  - [x] 8.14-A 미국 지수·섹터 KIS provider + **봇 소비 배선** — **완료(2026-07-22)**.
        producer = `trade/observe/providers/kis_us_realtime.py`(SPY·QQQ·DIA + SPDR 11종) →
        `trade/infra/surface_export.py::_us_realtime_live`(지수 60s·섹터 300s TTL·축별 분리) →
        스냅샷 `us_market.index_live`/`sectors_live` →
        **봇 소비 = `trade/observe/market_context/interpretation_brief.py:94,100`**
        (`실시간_미국지수`·`실시간_미국섹터` 사실 입력) + `_fingerprint` 가 두 축의 관측시각을
        추적(넣고도 지문 누락 시 브리핑이 얼어 "반영 안 됨"이 된다).
        실콜 실증(2026-07-22): 14종목 전량 수신 · SPY 747.93 · QQQ 708.18 · XLK +2.85% ·
        수 초 간격 재조회에서 값 변동(일 캐시 아님).
        ⚠️ **EXCD 는 심볼마다 다르다** — QQQ 만 `NAS`, 나머지 13종 `AMS`(전수 실측).
        `QQQ@AMS` 는 `rt_cd=0` 인데 **전 필드 빈 문자열**이라 rt_cd 만 보면 오독한다.
        진위 2중 검증 = `rsym`(="D"+EXCD+SYMB) 신원 대조 + 심볼별 기대 범위.
        Yahoo 선물은 **KIS 대체 불가 확정**이라 유지하되 소비는 이미 배선돼 있다(`실시간_미국선물`).
  - [x] 8.14-B 대시보드 **가동 PID·코드 신선도** 표시 + 한국 지수 UI 정리 **(완료 2026-07-22)**.
        구현 = `dashboard/ops_reader.py` `runtime` 구획(`/api/ops` 응답) + 운영 탭 "🆔 가동 런타임"
        카드 + `paintKrIndexLive` 전면 재작성(`dashboard/templates/index.html`).
        **신원 1차 출처**: 대시보드 = `os.getpid()`(자기 PID — 자기 자신엔 argv 모듈 대조를 걸지
        않는다. 걸면 uvicorn CLI 기동 시 "내가 내가 아니다"라는 거짓 판정이 난다) · 러너 =
        `.run/trade_runner.pid`. **`ps` 전체 스캔 이름매칭 미사용**(타 프로젝트 오인 방지) — pidfile
        PID 가 살아있어도 argv 가 `-m trade.infra.runner` 가 아니면 기각(PID 재사용 방어).
        **코드 신선도** = 프로세스 기동시각(`ps etime`, 로케일 무관) vs 감시 트리 최신 mtime
        (대시보드=`dashboard/` 템플릿 포함 · 러너=`trade/`+`surface/`) → 기동 후 소스가 바뀌었으면
        `stale=true` + `STALE_CODE` critical 경고 + 카드에 "⚠ 재기동 필요". 실가동 검증에서
        러너 PID 62476 이 실제 stale 로 검출됨(기동 04:25 < 소스 05:44).
        **한국 지수**: 헤드라인 3종만 크게(코스피 종합 6,747.95 · KOSPI200 1,073.39 · 코스닥
        753.34 실측 렌더 확인) + 업종 38행은 상·하위 5칩 요약 + 전체 토글(35행 = 38 − 실측 확인된
        규모지수 3종 `0001·0002·0003`). 관측시각으로 상태를 판정해 라벨한다: 실시간 갱신 중 /
        갱신 중단(휴장 vs 피드중단은 대시보드가 구분 못 함을 명시) / 마감 동시호가 / 장 마감 —
        종가 유지 / 장 시작 전. 세션 경계는 `trade/shared/market_session.py` 상수를 따르고
        **표시 라벨 전용**(매매 게이트 복제 아님). 선물 축은 미배선 사유를 그대로 표기.
        검증 = `tests/unit/test_ops_reader.py` +8건(etime 3형식·자기 PID·stale 양/음성·pidfile
        부재·타 프로세스 기각·라우트 계약) · 전체 `12337 passed, 2 skipped` · ruff 통과.

- [~] **SH-8.13 코스닥 레짐 피드 사망 — env 한 줄 오타 (2026-07-22 발견·수리·검증 · 잔여=부팅 배선):**
  `env/trade.env` 90 행에서 `KOSDAQ_INDEX_ISCD=1001` 이 **앞 변수와 같은 줄에 붙어 있어** 파서가
  읽지 못한다. 실측: `load_env('env/trade.env').get('KOSDAQ_INDEX_ISCD')` → **`None`**.
  결과 = `kosdaq_index_iscd=None` → KOSDAQ regime feed 미구성 → **board 라우팅이 코스피로 폴백**
  → **코스닥 종목이 코스피 레짐으로 판정되고 있다.** 코드는 정상이고 env 표기만 깨졌다.
  **이것이 SH-8.11 과 같은 병이다**(§N① 생산자만 살고 소비자가 죽음): SH-8.11 이 코스닥 지수
  데이터를 복구했으나 그 데이터를 소비할 피드가 켜져 있지 않았다. ISCD "1001" 은 이제 실측
  확정이므로(위 SH-8.11) 남은 것은 표기 수리뿐이다.
  **수리 = 그 줄을 개행으로 분리**(1줄 변경) — **owner 가 직접 수행(2026-07-22)**.
  **검증(lead)**: `scripts/audit_env_contract.py` → 선언 키 47개 · **미파싱 0 · 다중선언 0**
  (수리 전 46개/미파싱 1/다중선언 1). 봇 재기동으로 발효 완료(PID 62476, shadow·주문 0 유지).
  **재발 방지 = `scripts/audit_env_contract.py` 신설**(선언 키가 실제로 파싱되는지 감사 · 값은 어떤
  경로로도 출력 안 함 — 비밀 red line). 회귀 테스트 6건(`tests/unit/test_env_contract_audit.py`)으로
  도구 자체의 거짓 통과를 막았다: 붙은 키 검출 · 정상 파일 통과 · **값 안의 `KEY=` 문자열은 거짓
  양성 아님**(최초 구현이 2건이라 보고했으나 1건은 URL 쿼리스트링 오인이었다 — 그 실수를 테스트로
  고정) · 주석/빈줄 무시 · 없는 파일 실패 · **출력에 값 미포함**.
  **잔여**: 이 감사를 **부팅 시퀀스에 배선**하는 것(지금은 수동 실행 도구다). 조용히 None 이 되어
  기능이 통째로 꺼지는 클래스를 부팅에서 잡으려면 `TraderEnvGuard` 합류가 필요하다 — 미착수.

- [ ] **SH-8.12 KRX → KIS 전면 전환 (owner 2026-07-22 지시):** *"krx가 하고있는거 kis로 대체할수있는거
  전부 대체하자 실시간으로 파악가능하게"*. KRX 는 스크래핑(pykrx/MDC 로그인) 의존이라 **코스닥 지수를
  5거래일 연속 못 줬고**(SH-8.5), 같은 시각 KIS 는 정상 반환했다. 역할 7종 전부 **KIS 가 응답한다는
  것**을 실응답으로 확정(`scripts/probe_kis_krx_replacement.py` — 역할당 1콜·2026-07-22).

  ⚠️ **정정(2026-07-22, lead 자기정정)**: 최초 이 표를 "7종 전부 대체 가능"으로 적은 것은 **부정확**
  했다. probe 가 판정한 것은 *"KIS 가 rt_cd=0 로 응답하는가"* 뿐이고, *"소비자 계약을 만족하는가"*는
  보지 않았다. 실제로 breadth 는 **응답하지만 대체하면 안 된다**(아래 표 참조). API 응답 가능성과
  대체 가능성은 다른 질문이다 — 이 구분을 흐린 채로 두면 다음 세션이 표를 믿고 봇을 망가뜨린다.

  | KRX 역할 | 현재 provider | KIS TR | 실응답 |
  |---|---|---|---|
  | 지수 일봉(regime) | `krx_index_history`·`krx_board_context` | `FHKUP03500100` | output2 5행·코스닥 753.34 |
  | 실시간 지수 | `krx_board_context` | `FHMIF10000000` | output2 종합 6747.95 |
  | 섹터(업종) 시세 | `krx_sector`·`sector_rs` | `FHPUP02140000` | output1 정상 |
  | 등락률 순위 | ⛔ **breadth 대체 불가** — 실시간 seed 전용 | `FHPST01700000` | output 30행 |
  | 거래량 순위 | ⛔ **universe 대체 불가** — 실시간 seed 전용 | `FHPST01710000` | output 30행 |
  | 종목별 투자자(수급) | `krx_investor_flow`·`supply_flow` | `FHKST01010900` | output 30행·20260721 |
  | 공매도 **거래** | ⛔ **잔고 대체 불가** — 다른 지표(아래 8.12-A) | `FHPST04830000` | output1 정상 |
  | 코스닥 실시간 | `krx_board_context` | `FHPUP02140000` + `ISCD=1001` | **753.34**(2026-07-22 실측) |

  **KIS 1차 · KRX 폴백**으로 뒤집는다(KRX 삭제 아님 — 이중화 유지). SH-8.11(지수)이 첫 조각이다.
  ⚠️ KIS rate-limit 은 앱키 단위 프로세스 전역(EGW00201)이라 **전환 시 콜 예산 재계산 필수**(SH-2.5 합류).

  - [x] **8.12-B 순위 TR = 대체 아님 · 실시간 seed 로 추가(2026-07-22 완료)**: 30행 상한을 판정한
    결과 **(b) 보완**이었다. 근거는 소비자의 기대 카디널리티가 30행과 차원이 다르다는 것:
    · **universe** — `fetch_universe` 는 시장 전체를 주고 `run_scan` 이 시총 1000억·거래대금 50억으로
      **걸러 쓴다**. 입력이 전체여야 필터가 의미를 갖는다. 30행으로 갈면 거래 유니버스가 30종목이 된다.
    · **breadth** — 더 위험하다. `krx_breadth_provider` 는 명시적으로 전체 tape 를 요구한다(*"a narrow
      rally is precisely 'the index rises while most of the ~2700 names fall'"*). 등락률 순위 상위 30 은
      **정의상 전부 advance** 라 `adv=30·dec=0 → ad_ratio=30.0 ≥ ad_strong(2.0) → health="STRONG" 영구
      고정`. 게다가 `min_members=20` 이라 표본부족 가드(<20→None)에 **안 걸린다** = fail-loud 없는
      조용한 거짓값. 측정 대상(등락)으로 정렬한 표본을 그 등락의 모집단 통계로 쓰는 selection bias.
    · **(a) 페이징 불가** — `KisReadOnlyClient.query` 는 `params` 만 전달하고 `transport.request` 에
      `tr_cont` 가 없으며 응답 헤더도 노출 안 한다. (KIS API 자체의 페이징 지원 여부는 **미확인**.)
    **산출** = `trade/observe/providers/kis_ranking.py` 신규(`fetch_volume_rank`·`fetch_fluctuation_rank`
    ·`realtime_seed_symbols`·`parse_rank_rows`, 각 1콜). 배선 지점 = `scan_orchestrator` seed seam —
    seed 는 universe/quality/scouts/ranked/reject 모집단에 **섞이지 않아** 측정 무결을 지키면서 실시간
    축만 얹는다(순위 TR 은 장중 실시간이라 완료봉 계약과 다르므로 이 경계 유지가 look-ahead 방지 전제).
    판정 근거를 주석이 아니라 **실행되는 테스트**(`TestBreadthReplacementIsUnsafe`)로 고정 — 같은 날
    데이터로 전체 tape=WEAK vs 상위30행=STRONG 을 수치로 잠갔다.
    **미확인**: 순위 응답의 가격·거래량·등락률·순위번호 **필드명 전부**(티커·종목명만 실측). 수치
    필드가 필요해지면 probe 선행 필수 — 지금 배선은 티커만 쓰므로 추측 없이 완결된다.
    **잔여**: 순위 2콜이 **INTRADAY_HOT 스캔마다** 추가된다 → 앱키 전역 예산 합산(SH-2.5).

  - [x] **8.12-A 수급 = 대체 완료 · 공매도 = 다른 지표라 대체 불가(2026-07-22)**:
    · **수급** — KRX pykrx 순매수 **거래대금** ↔ KIS `frgn/orgn_ntby_tr_pbmn` = **동일 지표**라 대체.
      산출 `trade/observe/providers/kis_supply_short_providers.py`
      (`build_kis_krx_supply_flow_provider(cache_dir, client, krx_provider, **kw)` → `SupplyFlowProvider`
      seam 만족). ⚠️ 지수(SH-8.11)와 **의도적으로 다른 점**: 지수는 종가라 날짜별로 소스를 섞어도
      무해하지만, 수급은 **KRX=원 · KIS=백만원** 이라 한 시계열에 섞으면 `accelerating` 판정이 스케일
      점프로 오염된다 → 폴백을 **심볼 단위 전면 전환**으로 만들고 회귀 테스트로 잠갔다
      (`test_fallback_series_is_never_mixed_across_sources`).
    · **공매도** — ⛔ **이름만 같고 다른 지표**다. KRX `get_shorting_balance_by_date` = **잔고**
      (미상환/상장주식수 %) vs KIS `daily-short-sale` = **거래**(체결량/거래량 %). `compute_short_signal`
      은 비중 급감을 *"커버=스퀴즈 연료"* 로 읽는데(`short_interest.py:15-17`), **거래** 비중 감소는
      커버가 아니라 신규 유입 감소일 뿐이라 잔고는 그대로일 수 있다 → 잔고 seam(`get_short_balances`)에
      **끼우지 않았다**. 잔고의 유일 소스는 `KrxShortInterestProvider` 로 유지. KIS 에 공매도 *잔고*
      TR 이 있는지는 **미확인**.
      단 KIS 강점은 실재한다 — KRX 잔고는 공시지연 **T+6** 인데 KIS 거래는 **당일 행**을 준다
      (owner "실시간으로 파악가능하게"에 해당) → 별도 타입 `ShortSaleDay`·별도 메서드
      `get_short_sale_days` 로 살려뒀다. **소비자 배선은 8.12-D 에서도 의도적으로 하지 않았다** —
      잔고 seam 에 끼우면 지표 의미가 뒤바뀌므로, 이 축은 "새 신호를 어디에 쓸지"라는 **전략 판정**
      (owner/strategy 소관)이 선행해야 한다. 미배선 사유가 이 줄에 명시돼 있으므로 dead code 가
      아니라 **판정 대기 자산**이다.
    **미확인**: `_tr_pbmn` 단위 백만원은 **실측 대조 추론**(1,943,936주 × 259,000원 = 503,479백만원 vs
    필드 500,751 — 평균단가 차 범위 내 정합). KIS 공식 문서 단위 표기 미확인. 계약상 무해(절대 임계
    없음·시리즈 내 상대크기만 사용)하나 docstring 에 명시.

  - [x] **8.12-C 실시간 지수·섹터 + 코스닥 파라미터 확정(2026-07-22)**:
    산출 `trade/observe/providers/kis_index_realtime.py`(`KisIndexRealtimeProvider.get_index/get_sectors`,
    `IndexSnapshot(quotes, fetched_at_utc, source, blank_reason)`). **불변식(테스트 강제)**:
    `bool(quotes) == (fetched_at_utc is not None) == (blank_reason is None)`. 조회 실패 시 마지막 성공
    스냅샷을 **그때의 `fetched_at_utc` 그대로** 반환한다 — 현재시각으로 갱신하면 옛 값이 방금 값으로
    위장되고 **그게 owner 가 지적한 바로 그 결함**이다.
    · **코스닥 실시간 확정(lead probe, `scripts/probe_kis_kosdaq_realtime.py`)**: `FHPUP02140000` +
      `FID_INPUT_ISCD=1001` → **753.34**. `FID_MRKT_CLS_CODE` 는 K/Q 무관(ISCD 가 결정)이고 **생략하면
      `OPSQ2001` 오류**라 필수. 판별법 = **지수 레벨 범위**(코스닥 700~900 vs 코스피 6000대) — KIS 는
      틀린 파라미터에도 rt_cd=0 으로 그럴듯한 값을 주는 전례가 있어 rt_cd 만으로 판정하면 코스피 값을
      코스닥이라 믿는 사고가 난다. 값 자체로 진위를 갈랐다.
    · ~~⛔ **`krx_sector` 는 대체 불가**~~ **판정 번복(SH-8.15, 2026-07-22)**: 이 TR 이 종목→업종
      매핑을 안 준다는 것은 맞았으나, 거기서 *"그러므로 분류 축은 KRX 가 계속 필요"* 로 간 것이
      **틀렸다** — 조사 범위를 이 TR 하나로 좁힌 결과였다. KIS 는 그 매핑을 **마스터 파일**로
      배포하고 있었다(`{kospi,kosdaq}_code.mst.zip` · 로그인·API 콜 0). taxonomy 일치 "미확인"도
      해소 — 마스터 업종코드와 `bstp_cls_code` 는 **같은 체계**다(코드 join, 이름 join 아님).
      → SH-8.15 로 교체 완료.
    **미확인**: 하락일 부호(상승일 `sign=2` 만 관측) — 원본 `bstp_nmix_prdy_vrss` 가 음수인지 절대값인지
    미확인이라 `abs()` 후 `prdy_vrss_sign` 으로만 부호 판정하고 **원본이 어느 쪽이어도 결과 동일**함을
    파라미터화 테스트로 증명. 미지 부호코드는 0 강등이 아니라 행 폐기.
    **주석 정정(§8)**: `surface_export.py` 가 `FHMIF10000000` 이 "코스피·**코스닥**·KOSPI200"을 준다고
    적었으나 실덤프상 **거짓**(코스피·KOSPI200 뿐) → 정정.

  - [x] **8.12-D 배선 통합 — 소비자까지 연결(2026-07-22 완료)**: 위 A/B/C 는 provider 만 만들었고
    **호출부가 0개**였다. 이 저장소의 반복 실사고(생산자만 만들고 소비자를 재배선하지 않아 봇이 죽은
    소스를 계속 읽음)를 재생산하지 않도록 세 축 전부 실소비 경로를 붙였다.
    · **수급** — `build_supply_flow_provider(settings, *, client)` 가 KIS 1차 합성 provider 를 조립하고
      `_build_krx_flow_providers` 가 공유 quote client(P2-5 limiter)를 흘린다. KIS 가 1차라 **KRX MDC
      로그인 실패에도 수급이 살아남는다**(게이트 분리 — 공매도 **잔고**는 KIS 대체재가 없어 KRX 인증
      필수 그대로). KIS 자격증명 부재 = KRX 단독 fail-soft 강등(구 거동 회귀 0).
    · **실시간 지수** — `surface_export._kr_index_live`(60s TTL·모듈 싱글턴·3콜) → 스냅샷
      `kr_index_live` → 대시보드 판독층 + **`interpretation_brief` 의 `실시간_국장지수` = 봇 실소비**
      (표시 전용 아님). 코스닥 종합도 함께 배선(`fetch_kosdaq_index`). 컨테이너 배치가 미확인이라
      `output1` → `output2` 의 `종합` 행 순으로 **둘 다 보고**, 없으면 값을 지어내지 않고 blank_reason.
    · **실시간 seed** — `_build_realtime_seed_symbols`(INTRADAY_HOT·KR 전용 2콜) → `run_scan` 의
      `realtime_seed_symbols` → seed lane. **universe/breadth 대체 아님**을 배선 층에서도 유지하고,
      seed 유무로 두 번 스캔해 universe 후보·rank·engine_votes·reject 모집단이 **불변**임을 대조하는
      테스트로 잠갔다(소스 문자열 검사 아닌 거동 대조).
    · **provenance 정직성** — seed 태그를 소스별로 분리(`REALTIME_SEED_TAG` 신설). 합쳤다면 워치리스트에
      등록된 적 없는 종목이 `scenario_intake` 에서 origin="watchlist" 로 보고돼 lane 축이 거짓이 된다.
      소비자 3곳(`candidate_writer` top_n 가산 슬롯 · `tag_verdict` forward 모집단 제외 ·
      `scenario_intake` lane)을 `SEED_PROVENANCE_TAGS` SSOT 로 재배선했다.
    · **관측 표면** — `supply_flow_systemic_failure` back-stop 신설(두 소스 동시 전멸 시만 trip ·
      `blank_reasons`/`provenance` 동반). 같은 결함 클래스인 **공매도 잔고 축도 함께** 닫고
      (`short_interest_systemic_failure`), 다음 축에서 재발하지 않도록 **클래스 가드 테스트**로 잠갔다
      (`had_systemic_failure` 를 계산하는 provider 8종 전부 back-stop 보유 강제).
    **잔여**: ①`kr_index_live` 는 스냅샷·해석 입력까지 배선됐고 **대시보드 화면 렌더는 미배선**
    (`templates/index.html` 은 타 작업자 dirty — 데이터는 이미 흐르므로 표시만 남음)
    ②KRX 인증 실패 시에도 수급이 살아나는 경로는 **라이브 미검증**(유닛만).

  - [x] **8.15 종목→업종 분류 = KIS 마스터 파일로 교체(2026-07-22 완료 · 8.12-C 판정 번복)**:
    실사고 — 2026-07-21 21:00 `runner_krx_mdc_login_failed`(JSONDecodeError) → `sector_rs lookup for
    session skipped (fail-soft): '지수명'` → **섹터 축을 쓰는 전략이 눈이 먼 채 스캔이 돌았다**.
    owner: *"etf상품이나 그런거 조사해서 직접 종목들 섹터별로 구축하면되는거 아니야? kis로?"* →
    ETF 를 볼 것도 없이 KIS 가 **마스터 파일**로 직접 배포 중이었다 → *"교체 진행해 한글로 직접변환까지"*.
    **산출** = `trade/observe/providers/kis_sector_master.py` 신규(마스터 다운로드·파싱·업종명 스윕·
    일 캐시) + `krx_sector.apply_kis_sector_taxonomy`(오버레이) + `live_providers.build_kis_sector_taxonomy`.
    **KIS 1차 · KRX 폴백**(삭제 아님 — 이중화 유지). 소비자(`SectorRsLookup`) 무수정.
    · **⚠️ 파싱은 바이트 기준** — KIS 공식 파서는 *cp949 디코드 문자열*에서 `row[-228:]` 을 자르는데
      한글이 2바이트→1글자라 줄 길이가 종목마다 변한다(디코드 후 281~284자). 꼬리 실측 =
      KOSPI **227** · KOSDAQ **221**(공식 파서의 228/222 아님). 테스트 픽스처를 실제 바이트
      레이아웃으로 만들어 이 결함 클래스를 잠갔다(문자열 픽스처면 그대로 통과한다).
    · **RS 그룹핑 축 = 중분류 우선·대분류 폴백**(실측으로 확정, 착수안의 대분류에서 정정). 대분류만
      쓰면 코스피 `제조` 61% · 코스닥 `1009` 72% 가 한 그룹 → 그 그룹의 cap-weighted return 이 곧
      시장 수익률이라 **RS 가 0 으로 붕괴**한다. 중분류로 가면 그룹 11/7종 → 24/19종, 최대그룹
      61%/72% → 13%/20%, 코스닥 한글명 26.5% → **98.2%**. 커버리지(분류 종목수)는 동일.
    · **실측 커버리지** — KOSPI 915/915(100.0%) · KOSDAQ 1529/1557(98.2%) · 합계 2472 종목.
      한글명 미해석 = 코스닥 `1010` 1종(28종목) — 업종지수 TR 이 이 코드의 이름을 발행하지 않아
      (파라미터 그리드 24조합·344코드 수집에서 부재) **코드값을 그대로 노출**하고 '이름 미확인'
      표기. 날조 금지.
    · **콜 예산** — 마스터 = 무인증 정적 zip 2개(일 1회 · rate-limit 무관). 업종명 스윕 = 인증
      10콜(일 1회 · 기존 `_shared_quote_client_or_none` 재사용으로 가동 러너와 토큰/스로틀 공유).
      캐시 신선하면 스캔당 **0콜**. 실패 시 마지막 성공본을 **그 취득 시각 그대로** 사용.
    **잔여(소유 = SH-8.12 후속)**: 섹터 RS 의 **수치 축**(등락률·시가총액)은 여전히 KRX 분류
    프레임이 유일 소스다 — 즉 KRX MDC 가 죽으면 분류는 살아도 RS 는 여전히 못 만든다. 이번 교체는
    taxonomy 축 한정이며, 수치 축 KIS 화(벌크 시세 필드 실측 선행 필요)는 미착수. 또한 실사고의
    직접 트리거였던 **캘린더 anchor**(`krx_bar_provider._default_calendar_fn` = pykrx MDC)도 별개
    축으로 미교체.

상세: [`strategy/plan.md`](strategy/plan.md)(8.1 대상 함수)·[`surface/plan.md`](surface/plan.md)(8.2·8.3)·
[`observe/plan.md`](observe/plan.md)(8.5·8.7·8.8).

### SH-9 — aibrain 이식 신호·데이터 확장 (owner 지시 2026-07-26 — aibrain 매매지식 전수 인벤토리 후 채택)

> **출처 = aibrain `domains/invest/{stocks,crypto}` 전수 조사(3-병렬 read-only) + `trade/` 실코드 grep 대조.**
> 이미 코드에 있는 것(A1 눌림목 `n_engine`·A2 `Signal` 계약·Minervini/CAN SLIM/Piotroski/RS/Connors RSI2·
> 투자자별 수급 `foreign_member_trend`/`supply_flow`)은 재추천 제외. 아래는 `trade/` grep **0건으로 확정된
> 미배선 gap**만 등재한다.
> **공통 불변식(crypto research 자체 경고 — `sentiment_macro.md:19·138`·`onchain_signals.md:181`):** 이 신호들은
> 전부 **standalone 발화 금지**, 반드시 가격액션과 AND 결합한다(단독 발화 = 정밀 봇 열화). 하드블록 아닌
> **소프트 가중치**로만 배선한다([[feedback-soft-gate-philosophy-20260613]]). shadow=표본 수집기이므로 신규 신호
> 추가는 Phase 1 적합(한도 완화·would-halt 마킹 유지) — SH-2.2 형제 축이며, family 비움 원칙(원칙 G)대로
> **forward edge 측정 전 랭킹 직접 가중 금지**.

- [ ] **SH-9.1 틱 오더플로 신호층 (CVD·OBI·absorption·sweep+흡수 컨펌):** 진입 정밀도 최대 엣지 —
      스윙-스윕이 진짜 반전(absorption)인지 지속인지를 틱·호가로 확인. KIS 틱/`intstock` 호가 depth 로
      구현 가능. **⚠️ 재이식 성격**: `OFI/OBI` 는 V2 feature catalog 에 존재(`docs/v2_migration/07_completeness_audit.md:68`)
      하나 V3 `trade/` 엔 미배선(grep 0건) — 완전 신규가 아니라 V3 재작성 때 누락된 재이식 후보다. 소유 =
      observe(틱·호가 데이터 SSOT)+strategy(신호). 최중량 인프라(실시간 틱 파이프)라 **콜예산·지연 실측 선행**.
      검증 게이트 = 표본 축적 + 백테스트 + scanner-side deep-review. 상세 계약 = `strategy/plan.md` §SH-9.
- [ ] **SH-9.2 저비용 메타패턴 묶음 (기존 엔진 위 얇은 층):** 신규 데이터원 없이 기존 봉·엔진 재사용 —
      ①Al Brooks Second Entry(1차 실패→2차 진입, `last_signal_failed` 플래그+N봉 창) ②TD Sequential 9-13
      (탈진 카운팅 · 돌파엔진과 비상관 → 평균회귀 커버) ③divergence+failure-swing 모듈(`rsi` 는 있으나
      다이버전스 신호 부재 · 공유 primitive 로 1회 구현) ④anchored-VWAP(`reclaim` 존재 · 이벤트앵커 변형만)
      ⑤naked-POC magnet/LVN(supply 존 존재 · 미검증POC 타겟 기전만) ⑥event-blackout 게이트(FOMC/CPI +
      **KR 고유** 옵션만기·MSCI 리밸·실적시즌 = 순수 리스크감소) ⑦일목 가격론 V/N/E+Fib 1.618 타겟 투영
      (구조기반 TP). 각 항목 개별 SH-9.2x 로 분할·개별 백테스트 게이트. 소유 = `strategy/plan.md` §SH-9.
- [ ] **SH-9.3 MOTIE 수출입 동향 선행 데이터:** 산업부 월간 품목별 수출액 = 수출섹터(반도체·이차전지·자동차)
      실적 공식 선행지표 · 무료·공식 · 개인 활용률 낮음. `trade/` grep 0건(확정 부재). **AB-0004(DART·ECOS
      외부 데이터)와 동일 축** — aibrain `market-data-edges.md:11-14` 캐리 후보. 검증 게이트 = **24개월 보도자료
      ↔ 섹터지수 상관 백테스트(release-date PIT, look-ahead-safe)** → 유의 시에만 PIPELINE Inputs 의
      섹터 soft-weight 로 배선(하드게이트 금지). 소유 = observe(데이터 fetch)+strategy(섹터 틸트). Phase 밖
      알파라 착수는 owner 우선순위 판단 후.
- [ ] **SH-9.4 tech-debt 위생 툴 게이트 (S7 청산 게이트):** deep-review 의 `audit` focus 렌즈
      (differential·variant_analysis·fp_check·consumer_wiring·inert_claim)는 **배선 완료**(2026-07-26, 무의존).
      잔여 = 툴 기반 인벤토리(`vulture` dead-code·`pip-audit` 의존 취약·`madge` 순환의존) — **의존성 설치는
      owner 승인 게이트**(보안 규칙: 의존성 설치 명시 승인 없이 금지). 승인 시 S7 청산 게이트로 배선. 소유 =
      `infra/plan.md` §SH-9.4.

> **owner 결정 필요분(SH-9):** ①착수 순서·Phase 편입 시점(신호 확장 병행 vs Phase 1 완료 후) ②SH-9.1 틱
> 파이프 인프라 투자 여부(최중량) ③SH-9.4 위생 툴 3종 의존성 설치 승인. 나머지 설계·백테스트는 lead 몫.

상세: [`strategy/plan.md`](strategy/plan.md)(SH-9.1·9.2 신호 계약)·[`observe/plan.md`](observe/plan.md)
(SH-9.1 틱·호가 데이터·9.3 MOTIE)·[`infra/plan.md`](infra/plan.md)(SH-9.4 위생 툴).

### SH-10 — 장외 관리·체결 차단 (자정 오청산 실사고 수리 2026-08-03)

**실사고**: 러너 상시 가동(RD-8.3 앱=봇) 후 첫 주말, 2026-08-03(월) 00:01 KST 장 마감 중에 shadow
유일 보유 439960 이 `TIME_STOP` 으로 합성 청산됐다(체결가 = 금요일 동결 종가 14,730). 같은 서명이
2026-07-28 00:00 KST(332570)에도 있었다(당시 미발견). 근본 원인 3중: ①KIS 는 닫힌 장에도 동결 종가를
finite 로 응답 ②bars_held 원천(seen_trading_dates)이 달력 날짜라 자정마다 유령 거래일 가산(원장 실측:
토 23:21 bars=2 → 일 00:00 bars=3 → 월 00:01 bars=4 = SWING stall 4 도달) ③관리 패스가 세션 무관 가동
("보호 경로는 session 무관" 구 doctrine 이 닫힌 장에는 성립하지 않음 — 실계좌는 장외 체결 자체가 불가).

- [x] **SH-10.1 세션 술어**: `is_kr_manage_session`(거래일 09:00–15:40 KST·휴장 달력 주입) 신설 —
      진입 술어의 상위집합(마감 동시호가 + 마감 print 관측 마진 포함). `KR_MANAGE_SESSION_END` SSOT.
- [x] **SH-10.2 shadow 게이트 2겹**: observe `_run_shadow_step` 조기 반환(장외 = step 전체 무위) +
      `ShadowBook.consider_manage_key` 최상단 게이트(state 소유자 최후 방어·유령 거래일 가산 원천 차단).
      operator manual_exit 드레인도 장외엔 마커 미소비(다음 세션 실가격 집행 유예).
- [x] **SH-10.3 live 봉 집계 게이트**: order_loop `seen.add` 를 같은 술어로 게이트(집합 비면
      bars_held=None HOLD). 검증 = 신규 회귀 테스트(자정 재현·주말 무가산·휴장 달력·경계 산술) +
      전체 13,372 passed·ruff 클린.
- [x] **SH-10.4 상태 수술**: 439960 원복(평단 14,365×6·스톱 13,486.5·seen={2026-07-28}) + book equity
      되돌림(-151,463.69·당일 실현 0) + 원장 CORRECTION 4건(무효 이벤트 supersede — build_closed_trades
      OPEN 재조립 검증). 백업 = 세션 스크래치 sh9_backup/.
- [x] **SH-10.6 적대검수 S2 2건 수리(opus REFUTE → lead 실코드 확정 → 같은 날 수리)**:
      ①operator manual_exit 드레인이 폴링 루프보다 앞이라 재개장 첫 패스가 **직전 세션 종가**로
      집행(갭 무시) → 드레인을 `_drain_operator_exits` 모듈 함수로 분리하고 집행 직전 심볼 실폴링
      (실패 시 last_seen 폴백·가격 전무면 스킵 = 날조 금지 계약 유지) ②장외에 동결된 `blind_since`
      가 재개장 첫 패스에서 주말 벽시계(~65h)를 세션-blind 로 오독해 stale-flatten 날조 가능 →
      `note_manage_window` 닫힘→열림 전이 재앵커(재시작 prev=None 도 전이 취급). 회귀 테스트 4건 +
      낡은 주석 4곳 정정(observe "session 무관"·close_confirm 상한·"2겹" 과장·"장외 가격 동결" 전제
      — 실제 근거 = "정규장만 거래" 정책, NXT 시간외·단일가 print 는 실존) + 술어 내 달력 조회
      예외 fail-soft(예외 달력 주입 시 세션 전체 스톱 관리 침묵사 차단) + 데스크 "당일 실현손익"
      라벨 날짜-인지 전환. 검증 = 13,376 passed·ruff 클린·재기동 후 원장 불변 실관찰.
- [x] **SH-10.7 safety 감사 후속 수리(같은 날)**: ①🔴E2 — 원복 포지션의 미래 **정상** 청산이
      무효화된 옛 TRADE_CLOSED 와 같은 event_id 를 재생성해 CORRECTION 에 영구 삼켜지는 시한부
      충돌 → id 에 exit leg 포함(emit 3곳 전수·replay-dedup 보존·재현 테스트로 CLOSED 조립 확인)
      ②A1 — flatten 창 20분화로 깨진 "단타는 그날 정리" 보증 → 이월 단타 다음 세션 첫 priced
      패스 catch-up flatten(당일분·스윙 무접촉 테스트) ③B1 — 평일 공휴일 구멍(KIS 달력 paper 키
      영구 모름 → 요일 폴백) → KIS+XKRX 합성 달력(`CompositeTradingDayCalendar`, observe·order 양쪽
      배선·예외=모름 강등) ④낡은 주석 2곳(order_loop 달력 용도·evict 유일 예외 명시).
      검증 = 13,382 passed·ruff 클린. **원장 각주(E6): CORRECTION 4건의 payload reason 은 "SH-9"로
      영속됨(작업 중 ID 재부여 — 원장은 불변이라 원장 검색 시 SH-9 로 찾을 것).**
- [ ] **SH-10.5 잔여**: ①live order_loop 관리루프 전면 세션 게이트(현재 봉 집계만 게이트 — 장외
      보호 SELL 제출 시도는 브로커 거부지만 **핵심 비용은 shadow[장외 무위]/live[장외 제출 시도]
      파리티 파괴**(shadow prior 가 live 를 예측 못 함) + 거부 응답의 unknown/reconcile 경로 오염·
      경보 소음. 파리티 완성은 별도 슬라이스·safety-auditor 필수. live 구 doctrine 을 핀한 테스트
      3곳 `_SAT_MIDDAY` 함께 갱신)
      ②332570(7/28 오청산)은 원장 유지·측정 오염 표기만 — time_stop 효능 코호트 판독 시 제외 필요
      ③~~439960 의 7/29–31 실관측 미확증~~ → **safety 감사가 러너 로그 실측으로 종결**: 7/29 관측
      27건 전부 개장 전(08:20~08:30 KST = 구 코드에선 이것도 유령 가산), 7/30~31 러너 정지 —
      **실세션 관측 = 7/28 하루뿐**이라 복원 seen={07-28}은 보수 추정이 아니라 정확값. 단 의미의
      정직 표기: 시장 시간으론 4거래일 경과한 포지션을 관측-기반 설계는 bars 0 으로 본다(시간손절
      은 관측 세션 5회 뒤 = 빠르면 08-07. 봇 다운타임이 시계를 멈추는 과소계상은 SH-10.5 ⑥)
      ④전 테스트 기준일 토(06-27)→금(06-26) 이동 — 주말 검증 의도 테스트 2곳은 토요일 명시 복원
      ⑤operator 마커 TTL 부재(수시간 묵은 운영자 의도가 무조건 집행 — 표면 pending 으로 보이는 것이
      완화책, TTL 폐기+사유 표면화는 후속. 유예 semantics 자체 = owner 확인 대상: 주말 수동청산이
      최대 ~3일 지연되는 것이 의도인가) ⑥bars_held 과소계상: 봇 다운타임이 time-stop 시계를 멈춤
      (관측-기반 설계의 이면 — KR "관측 세션 집합" vs US "캘린더 델타" 이원 SSOT 통일 검토)
      ⑦close-confirm(스윙 종가확정 판정) 스킵 무마커: 15:20–15:40 창을 러너가 놓치면 "판정 못 한
      날"과 "이탈 아닌 날"이 구분 안 됨 — per-date 판정 마커 + 익일 catch-up 검토 ⑧KP-2 자본곡선
      producer 장외 기록(01:07 KST 에 08-03 포인트·intraday:true 라벨) — 같은 클래스, 세션 게이트
      또는 개장 전 미기록 검토 ⑨KIS 휴장 달력의 prod 실작동은 "실패 로그 부재"로만 확인 — 다음 KR
      공휴일 실측 필요.

> **부수 사고(동시 발견)**: 루트 볼륨 99.9% 포화(잔여 152MB)로 러너 원장·스냅샷 기록 임박 실패 —
> pip/npm 캐시 정리로 12GB 확보. 대용량 잔존(.ollama 24G·CRYPTO_PROJECT 24G·Library 35G)은 owner
> 결정 대상. 재발 방지 후보 = 디스크 여유 워치독(가용 <5GB 경고)·미착수.

## 4. 현재 착수 순서

1. **DK-18 정밀 자동매매 완성 캠페인 최우선**(owner /goal 2026-09-03) — 슬라이스 순서 S1(진실성)→S2(관측)
   →S3(KR 차단 A)→S4(US 수익성)→S5(승인·owner 정책)→S6(3분기 이식·화면)→S7(3-슬리브·꿀종목·브리핑)→S8
   (Open API 이관). S0(KRX) 완료. 러너 재기동은 각 슬라이스 검증 후 owner 승인으로만.
2. **DK 트랙(데스크 단독 완결)** — 대표님 방향 재정의(2026-08-16). 순서 = DK-1(단독 데이터
   플레인) ∥ DK-2(봉 정합·깊이) → DK-3(공시·LLM) → DK-4(UI) → DK-5(포폴 구성) → DK-6(exe 셸).
3. **다음 승인 경계 유지** — Phase 4 자동매매 consumer·runner 재기동·cohort ARM은 백테스트·스캔전략·
   시나리오 검증 완전 통과와 대표님 별도 승인 전 시작하지 않는다.

Phase 4 Shadow backlog, 자동매매 재기동, live 주문, 토스 표면은 DK 트랙을 앞지르지 않는다.

## 5. 세부 문서 책임

| 계층 | 상세 계획 | 구현 사실 |
|---|---|---|
| observe | `observe/plan.md` | `observe/README.md` |
| levels | `levels/plan.md` | `levels/README.md` |
| strategy | `strategy/plan.md` | `strategy/README.md` |
| entry | `entry/plan.md` | `entry/README.md` |
| risk | `risk/plan.md` | `risk/README.md` |
| execute | `execute/plan.md` | `execute/README.md` |
| manage | `manage/plan.md` | `manage/README.md` |
| learn | `learn/plan.md` | `learn/README.md` |
| infra | `infra/plan.md` | `infra/README.md` |
| shared | `shared/plan.md` | `shared/README.md` |
| surface | `surface/plan.md` | `surface/README.md` |

각 계층은 `plan.md → 코드/테스트 → README.md` 순으로 갱신한다. 계층 `plan.md`의
작업을 시작할 때는 반드시 이 파일의 SH-ID에 연결한다.

## 6. 완료 보고 계약

```text
□ 닫은 SH-ID와 변경 파일
□ detector/producer → consumer/runtime 실제 배선 근거
□ 테스트·정적검사·실데이터 검증 결과
□ Shadow 주문 0 불변식
□ durable state/ledger와 Dashboard mirror 영향
□ 잔여 위험과 소유 SH-ID
□ 다음 착수 SH-ID
```

## 7. 역사

2026-07-19 이전 S/E/M/A/P/L, O-1~O-13, R-track, UPGRADE_CAMPAIGN의 **완료 기록**은
`docs/phases_archive.md`, 계층 README, git 이력에 보존된다. 과거 완료 ID를 열린 작업으로 재등재하지
않는다. 구 체계의 **열린 잔여**는 완료 기록이 아니라 위 SH 큐와 계층 plan에 승계돼 있다(2026-07-19
재편 유실 감사로 6건 재등재 — 이후 잔여는 SH-ID 없이 존재하지 않는다).
