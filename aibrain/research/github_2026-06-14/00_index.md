# GitHub 핫 리포 자료조사 — 인덱스 (2026-06-14 수집)

> **목적**: STOCKBOT V3(한국 주식 자동 스캐너/트레이더) 관련 GitHub 핫 리포를 주제별로 수집·정리해
> 우리 구현을 외부 best practice와 비교하고 개선 후보를 발굴한다.
> **수집 방법**: `gh search repos`(실제 메타데이터) + 상위 repo README 직접 확인. 병렬 리서치 에이전트 7개.
> **수집 시점**: 2026-06-14. ⭐ 수치는 이 시점 실측(이후 변동).
>
> ⛔ **환각 가드(원칙 A)**: 모든 repo 이름·⭐·URL은 `gh` 실출력에서만 기재. 메인(Claude)이 핵심·무명 repo
> 17건을 `gh repo view`로 재검증 완료 — 환각 0건 확인.
> ⚠️ **원칙 G**: 여기 수집된 어떤 기법도 **아직 V3에 채택/가중하지 않았다**. 전부 forward edge 측정
> (DSR/PBO/purged-CPCV) 통과 후에만 family에 가중한다. 이 폴더는 "측정 후보 풀"이지 "적용 결정"이 아니다.

---

## 주제별 파일

| # | 주제 | 파일 | Top 3 리포 (⭐) |
|---|---|---|---|
| 01 | 차트분석·패턴인식·기술적분석 | [01_chart_analysis.md](01_chart_analysis.md) | wilsonfreitas/awesome-quant(26.8k) · TA-Lib/ta-lib-python(12.0k) · atilaahmettaner/tradingview-mcp(3.1k) |
| 02 | 매매 알고리즘·퀀트·백테스팅 | [02_algo_backtest.md](02_algo_backtest.md) | microsoft/qlib(44.4k) · mementum/backtrader(22.0k) · polakowo/vectorbt(7.9k) |
| 03 | 포지션·리스크 관리·자금관리 | [03_position_risk.md](03_position_risk.md) | PyPortfolioOpt(5.8k) · dcajasn/Riskfolio-Lib(4.3k) · skfolio/skfolio(2.0k) |
| 04 | AI 에이전트·LLM 트레이딩·프롬프트 | [04_ai_agent_llm.md](04_ai_agent_llm.md) | TauricResearch/TradingAgents(85.8k) · virattt/ai-hedge-fund(60.0k) · AI4Finance/FinGPT(20.5k) |
| 05 | 진입/청산 타이밍·신호·시나리오 | [05_entry_exit_scenario.md](05_entry_exit_scenario.md) | je-suis-tm/quant-trading(10.1k) · bennycode/trading-signals(954) · IlJuniorlI/TradingBot(6, 밀도 최고) |
| 06 | 시장분석·레짐감지·스크리너 | [06_market_regime.md](06_market_regime.md) | bankrollhunter/market-breadth(227) · tubakhxn/Market-Regime-Detection(106) · jeffreyrdcs/stock-vcpscreener(79) |
| 07 | 한국시장 특화(KIS/KRX/pykrx/DART) | [07_korea_market.md](07_korea_market.md) | FinanceData/FinanceDataReader(1.5k) · sharebook-kr/pykrx(1.0k) · FinanceData/OpenDartReader(454) |

---

## 교차 핵심 발견 (V3 직결 우선순위)

### 🥇 즉시 가치 — V3 인프라 직접 비교/교차검증
- **microsoft/qlib (44.4k)** — Point-in-Time DB·IC/ICIR 전체 퀀트 파이프라인. V3 rank-IC/ICIR·look-ahead 게이트의 산업 표준 레퍼런스.
- **mlfinlab (hudson-and-thames)** — V3가 구현한 DSR·PBO·purged-CPCV의 **원전 구현체**. ⚠️유료 라이선스(All Rights Reserved) → **수식 비교만**, 코드 차용 금지.
- **alphalens** — look-ahead 경계 처리 방식이 V3 `anchor=last_seen` 결정의 **독립 교차검증** 자료.
- **FinanceData/FinanceDataReader (1.5k) + sharebook-kr/pykrx (1.0k)** — 한국 시세/재무/수급. V3가 아직 안 쓰는 **ECOS(BOK 매크로) 래퍼**, 외국인/기관 매매동향 보강 후보.

### 🥈 측정 후보 — 우리에게 없는 기법(전부 원칙 G 게이트)
- **진입/청산 (05)**: time-stop(N봉 횡보 scratch)·breakeven+peak-giveback 2단 수익보호·adaptive ladder TP(scale-out)·same-level block(연속손절 차단) — 4종 모두 V3 미구현. `IlJuniorlI/TradingBot`에 실파라미터 있음.
- **리스크 (03)**: Riskfolio-Lib CDaR(조건부 드로다운)로 V3 8% 고정 drawdown breaker를 동적 보정 + quarter-Kelly를 ATR 사이징과 `min()` 상위캡 결합.
- **레짐 (06)**: 섹터별 breadth σ로 "하락장이지만 진입 가능한 구간"을 정량 분리 → RG-M1 cohort axis 확장.
- **차트 (01)**: 단봉 캔들 확인봉(Hammer/Engulfing 5종)을 구조적 패턴 16종의 entry-trigger 보강 opt-in.

### 🥉 LLM/에이전트 (04) — 프롬프트·검수 하니스 차용 (주문권 금지 원칙 불변)
- **TauricResearch/TradingAgents (85.8k)**: 애널리스트/리서치/리스크/PM 역할분담 멀티에이전트(arXiv) — V3 멀티에이전트 검수 하니스 대조.
- **virattt/ai-hedge-fund (60.0k)**: 19개 투자철학 페르소나 — OllamaAdvisor 페르소나 분기 + CandidateBrief "Bear Case 3종" 의무화 아이디어.

---

## 정직한 한계

1. **외부 repo의 백테스트 ≠ 우리 환경**(원칙 G). 어떤 수치·우월성 주장도 V3 데이터로 재측정 전엔 신뢰하지 않는다.
2. **라이선스 확인 필요**: mlfinlab(유료) 등 — 코드 차용 전 LICENSE 직접 확인. 본 자료는 *기법·수식 학습*용.
3. **star ≠ 품질**: 무명 repo(IlJuniorlI/TradingBot ⭐6)가 밀도 최고인 사례 있음. star 정렬은 발굴 도구일 뿐.
4. **크립토/FX 전용 다수**: KR 주식·KIS 제약에 안 맞는 부분은 각 파일 "제외/주의" 섹션에 기록.

---

## 다음 행동 (제안 — 측정 우선)
- 이 자료 풀에서 **측정 후보 1~2건 선택** → family 비운 채 forward verdict 측정 → DSR/PBO 통과 시에만 가중.
- 한국 데이터 보강(ECOS/외국인·기관 수급)은 probe 게이트 후 substrate부터.
- 후속 스캔 시 같은 폴더 컨벤션(`aibrain/research/github_<date>/`)으로 누적.
