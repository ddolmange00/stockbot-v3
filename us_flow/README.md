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
| manage | us_trade/manage (ShadowBook·저널) | U4~U5 | ✅ Shadow 코드 존재 · 계층 문서 미분리 |
| learn | us_trade/learn + manage 저널 | U4+ | 🔶 패키지 골격·저널 존재 · 성과 폐회로 미완 |
| infra | us_trade/infra (scan/shadow/order runner) | U2+ | 🔶 runner 존재 · `com.stockbot.us.*` launchd 없음 |

**판정 주의:** 코드 존재는 운영 완성을 뜻하지 않는다. 현재 저장소에는 `com.stockbot.us.*` launchd가 없고,
U5는 실계좌 주문 상태 실측·재시작 복원·운영 점화 게이트를 통과하지 않았다.
