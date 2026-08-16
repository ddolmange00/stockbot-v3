# us_flow — 미장(US) 자동매매 구축 사전 (계층별 = us_trade/ 미러)

> **제품 우선순위:** 미장은 `PHASES.md`의 현재 Phase 1 KR Shadow를 앞당기지 않는 별도 보류 트랙이다.
> 아래 문서는 이미 구현된 US substrate와 미완 운영 배선을 기록하며, 신규 기능 착수 큐가 아니다.
>
> **구조(owner 2026-07-12 "각 매매 과정 엔진별 구현계획·자료조사·완료 시스템 설명 파일 생성하며 진행")**:
> flow_V2(국장 엔진 사전)와 동형 — us_flow는 **us_trade/ 코드 계층을 미러**한 구축 사전이다.
> `us_trade/`에는 U1~U5 코드가 존재한다. 계층 문서는 구현 사실과 잔여를 분리해 기록하고,
> 빈 스캐폴딩은 만들지 않는다.

## 파일 규약 (계층 폴더당 3종 — 슬라이스 수명주기 순)

| 파일 | 언제 쓰나 | 내용 |
|---|---|---|
| `research.md` | 슬라이스 착수(1단계) | 그 계층 엔진에 들어갈 외부 사실(1차출처·확신도 표기) + 내부 커널 계약 실사(file:line) |
| `plan.md` | 자료조사 직후(2단계) | 구현 계약 — 파일·시그니처·분기표·검증 명령·경계. 그대로 실행 가능한 수준 |
| `README.md` | 구현+검수 완료 후(3단계) | **완료된 시스템 설명** — 엔진 표(뭘 하나·원리·근거·`file:line`)·잔여/미해결. flow_V2 계층 README 동형 |

- 코드가 SSOT, 문서는 미러 — 엔진 추가·변경 커밋에서 해당 계층 문서 동반 갱신.
- 검수 verdict·잔여 위험은 README에 정직 표기(`self-reviewed, no cross-model` 등).

## 전역 문서 (계층 무관)

- [`plan.md`](plan.md) — **US 별도 트랙 계획**(U1~U6 슬라이스·게이트·§0 확정 결정·§6 주문경로 요건).
- [`research.md`](research.md) — 구현 전 종합 자료조사(철학 §1·전략 §3·팩터 prior §4·KIS API 사실 §7·
  V2 postmortem §11·probe §13). 계층 research.md는 이 파일을 상속하고 그 계층 특화 사실만 추가.

## 계층 지도 (매매 흐름 순 — 슬라이스 진행에 따라 채워짐)

| us_flow 계층 | ↔ 코드 | 슬라이스 | 상태 |
|---|---|---|---|
| [**shared**](shared/README.md) | trade/shared US 확장(us_session·us_tick·us_cost_model·paths) + us_trade/ 골격 | U1 | ✅ 완료(2026-07-12) |
| [**observe**](observe/README.md) | us_trade/observe (유니버스·시세·캘린더·스캐너) | U2~U3 | ✅ 코드 존재 |
| strategy | us_trade/strategy (US 검색식·진입전략 카탈로그) | U3~U4 | ✅ 코드 존재 · 계층 문서 미분리 |
| [**entry**](entry/README.md) | us_trade/entry (사다리·구조 손절·1R 시나리오) | U4 | ✅ 코드 존재 |
| risk | us_trade/risk + execute 안전 게이트 | U4~U5 | 🔶 패키지 골격·실행 게이트 존재 · 계층 문서 미분리 |
| [**execute**](execute/README.md) | us_trade/execute (KIS client·OSM·reconcile·churn·cash·kill) | U5 | 🔶 substrate/runner 존재 · 운영 검증 미완 |
| manage | us_trade/manage (ShadowBook·저널) | U4~U5 | ✅ 비용·slippage·MFE/MAE·net-R Shadow 폐회로 · 계층 문서 미분리 |
| learn | us_trade/learn + manage 저널 | U4+ | 🔶 fill/PnL 사건과 독립 `DETERMINISTIC_BASELINE`/`ELIGIBLE_NOT_SELECTED` arm은 구현 · 표본하한/승격 운영 미완 |
| infra | us_trade/infra (scan/shadow/order runner) | U2+ | 🔶 runner 존재 · `com.stockbot.us.*` launchd 없음 |

**판정 주의:** 코드 존재는 운영 완성을 뜻하지 않는다. 현재 저장소에는 `com.stockbot.us.*` launchd가 없고,
U5는 실계좌 주문 상태 실측·재시작 복원·운영 점화 게이트를 통과하지 않았다.

## RD-8.18 US Shadow 정합성 보완 (2026-08-09)

- 완료 일봉 RVOL·수익률은 EOD `EVENT_DRIVEN` 관찰 사실이며 actual opening gap/intraday momentum으로
  이름을 바꾸지 않는다. GAP/INTRADAY 시드는 capability가 생길 때까지 `OBSERVATION_ONLY`이고 현재 exact
  Shadow 시드는 52주 고점 pullback 계열뿐이다.
- US Shadow 등록은 candidate·seed·analysis·sizing exact identity와 승인 매니페스트를 대조한다. 승인본은
  model·prompt revision·fact fingerprint를 의무화하고 누락·변조·만료면 등록하지 않는다.
- `us_last_touch_counterfactual.v2` fill은 last-only/unknown-depth/partial-unsupported를 명시하고, market exit
  slippage·commission·SEC/TAF 비용을 반영한다. ENTRY/EXIT fill과 ClosedOutcome에 고정 R 분모, net PnL,
  implementation shortfall, MFE/MAE, LLM 선택 계보를 남긴다.
- US LLM producer는 최신 unexpired 후보와 shared US CompanyAnalysis를 exact join하고, 누락 분석은 shared
  worker job으로 제출한 뒤 30초 기본 주기로 재심사한다. 한 호출 12개 제한 아래 전 후보를 batch 심사하며
  candidate/scan/bar, analysis revision/PIT, strategy/scenario/sizing/expiry를 atomic plan·manifest에 고정한다.
- `LLM_SELECTED`, `DETERMINISTIC_BASELINE`, `ELIGIBLE_NOT_SELECTED`는 같은 candidate parse와 종목당 한 quote를
  공유하되 book·자본·journal·approval gate는 각각 독립이다. 비교 arm의 오류와 관심종목 effect는 selected
  운영 book으로 전파되지 않는다. 실주문 권한과 order call은 계속 0이다.
- SEC 공시는 현행 Form 8-K **32개 Item/9개 섹션**을 정본 레지스트리로 고정한다. metadata Item과
  Item별 BODY finding의 증명 범위를 분리하고 미등록 Item은 INFO로 중화하지 않는다. 최근 90일
  `1.03`·`3.01`·`4.02`는 LLM 검토와 무관하게 실행 적격에서 제외되며, 차단 identity·receipt·reason은
  plan에 남고 세 Shadow book 어느 곳에도 들어가지 않는다(`us_premarket_trader_plan.v2`).
- 미확인: 월요일 실데이터에서의 US local-LLM latency, 실제 후보별 분석 완료시간, 세 book fill·청산 표본과
  증분 성과. 비교 표본 하한 전에는 LLM 우열·promotion을 판정하지 않는다.

## RD-8.19 SEC 원문·기간별 판단 최적화 (2026-08-13)

- SEC primary document와 제한된 exhibit는 HTML 구조를 유지한 채 공통 extractor로 전달한다. 제목·표 행·
  본문 블록의 locator를 finding에 보존하고 `ix:hidden`·script·style은 증거에서 제외한다.
- 8-K Item 본문은 명시적 exhibit 경계에서 닫아 마지막 Item이 첨부 전체를 잘못 상속하지 않게 한다.
  Item별/전체문서 두 패스의 동일 finding은 의미 기준으로 중복 제거하되 더 강한 evidence와 Item 본문을
  우선한다. metadata Item은 계속 본문 사실을 증명하지 않는다.
- US 분석도 공통 `horizon_decision_scores.v1`을 생산한다. 자동 후보 LLM 배치는 12개 제한을 유지하기 위해
  score의 decision projection과 최신 재무/시장 핵심만 싣지만, 전체 축·누락·경고·공시는 immutable
  CompanyAnalysis/판단 패킷에 남는다. 따라서 배치 폭을 늘리기 위한 조용한 원본 삭제는 없다.
