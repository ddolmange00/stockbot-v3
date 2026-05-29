# V3 아키텍처 원칙 (상세)

## 프로세스 분리

| 프로세스 | 역할 | 허용 | 금지 |
|---|---|---|---|
| v3_discord | 스캔/분석/브리핑 | Discord bot, 시세 조회, candidate 쓰기 | KIS 주문 키, ENABLE_TRADING=true |
| v3_trader | 자동매매/주문/포지션 | KIS 키, Telegram, candidate 읽기 | Discord bot, scanner 직접 실행 |

공유 경계: `shared/candidates/*.json` 파일 하나로만 제한.
v3_trader는 v3_discord 모듈을 import하지 않는다. 역도 동일.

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

**핵심 개념: 고정하는 것은 SL 위치가 아니라 리스크 예산이다.**
`risk_budget = position_size × SL_width` — 이 곱을 유지하는 한 SL은 조정 가능하다.

### 초기 SL 산출
`initial_SL = entry - (N × ATR_14)`

| 시가총액 티어 | N 배수 |
|---|---|
| MEGA (10조↑) | 0.8 |
| LARGE (1조~10조) | 1.0 |
| MID (1000억~1조) | 1.2 |
| SMALL (300억~1000억) | 1.0 |
| MICRO (300억 미만) | 1.5 |

VIX/VKOSPI 레짐 보정: 고변동성 구간 × 1.2, 저변동성 구간 × 0.9

### 진입 후 SL 조정 규칙

**허용 — ATR 확장 예외 (다음 3조건 동시 충족 시)**
1. 진입 후 ATR_14가 50% 이상 팽창
2. SL 폭 확장 비율만큼 포지션 수량 축소 (리스크 예산 불변)
3. 체크포인트 로그 기록 필수 (사유, ATR 변화값, 수량 조정량)

**브레이크이븐 규칙**: 수익 +1R 도달 시 SL → 진입가로 이동

**트레일링**: 수익 +2R 이후 ATR_14 × 0.5 트레일링 허용

### 구조적 스케일인 (물타기 대체 원칙)
진입 결정 시점에 pre-planned levels를 명시해야만 추가 매수 허용.
- `planned_add_levels: list[float]` — EntryDecision에 포함되지 않으면 추가 매수 불가
- 추가 진입 후 합산 포지션이 daily_risk_budget 초과 불가
- 추가 진입 시 thesis(근거) 여전히 유효한지 확인 필수
- halt_history / high_short_interest 종목 스케일인 금지

### 절대 금지 (예외 없음)
- ATR 근거 없는 SL 확대
- 이미 손절된 포지션에 추가 매수
- 손실 단타 → 스윙 전환 (타임프레임 변경으로 손실 회피 금지)
- pre-planned levels 외 즉흥 추가 매수

### 스윙 전환
- 수익 단타 잔량(partial)만 EXTEND/PROMOTE_TO_SWING 가능
- 손실 중 타임프레임 변경 금지 (손실 회피 목적이므로)

### 손절 후 재진입
재진입 = 완전히 새로운 거래로 처리 (별도 로그, 새 EntryDecision 필요)

## 의존성 방향 (단방향)

```
common/ (외부 의존 0)
    ↑
v3_discord/ / v3_trader/  (common만 import)
    ↑
shared/  (파일 기반 경계, import 없음)
```

v3_discord ←X→ v3_trader (직접 import 불가)
