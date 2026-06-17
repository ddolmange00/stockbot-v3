# 크립토봇 전용 보완 레포트 (청사진)

> 대상: 크립토 자동매매봇 (현재 이 레포에 크립토 코드베이스 없음 → **신규 청사진**)
> 출처: 트위터 좋아요 자료 6배치 분석([liked_posts_report.md](liked_posts_report.md))
> 작성: 2026-05-30
> 성격: 자료 기반 추천 스택 + **STOCKBOT V3에서 검증된 안전원칙 이식**

---

## 0. 전제 / 스코프

- 이 레포(STOCKBOT V3)에는 크립토 코드가 없다. 따라서 이 문서는 "기존 코드 패치"가 아니라 **신규 빌드 청사진**이다.
- 크립토봇은 V3와 **별도 프로세스/레포**로 둘 것 (V3 아키텍처 원칙: 프로세스 분리, KIS 키와 거래소 키 혼합 금지).
- 가장 큰 이식 자산 = V3가 V2 사고를 통해 얻은 **안전 설계 원칙**. 기술 스택은 자료의 성숙 오픈소스를 활용.

---

## 1. 크립토 ≠ 주식: 구조적 차이 (먼저 인지)

| 항목 | KR 주식(V3) | 크립토 |
|---|---|---|
| 거래시간 | 09:00–15:20 KST (세션게이트) | **24/7 무휴장** |
| 거래소 | KIS 단일 | CCXT 다거래소 (Binance/Bybit 등) |
| 변동성 | 상대적 낮음 | 극단적, 갭·청산 캐스케이드 |
| 데이터 | 분단위 충분 | 틱·초단위 흔함 |
| 안전 함의 | 마감이 자연 서킷 | **무휴장 → supervisor/킬스위치가 훨씬 중요** |

→ 24/7이므로 V3의 `is_kr_continuous_session` 같은 time-gate는 부적합. 대신 **상시 가동 + 강한 자동 안전장치**가 핵심.

---

## 2. 추천 스택 (자료 기반)

### 베이스 프레임워크 — 둘 중 택1
- **Freqtrade** (배치 #5, ★50k+): Python+CCXT, dry-run/live, FreqAI(ML 재훈련), 백테스트·하이퍼옵트, Telegram/WebUI. **초~중급, 실전 검증 풍부 → 1차 추천.**
- **Nautilus Trader** (배치 #5, ★9k+): Rust코어+Python, 이벤트드리븐, **백테스트==라이브 동일코드**, 저지연. **고빈도/저지연 지향 시.**
- **Hummingbot** (배치 #6): 마켓메이킹·아비트라지 특화. *전략이 MM/아비트라지일 때만* 고려. 일반 추세/평균회귀면 불요.
- 권고: 빠른 실전·커뮤니티 → Freqtrade. 성능·아키텍처 엄밀 → Nautilus. 처음엔 Freqtrade.

### 데이터/연동 (배치 #6)
- **CCXT** 다거래소. 한국: **업비트/빗썸** CCXT 연동 후 글로벌 확장.
- **OpenBB**: 금융 데이터 플랫폼, AI 에이전트 연동 — 리서치/대체데이터 소스 참고.

### 백테스트/검정
- Jesse(정확도) 또는 vectorbt. + **Monte Carlo 유의성 검정**(배치 #1 Stage 5) 필수.

### AI 층 (선택)
- **ML:** FreqAI(Freqtrade 내장) — 분류/회귀/NN 실시간 재훈련.
- **멀티에이전트 신호 발굴:** 배치 #1 AlphaGPT식 4-에이전트 루프(생성→**적대적 챌린저**→백테스트→휴먼게이트). Claude Code 스킬로 구현 가능.
- **멀티 페르소나 분석:** 배치 #6 TradingAgents(Analyst/Trader/Risk Manager), virattt/ai-hedge-fund(가치/성장 페르소나) 참고 — *조언·분석만, 최종주문 금지.*
- **sentiment:** FinGPT/TradingAgents 참고.

### ⚠️ 안티패턴 (배치 #6 — 도입 금지)
- **QuantDinger식 "AI 자율 진화·자동 파인튜닝 트레이더"**: 자동 진화 = 과적합 + 설명가능성 상실. 크립토 노이즈에선 더 위험. V3 교훈(원칙 G)상 **금지.**

---

## 3. V3에서 이식할 안전 원칙 (이게 핵심)

크립토는 변동성·24/7 때문에 안전이 더 절실하다. V3가 이미 만든 다음을 그대로 이식:

1. **dry-run/live 방화벽 + 명시적 실행모드** — Freqtrade dry-run = V3 shadow/counterfactual. 기본은 주문 없는 기록 모드, 주문 가능 모드는 별도 명시(`TradingSystemMode`식) + attended 확인으로만 열 것. live 전 **paper trading 필수**(자료 위험경고 일치).
2. **LLM = advisor only, 최종주문 금지** — TradingAgents는 LLM이 trader지만, V3 교훈상 **결정권은 룰+리스크엔진**. LLM은 sentiment/veto/설명만.
3. **rule-based 우선, RL 신중** — FinRL DRL은 과적합·blackbox. 크립토 노이즈에선 더 위험. adaptive threshold 우선.
4. **킬스위치 + drawdown HALT + Sharpe 저하 모니터** — 배치 #1 `check_system_health` 이식. **24/7이라 자동 트립이 V3보다 더 중요.** 무휴장 = 사람이 못 볼 때 사고 → supervisor(crash-restart+서킷브레이커) 필수.
5. **백테스트==라이브 동일코드 seam** — V3 DataFeedProtocol 패턴 이식 → "백테스트≠봇로직" 사고 방지.
6. **provenance/run_id 각인, atomic 영속** — V2 추적불가 사고 대응 이식.
7. **비밀 분리** — 거래소 API 키 OS층 차단(`permissions.deny`), 한 프로세스 한 거래소 키.

---

## 4. 권장 빌드 순서

| 단계 | 내용 |
|---|---|
| 1 | Freqtrade dry-run으로 단일 거래소(CCXT) 데이터·백테스트 환경 구축 |
| 2 | rule-based 전략 + 비용·슬리피지·청산 반영 엄밀 백테스트 |
| 3 | **MC 유의성 검정**으로 노이즈 전략 필터 |
| 4 | 킬스위치/drawdown HALT/supervisor/Sharpe 모니터 안전층 (24/7 대비) |
| 5 | (선택) FreqAI ML 또는 멀티에이전트 신호발굴 + **휴먼게이트** |
| 6 | LLM advisor(sentiment/veto) 결선 — 최종주문 금지 |
| 7 | paper(dry-run) **최소 3~6개월**(배치 #6 권고) → 소액 live 셰이크아웃(attended). 운영 내내 **모델 drift 모니터링 필수** |

---

## 5. 도입 금지/주의

- **agent-decision-maker(AI-Trader류)** — 무휴장·고변동성에서 인간 게이트 없는 자율 트레이딩은 사고 시 손실 무제한. 금지.
- **레버리지/선물 자동화** — 청산 리스크. 초기엔 현물 dry-run만.
- **광고 별점·수치 맹신** — 배치 자료 별점은 인용·미검증. 실측 후 채택.
- **V3 코드와 혼합 금지** — 별도 레포·프로세스·키. 의존성 단방향.

---

## 6. 한 줄 결론

기술 스택은 **Freqtrade(+CCXT, FreqAI) 베이스**, 검정은 **MC 유의성**, AI는 **멀티에이전트 신호발굴(휴먼게이트)** 또는 ML — 그러나 진짜 차별화는 **V3가 V2 사고로 얻은 안전 원칙(dry-run 방화벽·LLM advisor·킬스위치·동일코드 seam)을 24/7 환경에 맞춰 더 강하게 이식**하는 것이다.
