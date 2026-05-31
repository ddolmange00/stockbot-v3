# 스톡봇(STOCKBOT V3) 전용 보완 레포트

> 대상: STOCKBOT V3 — KR 주식, KIS 모의투자, rule-based + adaptive threshold
> 출처: 트위터 좋아요 자료 6배치 분석([liked_posts_report.md](liked_posts_report.md))
> 작성: 2026-05-30
> 성격: 기존 코드베이스에 대한 **구체 보완 패치 목록** (신규 설계 아님)

---

## 0. 먼저 — 자료 대조로 검증된 V3 강점 (건드리지 말 것)

| 강점 | 외부 모범 대조 | 결론 |
|---|---|---|
| `DataFeedProtocol`(seam③) 동일코드 백테스트/라이브 | Nautilus Trader 핵심철학과 일치 | V2 "백테스트≠봇" 사고의 구조적 해답. **보존** |
| LLM = advisor only, 최종주문 금지 | Man Group(AI=throughput/인간=judgment), FinRL·TradingAgents와 반대로 안전 | **유지** |
| rule-based + rolling-percentile 적응 | FinRL DRL(과적합·blackbox) 대비 설명가능 | **유지** |
| paper/counterfactual 방화벽 + 이중게이트 | Freqtrade dry-run/live, "paper trading 필수" | **유지** |

이 4개는 자료가 오히려 V3 방향이 옳다고 확인해 준 항목이다. 보완이 아니라 보존 대상.

---

## 1. 트레이딩 보완 (우선순위순)

### 1-A. Monte Carlo 유의성 게이트 〔신규, 오버피팅 방화벽〕
- **근거:** 배치 #1(기관 6단계 파이프라인 Stage 5), 배치 #5(Jesse 백테스트 충실도).
- **무엇:** playbook/candidate_type별로 V3 *실제* 진입조건(activation+watcher+risk+sizer)을 결정론 ReplayFeed로 1000경로 시뮬 → Sharpe가 랜덤전략 분포 상위 5%인지 검정. 미달 playbook은 RiskEngine hard-block으로 비활성.
- **구현:** 기존 ReplayFeed + EntryDecider 재사용. 통계검정은 손수 짜기보다 **vectorbt** 등 성숙 라이브러리 활용 검토(단 의존성 추가 신중).
- **위치/시점:** Phase 6 이후 별도 슬라이스. 외부 데이터 의존 0.
- **V3 원칙 연결:** 원칙 G(백테스트 결과로 ON/OFF 결정 전 "봇 로직 그대로 반영 검증").

### 1-B. Sharpe 저하 / 모델 drift 모니터 → 킬스위치 추가 트리거 〔기존 확장〕
- **근거:** 배치 #1 `check_system_health`(`sharpe_z < -2.0 → HUMAN REVIEW`), 배치 #6("모델 drift 모니터링 필수"가 업계 로드맵 공통 경고).
- **무엇:** 현 kill_switch/일일손실 MTM은 drawdown 기반만. "수익률은 안 깨졌지만 롤링 Sharpe/신호 품질이 통계적으로 열화(drift)" 상태를 못 잡음. 롤링 Sharpe z-score 트립을 추가 트리거로.
- **구현:** S6 "일일손실 MTM→킬스위치"에 결합. 출력은 *자동 종료 아님* → HUMAN REVIEW 플래그(기관 패턴 그대로).
- **시점:** S6와 함께 또는 직후. (배치 #6으로 정당성 강화됨.)

### 1-C. 레짐-조건부 사이징 〔기존 연결〕
- **근거:** 배치 #1 Use Case 5(regime-aware position sizing).
- **무엇:** "고변동성 위기 레짐에선 같은 사이즈가 과대." 현재 RiskSizer(리스크예산 고정)+adaptive threshold는 레짐별 사이즈 곱셈이 없음.
- **구현:** candidate_type_classifier·regime specialist(현 stub)를 RiskSizer 입력으로 연결. 레짐 확률 → 사이즈 곱셈계수.
- **시점:** regime specialist 실구현 이후(현재 stub이라 선행작업 필요). 후순위.

### 1-D. (후순위) alt-data sentiment → 구조화 신호
- **근거:** 배치 #1 Use Case 2(earnings JSON 추출), 배치 #5(FinGPT, FinceptTerminal alt-data), 배치 #6(OpenBB 데이터 플랫폼).
- **무엇:** 뉴스/공시 sentiment를 구조화 JSON 신호로 → EVENT/catalyst classifier 입력. 데이터 소스로 OpenBB 참고 가능.
- **판정:** KR 모의투자 단계엔 과함. PHASES 후순위 메모로만. 도입 시 Ollama advisor 경유(LLM 최종주문 금지 유지).

### 1-E. (후순위·창의) 다중 페르소나 advisor
- **근거:** 배치 #6 virattt/ai-hedge-fund(가치/성장/역발상 페르소나 LLM 에이전트).
- **무엇:** Ollama advisor를 단일이 아닌 다중 페르소나 렌즈(가치/성장/역발상)로 평가 → 합의/이견 표면화. 단 **조언만, 최종주문 금지 유지.**
- **판정:** 흥미롭지만 후순위. LLM 의존 증가 주의.

---

## 2. 개발 운영(dev-ops) 보완 (우선순위순)

### 2-A. `permissions.deny`로 비밀 OS층 차단 〔우선순위 최상〕
- **근거:** 배치 #2 Indu #10("Claude-side 보호만 의존 말 것").
- **무엇:** security.md "비밀 출력 금지"가 지금은 Claude-side 원칙뿐. `.env`, `env/`, KIS 키 경로를 `permissions.deny`에 등재 + OS층 보호 병행.
- **시점:** 즉시 가능. 보안 직결.

### 2-B. SessionStart 훅으로 Phase 상태 동적 주입
- **근거:** 배치 #2 Indu #11(거대 CLAUDE.md 회피).
- **무엇:** CLAUDE.md "현재 단계" 표가 비대. git 브랜치/Phase status/PHASES 다음 항목을 세션 시작 시 훅으로 주입 → CLAUDE.md lean 유지.
- **주의:** workflow.md "세션 시작 루틴"과 결합. CLAUDE.md 200줄 상한 규칙 보조.

### 2-C. MCP/플러그인 프루닝
- **근거:** 배치 #2 Indu #9·#14(미사용 MCP 토큰 누수).
- **무엇:** V3 개발 세션엔 Notion·Zapier·Chrome 등 대부분 불요 → 세션별 활성화로 컨텍스트 절감.

### 2-D. 안전 핵심 모듈 교차모델 적대 리뷰 〔옵션〕
- **근거:** 배치 #2(codex-plugin-cc `/codex:adversarial-review`), 배치 #4(ultracode/Dynamic Workflows).
- **무엇:** risk_engine/order_state_machine/kill_switch를 *다른 연구소 모델*에게 독립 적대 검증. workflow.md "독립 검증" 강화.
- **시점:** **S8 Risk Reviewer**(주문경로 완성 후 필수)·b3-④ 셰이크아웃 전. 토큰 비용 큼 → 안전 핵심 단계 한정. ChatGPT 구독·플러그인 필요. **대표님 결정.**

### 2-E. (후순위) CodeGraph류 코드 인덱싱
- **근거:** 배치 #3.
- **판정:** 광고 수치(-92%/71%) 미검증, Python 지원 미확인. workflow.md "grep 먼저" 원칙과 같은 목표지만 도입 전 실측 필수. 후순위.

---

## 3. 권고 우선순위 종합

| 순위 | 항목 | 시점 |
|---|---|---|
| 1 | `permissions.deny` 비밀 OS차단 (2-A) | 즉시 |
| 2 | Sharpe 저하 모니터 (1-B) | S6 직후 |
| 3 | SessionStart 훅 + MCP 프루닝 (2-B/2-C) | 단기 |
| 4 | 교차모델 적대 리뷰 (2-D) | S8 / b3-④ |
| 5 | MC 유의성 게이트 (1-A) | Phase 6 이후 |
| 6 | 레짐-조건부 사이징 (1-C) | regime 실구현 후 |
| 7 | alt-data / CodeGraph (1-D/2-E) | 후순위·미정 |

**도입 금지/보류 명시:** FinRL식 DRL, agent-decision-maker, 크립토 거래소 연동(CCXT), HFT 저지연 — V3 철학·시장(KR)·단계와 맞지 않음.
- **QuantDinger식 "자율 진화·자동 파인튜닝 트레이더"(배치 #6) = 명시적 금지.** 자동 진화는 과적합 + 설명가능성 상실 → 원칙 G와 정면 충돌. V3는 rule-based + 설명가능 adaptive threshold 고수.
