# us_flow — 미장(US) 자동매매 구축 사전 (계층별 = us_trade/ 미러)

> **구조(owner 2026-07-12 "각 매매 과정 엔진별 구현계획·자료조사·완료 시스템 설명 파일 생성하며 진행")**:
> flow_V2(국장 엔진 사전)와 동형 — us_flow는 **us_trade/ 코드 계층을 미러**한 구축 사전이다.
> 국장과 달리 미장은 코드가 아직 없으므로, 각 계층 폴더는 **해당 슬라이스 착수 시점에 생성**한다
> (빈 스캐폴딩 선생성 금지 — via-negativa).

## 파일 규약 (계층 폴더당 3종 — 슬라이스 수명주기 순)

| 파일 | 언제 쓰나 | 내용 |
|---|---|---|
| `research.md` | 슬라이스 착수(1단계) | 그 계층 엔진에 들어갈 외부 사실(1차출처·확신도 표기) + 내부 커널 계약 실사(file:line) |
| `plan.md` | 자료조사 직후(2단계) | 구현 계약 — 파일·시그니처·분기표·검증 명령·경계. 그대로 실행 가능한 수준 |
| `README.md` | 구현+검수 완료 후(3단계) | **완료된 시스템 설명** — 엔진 표(뭘 하나·원리·근거·`file:line`)·잔여/미해결. flow_V2 계층 README 동형 |

- 코드가 SSOT, 문서는 미러 — 엔진 추가·변경 커밋에서 해당 계층 문서 동반 갱신.
- 검수 verdict·잔여 위험은 README에 정직 표기(`self-reviewed, no cross-model` 등).

## 전역 문서 (계층 무관)

- [`plan.md`](plan.md) — **구축 순서 SSOT**(U1~U6 슬라이스·게이트·§0 확정 결정·§6 주문경로 요건).
- [`research.md`](research.md) — 구현 전 종합 자료조사(철학 §1·전략 §3·팩터 prior §4·KIS API 사실 §7·
  V2 postmortem §11·probe §13). 계층 research.md는 이 파일을 상속하고 그 계층 특화 사실만 추가.

## 계층 지도 (매매 흐름 순 — 슬라이스 진행에 따라 채워짐)

| us_flow 계층 | ↔ 코드 | 슬라이스 | 상태 |
|---|---|---|---|
| [**shared**](shared/README.md) | trade/shared US 확장(us_session·us_tick·us_cost_model·paths) + us_trade/ 골격 | U1 | ✅ 완료(2026-07-12) |
| [**observe**](observe/README.md) | us_trade/observe (유니버스·KIS 해외 시세·캘린더 배선) | U2~U3 | 🔶 U2 ✅(2026-07-12) · U3 ◻ |
| strategy | us_trade/strategy (US 검색식·진입전략 카탈로그 — plan §4 시드) | U3~U4 | ◻ |
| entry | us_trade/entry (널널한 1차 + 계획 사다리 — research §1 철학) | U4 | ◻ |
| risk | us_trade/risk (1R·사다리 총노출 cap·심야 무인 auto-kill) | U4~U5 | ◻ |
| execute | us_trade/execute (BrokerOrderClient 준수 어댑터·OSM PENDING 합법 — postmortem §11) | U5 | ◻ |
| manage | us_trade/manage (동적 관리 — 불타기·계획 물타기·구조 트레일) | U4~U5 | ◻ |
| learn | us_trade/learn (측정·cohort net-R — KR 저널 스택 재사용) | U4+ | ◻ |
| infra | us_trade/infra (US 러너·launchd com.stockbot.us.*·표면 export) | U2+ | ◻ |

상태: ✅ 완료(README 존재) · 🔶 진행 중 · ◻ 미착수.
