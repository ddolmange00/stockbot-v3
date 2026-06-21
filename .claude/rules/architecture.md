# V3 아키텍처 원칙 (상세)

## 프로세스 분리

| 프로세스 | 역할 | 허용 | 금지 |
|---|---|---|---|
| v3_discord | 스캔/분석/브리핑 | Discord bot, 시세 조회, **읽기 전용 KIS 앱키(KIS_APP_KEY/SECRET, 계좌 없음)**, DART/BOK/Naver 분석 키, candidate 쓰기 | **KIS_ACCOUNT_NO(CANO)**, ENABLE_TRADING=true |
| v3_trader | 자동매매/주문/포지션 | KIS 키(계좌 포함), Telegram, candidate 읽기 | Discord bot, scanner 직접 실행 |

공유 경계: `shared/candidates/*.json` 파일 하나로만 제한.
v3_trader는 v3_discord 모듈을 import하지 않는다. 역도 동일.
→ **그래서 discord가 KIS 읽기 전용 접근이 필요할 때 `v3_trader/execution/`의 KisReadOnlyClient/feed를 import할 수 없다.** 양쪽이 공유할 읽기 전용 KIS 1차요소(config/auth/transport/client/feed/records)는 `engine/shared/`으로 승격해야 한다(=지표 common 승격과 동형). 이 승격은 discord 라이브 피드 배선(월요일 probe-gated)과 묶어서 수행 — 소비자 없는 KisReadOnlyConfig 선제 생성은 dangling(원칙 D).

## 스캐너 Funnel 구조

Universe → DataQualityGate → LiquidityFilter → CheapScoutEngines
→ CandidateTypeClassifier → EngineRouter → SpecialistEngines
→ FamilyScoreAggregator → CandidateRanker → CandidateWriter

엔진 분류:
- FILTER: 데이터 품질, 유동성, 스프레드
- SCOUT: RVOL, ATR, 레벨 근접, 뉴스 존재 (경량)
- SPECIALIST: ORB, VWAP reclaim, swing breakout (상위 후보만)
- REALTIME_ENTRY: v3_trader watchlist에서만 실행

점수 통합: 전체 평균 금지 → Family별 대표 점수 (liquidity/volume/trend/level/event/regime/risk/playbook)
LLM 엔진: scout_score 충분한 상위 후보에만 적용 (전체 종목 금지)

## v3_trader 상태 흐름

```
CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED → ARMED
→ WATCH_TRIGGER / QUEUE_PULLBACK → TRIGGERED
→ RISK_CHECK → ENTER_SMALL / ENTER_NOW / ENTER_LIMIT
→ ORDER
```

EntryDecision action: ENTER_NOW / ENTER_SMALL / ENTER_LIMIT_PULLBACK / WATCH_TRIGGER / QUEUE_PULLBACK / REJECT / BLOCK

Hard block (최소화): kill_switch / data_stale_corrupt / liquidity_too_low / spread_too_wide / missing_stop_loss / daily_loss_limit / duplicate_position
Soft penalty (차단 아님): RSI 과열 / MTF 부족 / volume 미달 / sector 약함 등

## LLM/Ollama 역할

Ollama = Advisor. 최종 주문권자 아님.

허용: 뉴스/이벤트 해석 / ADD_PARTIAL veto / EXTEND/PROMOTE_TO_SWING 검토 / Telegram 설명문 생성
금지: 최종 BUY/SELL / hard SL 무시 / RiskEngine override / 손실 중 물타기 / 데이터 stale 상태 주문 승인

실행 흐름:
PositionManager proposed_action → RiskEngine hard check → OllamaAdvisor review → PolicyArbiter final_action → Executor

LLM 출력: 반드시 JSON schema 검증. illegal action → 무시 + 로그만.

## 포지션 관리 원칙

1. 진입 후 손실 회피 목적 SL 확대 절대 금지
2. 롱 기준 SL은 올릴 수만 있음
3. SL 폭이 넓어지면 수량 줄임
4. 손실 중 물타기 금지
5. 불타기는 수익 중 포지션에서만
6. 손실 단타 → 스윙 전환 금지
7. 수익 단타 잔량만 EXTEND/PROMOTE_TO_SWING 가능

## 의존성 방향 (단방향)

```
engine/shared/ (프로젝트-내 상위 의존 0)
    ↑
v3_discord/ / v3_trader/  (common만 import)
    ↑
shared/  (파일 기반 경계, import 없음)
```

v3_discord ←X→ v3_trader (직접 import 불가)

> **"외부 의존 0" 의 정확한 의미 = 프로젝트-내 의존 방향 규칙**: common은 v3_discord/v3_trader/shared(상위 레이어)를 절대 import하지 않는다(단방향 base). **third-party 라이브러리(httpx 등)는 허용** — 그래서 read-only KIS 스택(`engine/shared/kis/`: config·auth·transport·client·order_records)이 httpx에 의존해도 규칙 위반이 아니다(위 §"프로세스 분리"가 명시한 auth/transport/client 승격의 귀결). common 모듈이 stdlib만 쓰는 것이 이상적이나 강제 규칙은 "상위 레이어 비의존"이다.
