# us_flow — 미장 독립 시스템 설계 (plan)

> 상위 골격 = `flow/system_flow_map.md §9`(확정 사실·아키텍처 결정·postmortem 함정). 근거 =
> `us_flow/research.md`. 이 문서 = stage 구성·계약·구현 순서의 SSOT. 상태: **설계 단계**(코드 0 —
> 전 항목 ◻). 착수 게이트 = KR R5(브로커 어댑터)·R6(market 정화) + probe ①~⑤(research §13).

---

## §0. 확정 결정 (2026-07-05 대표님)

- **독립 시스템**: KR과 코드·프로세스·데이터·스케줄 분리(상호 import 0). 공유 = 커널만
  (engine/shared/ 정화분 — 결정핵 순수함수·측정 코어·브로커 Protocol·차트패턴 detector).
- **가동 시간**: 미장 정규장 = KST 22:30~05:00(서머·표준시는 23:30~06:00 — ET 앵커·zoneinfo 자동).
  KR(09:00~15:30)과 직교 → 단일 머신 순차 운용.
- **브로커**: KIS 해외주식 API(모의 TR 실존·기존 auth/transport 재사용). 실거래 승격 후보 = 토스 API
  (KR과 동일 — R5 Protocol 구현체 교체로).
- **롱온리**(공매도 불가 — 강제) · **limit-only 진입**(미국 매수 = 지정가 계열만 — 강제).
- **prior-first + shadow-first**: KR과 동일 규율. V2 신호 아이디어는 전부 재검증 대상(직이식 금지).

## §1. 시스템 구성 (KR 미러 + 미장 특화 델타)

```
us_engine/ (신설 패키지 — KR engine/ 과 동형 stage, 이름 충돌 없음)
  discovery → signals → market_context → ranking → boundary(us_shared/candidates)
  → activation_watch → risk → entry → position → exit_attribution → measurement → orchestration
us_shared/ (데이터 루트 — KR shared/ 와 물리 분리·RunMode 파티션 규약 동일)
스케줄: launchd com.stockbot.us.* 네임스페이스(KR과 분리)
```

**KR에서 그대로 이식(커널 경유)**: 3계층 L1/L2/L3 · PIT/look-ahead 규율 · honest-None · 후보 계약
(atomic·_FORBIDDEN_FIELDS·provenance) · trade_events 저널/cohort/retention 규약 · RunMode 파티션 ·
boot guard 패턴(US판 env: `US_KIS_*` 네임스페이스 — 거래가능 키 2개 동시 주입 금지 규칙 준수 설계 필요).

**미장 특화 델타(KR과 다른 것)**:
| 축 | KR | US 델타 |
|---|---|---|
| 세션 | 09:00~15:20 KST 고정 | ET 앵커+DST(zoneinfo)·프리/정규/애프터 3세션·단축장(13:00) — V2 캘린더 REUSE |
| 진입 주문 | 시장가/지정가 | **지정가 계열만**(LOO/LOC 포함) — PULLBACK resting-limit 계보 확장 |
| 가격 제약 | tick 정렬+상한가 ±30% 클램프 | 상한가 없음(서킷브레이커/LULD)·$ tick 규칙 — I4 US판 재정의 |
| 호가 | KIS L2 | **1호가 상한**(HDFSASP0) — 스프레드 게이트 1호가 단순판 |
| 시세 충실도 | KIS 정식 | 축약피드 ~50% 커버리지 — RVOL류 신호 보정 필요(probe ⑤) |
| 세션 게이트 | 단일 연속장 | 세션별 차등(시간외 = 유동성/스프레드 하드게이트 강화·실적 캘린더 진입게이트 입력) |
| 데이터 소스 | KRX/KIS/DART/네이버 | KIS 해외(주) + Alpaca WS(교차·probe ④) + Finnhub(시총/어닝) — KR-alpha(수급·상한가·KOSPI regime) 이식 불가 |
| 운영 | 주간·attended 가능 | **KST 심야 = 무인 전제** → auto kill(§4-A3)·알림·장애 복구 내성이 KR보다 상위 요건 |
| 환율 | — | USD/KRW 노출 — 측정 스탬프에 환율 기록·성과는 USD/KRW 이중 축 |

## §2. 전략 카탈로그 시드 (V2 아이디어 → prior-first 재검증 대상)

US-S01 gap-up continuation · US-S02 52w-high pullback · US-S03 ORB(미장판 — 개장 22:30 KST) ·
US-S04 volume/money surge(어닝 D-3 제외 규칙 승계) · US-S05 PEAD(Finnhub SUE) · 후순위: insider buy
acceleration·13F·WSB buzz(데이터 신뢰도 재검증 후). 전부 StrategySpec 레지스트리 방식(KR 동형·firewall
pin 동커밋) — V2 코드 직이식 금지, 신호 정의만 승계해 research→plan→result 3단.

## §3. 구현 순서 (슬라이스 — 각각 자료조사→계획→구현→검수)

| # | 슬라이스 | 내용 | 게이트 |
|---|---|---|---|
| U0 | probe 5건 | research §13 ①~⑤ 실측(모의계좌·transport 계측·Alpaca 가입) | 없음(read-only+모의) |
| U1 | 커널 수입 | KR R6(market 정화) 산출물 위에 us_engine 골격·us_shared 파티션·boot guard | R6 완료 |
| U2 | 데이터/캘린더 | KIS 해외 read-only(V2_1 kis_readonly 참고)·NYSE 캘린더(V2 REUSE)·세션 phase | U0-③⑤ |
| U3 | 스캐너 v1 | 유니버스(KIS 조건검색/순위 축)→gate→scout→후보 쓰기(us_shared/candidates) | U2 |
| U4 | shadow 매매 | ShadowBook 동형(결정핵 재사용)·US 비용모델(수수료/SEC fee·slippage) | U3 + KR R3(결정핵) |
| U5 | 주문경로 | KIS 해외 OSM(**PENDING 합법 상태** — postmortem 요건)·reconciler·모의 주문 | U4 + KR R5(Protocol) + U0-①② |
| U6 | 실자본 검토 | shadow 성과 + §10 점화 체크리스트 US판 | 대표님 게이트 |

## §4. 주문경로 요건 (V2 postmortem 승계 — 비타협)

1. KIS 해외 주문 상태 전이표를 **실측으로 확정**(PENDING·부분체결·정정취소 semantics) 후 OSM 정의 —
   추정 구현 금지(V2 사고 근본원인 = PENDING을 실패로 오해석).
2. fill poller = 체결통보 WS + REST 폴링 이중화(어느 쪽도 단독 신뢰 금지).
3. ledger reconciliation = KR boot rehydrate 규율 동형(귀속불가 = HALT fail-closed).
4. 반복 주문 차단 = 주문 intent 멱등키 + churn 감지(동일 심볼 N회/분 상한) — 사고 재발 방지 가드.
5. 무인 방어 = daily-loss/DD 자동 kill(KR §4-A3 완성분 이식) — 심야 무인이므로 KR보다 선결.

## §5. 열린 결정 (owner 대기)

- us_engine 패키지 실명·리포 구조(같은 리포 vs 분리 — 권고: 같은 리포·같은 .venv·패키지 분리).
- Alpaca 계정(probe ④ 결과에 따라 데이터 이중화 여부).
- 프리/애프터 세션 매매 허용 범위(v1 권고: 정규장만 — 시간외는 관측·게이트 입력만).
- US 비용모델 요율 확정(수수료·SEC fee·FINRA TAF — 자료조사 슬라이스 U4에서 1차출처).
