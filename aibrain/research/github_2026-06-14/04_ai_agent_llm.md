# AI 에이전트 · LLM 트레이딩 · 프롬프트 — GitHub 핫 리포 (수집: 2026-06-14)

> STOCKBOT V3 OllamaAdvisor(주문권 없는 Advisor) · CandidateBrief · 멀티에이전트 검수 하니스 강화 목적.
> 모든 데이터는 `gh search repos` / `gh api repos/.../readme` 실출력 직접 확인. 환각 없음.

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ | 언어 | 최근활동 | 한줄 | V3 관련성 |
|---|---|---|---|---|---|
| [TauricResearch/TradingAgents](https://github.com/TauricResearch/TradingAgents) | 85,787 | Python | 2026-06-13 | 실제 거래사 구조 모방 멀티에이전트 LLM 금융 트레이딩 프레임워크(arXiv 2412.20138) | ★★★★★ — 에이전트 역할분담·디베이트·PM 최종결정 구조가 V3 검수 하니스 직결 |
| [virattt/ai-hedge-fund](https://github.com/virattt/ai-hedge-fund) | 60,033 | Python | 2026-06-13 | 19개 에이전트 AI 헤지펀드(워런 버핏~나심 탈레브 페르소나+리스크매니저+PM) | ★★★★★ — 페르소나 기반 에이전트 프롬프트 패턴, 실거래 없음(교육용) |
| [AI4Finance-Foundation/FinGPT](https://github.com/AI4Finance-Foundation/FinGPT) | 20,484 | Jupyter | 2026-06-13 | 오픈소스 금융 LLM, 감성분석·예측·파인튜닝·RLHF | ★★★ — 감성분석 입력을 OllamaAdvisor에 넣는 패턴 참고 |
| [AI4Finance-Foundation/FinRL](https://github.com/AI4Finance-Foundation/FinRL) | 15,410 | Jupyter | 2026-06-13 | 금융 강화학습 RL 에이전트 프레임워크 | ★★ — RL 접근이라 V3와 방향 다름, 백테스트 하니스 참고 |
| [AI4Finance-Foundation/FinRobot](https://github.com/AI4Finance-Foundation/FinRobot) | 7,255 | Jupyter | 2026-06-13 | LLM 기반 금융 분석 에이전트 플랫폼 | ★★★ — 분석→조언 레이어 분리 패턴 |
| [hsliuping/TradingAgents-CN](https://github.com/hsliuping/TradingAgents-CN) | 28,364 | Python | 2026-06-13 | TradingAgents 중문 증강판 | ★★★ — 중국주식 특화(A주) 포크, KR 적용 참고 |
| [simonlin1212/TradingAgents-astock](https://github.com/simonlin1212/TradingAgents-astock) | 1,176 | Python | 2026-06-13 | TradingAgents A주 심층 특화 fork — 정책분석가/游자추적/해금모니터링 7명 | ★★★★ — KR 주식 특화 구조 설계 직접 참고 가능 |
| [olaxbt/ai-market-maker](https://github.com/olaxbt/ai-market-maker) | 1,608 | TypeScript | 2026-06-13 | 헤지펀드 스타일 크립토 트레이딩: Risk Guard 거부권+specialist 에이전트+LangGraph | ★★★★ — Risk Guard(veto 구조)가 V3 RiskEngine과 동형 |
| [ygwyg/MAHORAGA](https://github.com/ygwyg/MAHORAGA) | 826 | TypeScript | 2026-06-13 | 소셜 감성(StockTwits/Reddit)+LLM 분석→Alpaca 자동거래, 24/7 Cloudflare Worker | ★★ — LLM이 실주문권 보유(V3 원칙 위반 구조) |
| [pipiku915/FinMem-LLM-StockTrading](https://github.com/pipiku915/FinMem-LLM-StockTrading) | 908 | Python | 2026-06-10 | 계층 기억(Profiling+Memory+Decision) 기반 LLM 트레이딩 에이전트, ICLR Workshop | ★★★ — 기억 레이어(단기/중기/장기) 설계 참고 |
| [51bitquant/ai-hedge-fund-crypto](https://github.com/51bitquant/ai-hedge-fund-crypto) | 594 | Python | 2026-06-12 | DAG 기반 멀티타임프레임 기술분석+LLM 포트폴리오 관리, LangGraph | ★★★ — LLM=포트폴리오 관리만·기술 신호는 결정론 로직 분리 |

---

## 2. 주목 리포 심층

### 2-1. TauricResearch/TradingAgents (⭐ 85,787)

**에이전트 역할 분담 구조:**

```
Analyst Team
  - Fundamentals Analyst  (재무 지표, 내재가치)
  - Sentiment Analyst     (StockTwits + Reddit 집계)
  - News Analyst          (글로벌 뉴스·매크로)
  - Technical Analyst     (MACD, RSI 패턴)

Researcher Team
  - Bull Researcher  ←→  Bear Researcher  (구조적 디베이트, N 라운드)

Trader Agent
  - 애널리스트+리서처 리포트 합산 → 타이밍·규모 결정

Risk Management + Portfolio Manager
  - 변동성·유동성 평가 → PM이 최종 승인/거절 → 시뮬 거래소 실행
```

**핵심 특징:**
- `deep_think_llm`(복잡 추론) vs `quick_think_llm`(빠른 판단) 이중 LLM 설계
- LangGraph 체크포인트 재개(crash 복구)
- 결정 로그(`~/.tradingagents/memory/trading_memory.md`)에 realized return 피드백 자동 반영(다음 실행 시 PM 프롬프트에 주입 = 자가학습 루프)
- Ollama 로컬 모델 지원
- A주(중국), HK, KR 포함 비US 시장 alpha 벤치마크 지원(비US 티커 Yahoo Finance 경유)
- **주문:** 시뮬레이션 거래소에만 전달. 진짜 주문 없음(연구용).

**V3 관련 포인트:** Bull vs Bear 디베이트가 V3 `deep-review` find→refute와 동형. 결정 로그→다음 분석 피드백 루프가 V3 `improvement_loop`와 동형.

---

### 2-2. virattt/ai-hedge-fund (⭐ 60,033)

**에이전트 19개 역할:**

```
투자 철학 페르소나 (13명):
  워런 버핏 / 찰리 멍거 / 벤 그레이엄 / 피터 린치 / 피셔 / 캐시 우드
  빌 애크먼 / 마이클 버리 / 나심 탈레브(블랙스완·테일리스크) /
  아스와스 다모다란(가치평가) / 스탠리 드러켄밀러(매크로)
  모니시 파브라이(단디) / 라케시 준준왈라(인도 시장)

기능 에이전트 (6명):
  Valuation Agent  / Sentiment Agent / Fundamentals Agent / Technicals Agent
  Risk Manager     / Portfolio Manager (최종 주문 생성)
```

**핵심 특징:**
- 각 철학 페르소나가 독립 신호 → Risk Manager가 포지션 한도 계산 → PM이 최종 주문
- "system does not actually make any trades" — 교육/연구용 명시
- `--ollama` 플래그로 로컬 LLM 지원

**V3 관련 포인트:** 나심 탈레브 에이전트(테일 리스크·블랙스완 집중)처럼 **리스크 전용 페르소나**를 OllamaAdvisor에 주입하는 패턴. PM이 최종 결정이지만 실주문 없음 = V3 구조와 동형.

---

### 2-3. simonlin1212/TradingAgents-astock (⭐ 1,176) — KR 적용 최대 참고

**A주 특화 7개 에이전트:**

```
Market Analyst      — 기술 지표
Social Analyst      — 소셜 감성
News Analyst        — 뉴스
Fundamentals Analyst — 재무 분석
Policy Analyst      — 규제/정책 (A주 특화)
Hot Money Tracker   — 游자(단기 큰손) 추적 (A주 특화)
Lockup Monitor      — 해금 일정 (A주 특화)
```

**아키텍처:**
```
7 Analyst 리포 생성
  → Bull vs Bear 투자 디베이트 (N 라운드)
  → Research Manager (deep_think_llm) 종합
  → Trader (A주 제약: T+1, 가격제한, 최소 수량)
  → Aggressive ↔ Conservative ↔ Neutral 3자 리스크 디베이트
  → Portfolio Manager (deep_think_llm) 최종 결정
```

**핵심 설계 포인트 (V3 직결):**
- 내부 디베이트는 영문 유지 → 최종 리포트만 중문 출력 (추론 품질 보존)
- A주 특화 agent(정책/游자/해금) = KR에서는 DART 공시감시/외국인매매추적/보호예수 해당
- Alpha 벤치마크 = CSI 300 (KR = KOSPI 200)

---

### 2-4. olaxbt/ai-market-maker (⭐ 1,608)

**Risk Guard 구조 — V3 RiskEngine과 직접 대응:**

```
Research Desks: Market Scan / Technical Analysis / Statistical Alpha / Sentiment
Alpha Generation: 신호 합성 + 투자 thesis 구성
Portfolio Management: 리스크 가중 배분, 거래 사이징
Risk Guard: 최종 안전 레이어 (모든 것 거부 가능)
Execution: Risk Guard 승인 시에만 실행
```

**핵심:** "Risk Guard has final veto power, not just logging." — V3 RiskEngine HARD BLOCK과 완전 동형. 에이전트 인터페이스 표준화: 모든 에이전트 `Input → Process → Output → Feedback` 계약 준수.

---

### 2-5. pipiku915/FinMem-LLM-StockTrading (⭐ 908, ICLR Workshop)

**3-모듈 아키텍처:**
```
Profiling     — 에이전트 특성 정의 (character design, 위험 허용도 등)
Memory        — 계층적 기억 처리
  Short-term: 당일 시장 데이터/뉴스
  Mid-term:   주간 패턴
  Long-term:  자가진화 전문 지식
Decision      — 기억 → 투자 결정 변환
```

**핵심:** 인간 트레이더의 인지 구조를 모방한 기억 레이어. "cognitive span 조절 가능"(단기/중기 기억 보존 기간 config). 自가진화(self-evolve) — 새 투자 신호에 민첩 반응, 지식 지속 정제. arXiv 2311.13743.

---

### 2-6. AI4Finance-Foundation/FinGPT (⭐ 20,484)

**핵심 접근:**
- 금융 도메인 파인튜닝 LLM (RLHF 포함)
- BloombergGPT($3M 학습)와 달리 가벼운 어댑테이션(<$300/파인튜닝)
- 주요 태스크: 감성분석, 예측, 주가 움직임 예측, 리스크 평가
- FinGPT-Forecaster: 티커+날짜→다음주 가격 예측 데모

**V3 관련:** OllamaAdvisor에 FinBERT/FinGPT 계열 로컬 모델 교체 시 DART 공시문·뉴스 헤드라인 감성 정확도 향상 가능.

---

## 3. 에이전트 프롬프트 패턴 (V3 차용 가능)

### 3-1. 페르소나 기반 프롬프트 (virattt/ai-hedge-fund)

**패턴:** 각 에이전트에 특정 투자 철학/캐릭터를 시스템 프롬프트로 주입.

```
예시 (나심 탈레브 에이전트 시스템 프롬프트 추정 패턴):
"You are a risk analyst inspired by Nassim Taleb's philosophy.
Focus on tail risks, black swan events, and asymmetric payoffs.
You are deeply skeptical of models that underestimate rare events.
Output: (1) identified tail risks, (2) probability estimate, (3) impact assessment."
```

**V3 적용:** OllamaAdvisor에 "너는 하락장 전문가다. 현재 포지션의 블랙스완 시나리오를 3개 제시하라" 형태의 역할 고정 시스템 프롬프트 추가.

### 3-2. 구조화 디베이트 (TauricResearch + simonlin1212)

**패턴:** 같은 데이터를 Bull/Bear 에이전트에게 독립 분석시킨 후 N 라운드 교차 반증.

```
Round 1: Bull → Bear에게 공격 포인트 제시
Round 2: Bear → Bull의 주장에 반증
Round 3: Research Manager가 디베이트 수렴 → 투자 계획
```

**V3 적용:** deep-review 하니스의 find→refute 2단 구조가 이것과 동형. CandidateBrief에 "이 종목의 bear case 3가지를 먼저 열거하라" 섹션 추가.

### 3-3. 두 수준 LLM 분리 (TauricResearch/simonlin1212)

**패턴:**
```
quick_think_llm — 모든 애널리스트, 트레이더, 리스크 토론자 (빠른 판단)
deep_think_llm  — Research Manager, Portfolio Manager (글로벌 통합, 최종 결정)
```

**V3 적용:** CandidateBrief(설명 생성)은 경량 모델, "이 포트폴리오 전체 리스크 평가"는 대형 모델 — 이미 V3가 Ollama(로컬 경량) vs 향후 GPT 옵션으로 나뉘어 있어 동형.

### 3-4. Input→Process→Output→Feedback 계약 (olaxbt/ai-market-maker)

**패턴:** 모든 에이전트가 동일한 4단계 인터페이스를 준수.

```python
class AgentContract:
    input_spec:    # 받는 데이터 타입, 필드
    process:       # 분석 로직 (LLM or deterministic)
    output_spec:   # 반환 데이터 타입, 필드
    feedback_hook: # 결과 받고 다음 실행에 반영
```

**V3 적용:** OllamaAdvisor의 현재 `fail-soft` 반환을 이 계약으로 명시화. 특히 `feedback_hook`이 V3 `improvement_loop`/`verdict` 경로와 연결 포인트.

### 3-5. 기억 계층화 (FinMem)

**패턴:**
```
단기 기억 (Short-term): 당일 시세·뉴스 → 매 결정마다 전부 사용
중기 기억 (Mid-term) : 최근 N일 패턴 → 우선순위 요약 후 사용
장기 기억 (Long-term): 학습된 도메인 지식 → 시스템 프롬프트에 고정
```

**V3 적용:** CandidateBrief에 `thesis_store`(watchlist 추적) 데이터를 단기/중기로 분류해 LLM 컨텍스트에 다르게 주입 — "이 종목은 3일째 READY 상태, score_history 상승 중" 중기 기억으로.

### 3-6. Cold·적대 프레이밍 (V3 deep-review 이미 보유, 타 repo 미보유)

**V3 기존 패턴 — 외부 repo 대비 강점:**
- V3 `deep-review.js`의 "저자 결론을 reviewer에 먹이지 않는다" 규율이 타 repo에는 부재.
- TradingAgents는 결정 로그를 PM 프롬프트에 주입하는데, 이것이 anchoring 편향 원인이 될 수 있음.

---

## 4. V3 적용 아이디어

### 아이디어 1: OllamaAdvisor 페르소나 시스템 프롬프트 분기

**현황:** OllamaAdvisor가 단일 프롬프트로 종목 설명·조언 생성.

**제안:** `CandidateItem.archetype`에 따라 시스템 프롬프트 페르소나를 분기.
- `SWING_TREND_FOLLOW` → "추세 추종 전문가, 모멘텀 지속성에 집중"
- `VALUE_PULLBACK` (설계 중) → "가치투자자, Piotroski + 지지선 관점"
- `CONTEXT_ONLY` (bearish 패턴) → "리스크 분석가, 이 종목이 위험한 이유 3가지"

**제약 준수:** LLM 주문권 없음 원칙 불변. 출력 = 설명 텍스트만, RiskEngine HARD BLOCK 무영향.

### 아이디어 2: Bear Case 섹션 의무화 (CandidateBrief)

**현황:** `CandidateBrief`가 7섹션 계약(긍정 편향 가능성).

**제안:** 섹션 8 "잠재 위험 / Bear Case" 추가. 프롬프트:
```
"이 종목에 투자하지 말아야 할 이유를 3가지 제시하라.
각 이유에 구체 데이터(레벨, 거래량, 패턴)를 근거로 하라."
```

**근거:** TauricResearch Bull/Bear 디베이트 패턴. V3에서 LLM이 bear case를 강제 생성하면 트레이더(대표님)가 balanced view 획득. 주문 결정은 여전히 인간.

### 아이디어 3: 결정 로그 → CandidateBrief 피드백 루프

**현황:** thesis_store가 score_history 누적하나 LLM 컨텍스트에 미주입.

**제안:** CandidateBrief 생성 시 thesis.score_history(최근 3일), thesis.maturation_state("READY" 등)를 LLM에 주입. 프롬프트:
```
"이 종목은 {days_tracked}일 추적 중, 현재 상태: {state}.
최근 스코어 추이: {score_history_summary}.
이 맥락을 고려해 오늘의 관찰 포인트를 설명하라."
```

**TradingAgents의 결정 로그 피드백과 동형.** V3는 이미 thesis_store가 있어 데이터 준비 완료.

### 아이디어 4: KR 특화 에이전트 추가 검토 (simonlin1212 참고)

**A주 특화 → KR 매핑:**
| A주 에이전트 | KR 대응 | 구현 상태 |
|---|---|---|
| Policy Analyst (정책/규제) | DART 공시 감시 (DISCLOSURE_BLOCK) | 완료 |
| Hot Money Tracker (游자) | 외국인/기관 매매 추적 (broker_flow) | 탐색 중 |
| Lockup Monitor (해금) | 의무보유확약 해제 일정 | 미구현 |

**현실적 범위:** broker_flow가 이미 V3 데이터 파이프라인에 있음(신용잔고/외국계 2종). LLM Advisor가 "오늘 외국인 매도 우세, 이 종목 진입 주의" 문구를 자동 생성하는 수준은 즉시 가능.

### 아이디어 5: Risk Guard 명시적 veto 로그

**현황:** RiskEngine이 HARD BLOCK을 반환하나 LLM 레이어가 이를 모름.

**제안:** RiskEngine BLOCK 사유를 OllamaAdvisor 컨텍스트에서 제외(이미 차단됐으므로 불필요)하되, `OrderTickReport`에 "RiskGuard veto reason" 필드로 대시보드 노출. `ai-market-maker`의 "full traces, reasoning logs" 패턴.

**주의:** order-path 변경이므로 구현 시 `/codex-safety` 필수. 현재 단계에서는 측정/관찰 용도만.

---

## 5. 제외 / 주의

### 5-1. LLM이 직접 실거래 결정하는 구조 (V3 원칙 위반)

| 리포 | 위반 포인트 |
|---|---|
| [ygwyg/MAHORAGA](https://github.com/ygwyg/MAHORAGA) ⭐826 | LLM 분석 → Alpaca 실주문 직결. LLM이 주문권자. V3 "LLM=Advisor, 최종 주문권자 아님" 원칙 위반 |
| [Circuit-LLM/circuit-agent](https://github.com/Circuit-LLM/circuit-agent) ⭐3 | Solana에서 LLM이 직접 스캔→매수→모니터링 |
| [bakernyc/autonomous-trading-agent](https://github.com/bakernyc/autonomous-trading-agent) ⭐3 | Claude Code + Robinhood MCP = LLM이 직접 주문 |

**V3 원칙:** LLM 출력은 반드시 JSON schema 검증 → illegal action 무시 + 로그. RiskEngine hard check → OllamaAdvisor review → PolicyArbiter 최종(human-in-loop).

### 5-2. 백테스트 없는 hype repo

| 리포 | 주의 사항 |
|---|---|
| [Sparnex13/trading-agent](https://github.com/Sparnex13/trading-agent) ⭐4 | "$40 → $1000 in 30 days" — 검증된 백테스트 없음, 과장 광고 |
| [DaviddTech/ai-trading-agent](https://github.com/DaviddTech/ai-trading-agent) ⭐17 | Pine Script 작성 자동화 도구, 실제 에이전트 구조 없음 |

### 5-3. look-ahead 위험 있는 학술 repo

- FinMem(⭐908): 학술 페이퍼 구현, train/test split이 있으나 실전 KR 시장에 그대로 적용 시 look-ahead 검토 필요.
- FinGPT-Forecaster: "다음 주 가격 예측" — V3 원칙 G(검증된 데이터 기반 운영 결정) 적용 전까지 봇 로직 반영 금지.

### 5-4. 과적합 위험

- TradingAgents: LLM이 비결정론적(같은 티커·날짜도 매번 다른 결과). "temperature 낮춰도 reasoning model은 무시" — 실전 일관성 보장 불가.
- virattt/ai-hedge-fund: 19개 에이전트 합의가 단일 철학보다 반드시 낫다는 증거 없음. 다수결 환각 위험.

---

## 부록: 수집 통계

- 수집 일자: 2026-06-14 (gh search 실출력)
- 수집 키워드: "LLM trading agent", "ai hedge fund", "autonomous trading agent", "TradingAgents", "FinAgent", "FinGPT", "FinRL"
- 확인 repo 수: 약 120개 (dedupe 후 상위 선별)
- README 실독: TauricResearch/TradingAgents, virattt/ai-hedge-fund, simonlin1212/TradingAgents-astock, olaxbt/ai-market-maker, ygwyg/MAHORAGA, pipiku915/FinMem-LLM-StockTrading, 51bitquant/ai-hedge-fund-crypto, DVampire/FinAgent, AI4Finance-Foundation/FinGPT
- star 수·URL·언어·설명: 전부 gh 실출력 복붙. 추정 없음.
