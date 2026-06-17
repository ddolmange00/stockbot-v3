# 트위터 좋아요 → STOCKBOT V3 적용 분석 레포트

> 출처: 대표님이 좋아요 누른 트위터 게시글 (텍스트 직접 전달)
> 시작: 2026-05-30 / 누적 업데이트 문서
> 목적: 각 게시글에서 V3에 적용 가능한 것 추출 → 적용 권고 / 갭 / 창의 제안

---

## 진행 현황

| 배치 | 게시글 수 | 분석일 |
|---|---|---|
| #1 | 3건 (Roan AI워크플로우 / FinceptTerminal / Tracy Profiler) | 2026-05-30 |
| #2 | 3건 (Claude 25-setup / codex-plugin-cc / Indu 18-settings) — 개발 dev-ops 주제 | 2026-05-30 |
| #3 | 2건 (react-doctor / CodeGraph) — 개발 도구 | 2026-05-30 |
| #4 | 1건 (Claude Code Dynamic Workflows / ultracode) — 개발 dev-ops | 2026-05-30 |
| #5 | 1건 (퀀트/자동매매 GitHub 레포 큐레이션: Freqtrade·FinRL·Nautilus 등) — 트레이딩 | 2026-05-30 |
| #6 | 1건 (#5 확장판 + 멀티에이전트/LLM 트렌드: ai-hedge-fund·QuantDinger·Hummingbot·OpenBB 등) — 트레이딩 | 2026-05-30 |

---

## 누적 핵심 결론 (살아있는 요약)

### V3가 이미 보유한 기관 패턴
- 적대적 검증 (Risk Reviewer 서브에이전트 + reconciler)
- 휴먼 리뷰 게이트 (`TradingSystemMode`: 기본 `shadow_record`, 명시적 `paper_execution` + attended 셰이크아웃)
- lookahead bias 제거 원칙 (signals_assembler 날조 금지)
- "신호만 출력, 주문 직접 실행 안 함" 루프 (observe_loop = 주문 0건 구조적)
- 구조화 JSON 신호 + 스키마 검증 (contract-first, Ollama illegal action 무시)

### 확인된 미보유 갭 (외부 데이터 없이 기존 모듈로 구현 가능)
1. **Monte Carlo 유의성 검정** — 랜덤전략 1000경로 분포 대비 상위 5% 판정 (오버피팅 방화벽). *배치 #5: vectorbt/Backtrader 같은 성숙 백테스트 라이브러리로 직접 구현 가능 — 손수 짜기보다 검증된 라이브러리 활용 후보.*
2. **Sharpe 저하 모니터** — `sharpe_z < -2.0 → HUMAN REVIEW` (수익률 무손상이어도 신호 품질 열화 탐지)
3. **레짐-조건부 사이징** — 고변동성 레짐 사이즈 곱셈 축소 (candidate_type/regime stub과 RiskSizer 미연결)

### V3 강점 재확인 (배치 #5 대조로 검증됨)
- **"백테스트==라이브 동일 코드"** — Nautilus Trader의 핵심 철학. V3는 `DataFeedProtocol`(seam③) 하나로 ReplayFeed(결정론)와 KisDataFeed(라이브)를 같은 orchestrator/decider가 소비 → **이미 구현**. V2의 "백테스트≠봇로직" 사고(원칙 G)에 대한 구조적 해답을 V3가 이미 갖춤. **보존 우선.**
- **LLM = advisor only (최종 주문권 없음)** — FinRL(DRL 에이전트)·TradingAgents(LLM이 trader 역할)는 모델/에이전트를 *결정권자*로 둠. V3는 architecture.md에서 LLM 최종 BUY/SELL 금지·RiskEngine override 금지를 명문화. 배치 #1(Man Group: AI=throughput, 인간=judgment)과 동일 결론 → **V3 스탠스가 안전 측면에서 옳음, 유지.**
- **rule-based + adaptive threshold > RL** — FinRL식 DRL은 과적합·blackbox 리스크. V3의 rolling-percentile 동적 임계값은 가벼운 온라인 적응이면서 설명가능 → V3 철학(오버피팅 최소화) 유지가 맞음.

### 창의 제안 (누적)
- **MC 유의성 게이트를 후보 활성화 전 검증 단계로** — 기존 결정론 ReplayFeed + EntryDecider 재사용, 외부 의존 0, RiskEngine hard-block에 "통계적 유의성 미달 playbook 비활성" 추가 (Phase 6 이후 별도 슬라이스)
- **안전 핵심 모듈 교차모델 적대적 리뷰** (배치 #2) — risk_engine / order_state_machine / kill_switch를 codex-plugin-cc의 `/codex:adversarial-review`로 *다른 연구소 모델*에게 독립 검증. workflow.md "독립 검증" 원칙의 강화. ChatGPT 구독+플러그인 필요(옵션).

---

## 개발 운영(dev-ops) 축 — V3 개발 자체를 위한 갭/권고 (배치 #2부터)

> 트레이딩 로직과 별개. "V3를 Claude Code로 어떻게 개발·운영하는가"에 대한 것.

### V3가 이미 잘하고 있는 것 (배치 #2 글들이 설파하는 바)
- `CLAUDE.md` = 영속 프로젝트 instructions (글 #1/#4 그대로)
- `.claude/rules/*.md` = SSOT 원칙 분리 + CLAUDE.md 200줄 상한 (글 #25 master file, #11 context 분산)
- `memory/` = 결정 이력 (글 #6 context.md, 프로젝트 스코프 메모리)
- principles.md 자가검수 체크리스트 (글 #9 quality checklist)
- 서브에이전트 위임 매트릭스 (글 적대적 리뷰)

### 확인된 dev-ops 갭 (구체 적용 가능)
0. **CodeGraph류 코드 그래프 인덱싱** (배치 #3) — Python 지원 확인 시, V3 같은 다모듈 레포의 코드 탐색 토큰·시간 절감. 단 광고 수치(-92%, 71%)는 미검증. workflow.md "grep 먼저" 토큰 효율 원칙과 같은 목표 → **검토 후순위(언어 지원·실측 필요).**
1. **`permissions.deny`로 비밀 OS층 차단** — security.md는 "비밀 출력 금지"를 원칙화했으나 Claude-side 강제만. `.env`, `env/`, KIS 키 경로를 `permissions.deny`에 등재 + OS층 보호 병행(글 #10: "Claude-side 보호만 의존 말 것"). **보안 원칙과 직결, 우선순위 높음.**
2. **SessionStart 훅으로 Phase 상태 동적 주입** — CLAUDE.md "현재 단계" 표가 비대(글 #11이 경고하는 거대 CLAUDE.md). git 브랜치/Phase status/PHASES 다음 항목을 세션 시작 시 훅으로 주입하면 CLAUDE.md를 lean하게 유지. workflow.md "세션 시작 루틴"과 결합.
3. **MCP/플러그인 프루닝** — 현 세션에 Notion·Zapier·Chrome·filesystem·ollama 등 다수 MCP 연결됨(글 #14: 6개월 뒤 40K+ 토큰 누수). V3 개발 세션엔 대부분 불요 → 세션별 활성화로 컨텍스트 절감.

### 보류 (V3에 무관/낮음)
- `cache_control`(글 #16) — Anthropic API 캐싱. V3 봇은 로컬 Ollama advisor라 무관.
- `inference_geo`/workspace rate limits — 팀/빌링 세팅, 1인 개발 무관.
- 이메일/캘린더/Slack 연동(글 #1 Part3) — V3 매매봇과 무관(Telegram만 사용 중).

---

## 배치 #1 (2026-05-30)

### 1-A. Roan(@RohOnChain) — 톱 퀀트펌의 AI 워크플로우 [관련도 ★★★★★]

**요지:** Man Group AlphaGPT(4-에이전트: 가설생성→코드작성→적대적 챌린저→백테스트 평가), Bridgewater AIA Labs($2B AI펀드, AI=주결정/인간=리스크·집행), Jane Street GPU $6B 인프라. 핵심 메시지 = AI는 예측이 아니라 "아이디어→엄밀검증" 시간을 일→시간으로 압축. 6단계 파이프라인(데이터→가설→적대적챌린지→walk-forward→통계유의성→휴먼게이트), 5단계 자동/1단계(휴먼게이트) 항상 인간.

**V3 대조:**

| 기관 패턴 | V3 상태 | 판정 |
|---|---|---|
| Adversarial challenge agent | Risk Reviewer 서브에이전트 + reconciler 적대 검증 | ✅ 보유 |
| Human review gate | 기본 `shadow_record`, 명시적 `paper_execution` + attended 셰이크아웃 | ✅ 보유 |
| Walk-forward / no lookahead | principles.md + signals_assembler omit=날조금지 | ✅ 원칙화 |
| "신호만 출력, 주문 직접 X" | observe_loop 주문 0건 구조적 | ✅ 동일 설계 |
| 구조화 JSON 신호 | contract-first 스키마 + Ollama JSON 검증 | ✅ 보유 |
| check_system_health (drawdown→HALT / sharpe→REVIEW) | kill_switch + 일일손실 MTM(S6 예정) | 🔶 부분 |

**갭:** MC 유의성 검정 / Sharpe 저하 모니터 / 레짐-조건부 사이징 (위 누적 결론 참조).

### 1-B. FinceptTerminal — 오픈소스 블룸버그 대체 [관련도 ★★★☆☆]

**요지:** CFA급 DCF/VaR, 37 로컬 AI 에이전트(오프라인·데이터 외부전송 없음), 수백 데이터소스+증권사 연동, alt-data(해사추적·지정학·위성·거시충격 정량화). 개인 비상업 무료.

**V3 적용:** 직접 코드보다 참조 성격.
- alt-data(위성·해사·지정학) → 스캐너 EVENT/catalyst 미래 입력 후보지만 KR 모의투자 단계엔 과함 → **PHASES 후순위**.
- 로컬 오프라인 AI 에이전트 → V3 Ollama advisor 철학과 일치, 추가 행동 불요.
- read-only 터미널 UI → V3 대시보드(write route 0개)와 동일 원칙, 참조만.

### 1-C. Tracy Profiler [관련도 ★☆☆☆☆]

**요지:** 나노초 실시간 성능 프로파일러(C/C++/Python/Lua), github.com/wolfpld/tracy.

**V3 적용:** 게임/네이티브용. V3(파이썬 매매봇) 접점은 order_tick 루프 지연 측정 정도. 현 단계 우선순위 밖. 보류.

---

## 배치 #2 (2026-05-30) — 개발 dev-ops 주제

> 공통: 셋 다 "매매 알파"가 아니라 "Claude Code를 작업 시스템으로 운영하는 법". V3 개발 프로세스 관점에서 분석.

### 2-A. "25 Ways to Turn It From a Chatbot Into a Work System" [관련도 ★★★☆☆ (dev-ops)]

**요지:** Claude를 챗창이 아닌 설정된 시스템으로. 개인 instructions, 프로젝트 분리+역할, 레퍼런스 파일 업로드, context.md, 프롬프트 라이브러리, 템플릿, 품질 체크리스트, 정밀 피드백, 도구 연동(메일/캘린더/문서/Slack/웹), 데스크톱+폴더 접근, 스케줄 워크플로, 반복작업→워크플로화, 주간 개선, 전체 셋업 문서화(master file).

**V3 대조:** V3는 이미 `CLAUDE.md`(instructions)·`.claude/rules`(원칙)·`memory/`(context)·자가검수 체크리스트로 이 글의 70%를 구현. **새 행동 거의 불요** — 다만 "master 셋업 문서화"(#25)는 CLAUDE.md+rules+memory 조합이 이미 그 역할.

### 2-B. codex-plugin-cc — Claude Code 안에서 Codex 실행 [관련도 ★★★☆☆ (dev-ops)]

**요지:** OpenAI 공식 플러그인. Claude Code 단일 터미널에서 Codex 위임. `/codex:review`(전체검토)·`/codex:adversarial-review`(아키텍처 도전)·`/codex:rescue`(버그 위임)·`/codex:status`·`/codex:result`. 백그라운드 실행, ChatGPT 구독으로 동작, API키 불요, 오픈소스.

**V3 적용:** workflow.md의 Risk/QA 서브에이전트는 *동일 모델* 내 검증. codex-plugin-cc는 **다른 연구소 모델의 독립 적대 검증**을 추가 — 안전 핵심(risk_engine/order_state_machine/kill_switch)에 교차모델 리뷰는 "독립 검증" 원칙의 진짜 강화. → **창의 제안에 등재(옵션, ChatGPT 구독 필요).**

### 2-C. Indu Tripathi — "better operators, not better prompters" 18 설정 [관련도 ★★★★☆ (dev-ops)]

**요지:** 모델이 나빠진 게 아니라 셋업이 나쁜 것. 18개 설정 — ①메모리 스코프(프로젝트별 silo) ②extended thinking(Light 기본/Full은 디버그·아키텍처만) ③커스텀 스타일=출력 계약 ④프로젝트 instructions=영속 시스템프롬프트 ⑤채팅검색=키워드(밀도 높은 명사로 명명) ⑥인용 footnotes 모드 ⑦trusted folders 정기 감사 ⑧incognito(메모리·학습 차단) ⑨enabledPlugins(미사용 비활성=토큰 절감) ⑩**permissions.deny**(.env/secrets/sudo 차단+OS층 병행) ⑪**SessionStart 훅**(브랜치별 컨텍스트 동적 주입, 거대 CLAUDE.md 회피) ⑫disableAllHooks(긴급 차단) ⑬프로젝트별 모델 오버라이드 ⑭**MCP 서버 토큰 누수**(세션별 활성화) ⑮cleanupPeriodDays(180>30) ⑯cache_control(안정 prefix만 캐시) ⑰inference_geo ⑱workspace rate limits.

**V3 적용:** dev-ops 갭 3개 직접 도출 — `permissions.deny`(비밀 OS차단, security.md 직결, 우선순위↑) / SessionStart 훅(Phase 상태 동적 주입으로 비대한 CLAUDE.md 경감) / MCP 프루닝. (위 "개발 운영 축" 참조). 나머지(cache_control·geo·workspace)는 로컬 Ollama·1인 개발이라 무관.

---

## 배치 #3 (2026-05-30) — 개발 도구

### 3-A. react-doctor — React 코드 진단/수정 에이전트 스킬 [관련도 ☆☆☆☆☆ N/A]

**요지:** `npx react-doctor@latest`, github.com/millionco/react-doctor. 에이전트 스킬로 설치, React 앱의 나쁜 코드 진단·수정. 오픈소스.

**V3 적용:** **해당 없음.** V3 대시보드는 FastAPI + 단일 `index.html`(인라인 CSS, React 미사용, write route 0). 적용 대상 부재. 보류.

### 3-B. CodeGraph — 코드를 "의미의 그래프"로 인덱싱 [관련도 ★★☆☆☆ (dev-ops)]

**요지:** 코드를 의미 그래프로 변환해 AI의 불필요한 파일 조사 제거. 광고 수치: 도구 호출 -92%, 코드 탐색 71% 빨라짐. Claude Code/Cursor/Codex/OpenCode 대응, 완전 로컬·오픈소스.

**V3 적용:** workflow.md "grep 먼저, Read는 범위 좁혀서" 토큰 효율 원칙과 동일 목표. V3 같은 다모듈 Python 레포에서 코드 탐색 비용 절감 가능성. 단 **광고 수치는 미검증**이고 Python 언어 지원 여부 미확인 → 검토 후순위로 dev-ops 갭(0번)에 등재. 도입 전 실측·언어지원 확인 필수(원칙 A: 추정 금지).

---

## 배치 #4 (2026-05-30) — Dynamic Workflows / ultracode

### 4-A. Claude Code Dynamic Workflows + ultracode [관련도 ★★★☆☆ (dev-ops)]

**요지:** 모델 Opus 4.8 + 추론노력 `/ultracode` 설정 시 Dynamic Workflows 활성화. Claude가 복잡 작업을 자율 감지 → 오케스트레이션 스크립트 작성 → 에이전트 스웜 생성.

**V3 대조:** V3 개발은 **이미 이 패턴을 사용**. CLAUDE.md 기록상 b3-③ 설계가 "max-강도 10에이전트 워크플로우 + 적대적 비평 + 코드검증"으로 2개 CRITICAL 차단요인을 발견함. 즉 멀티에이전트 적대 검증은 V3 안전설계의 실제 도구로 검증됨.

**적용 권고:** 안전 핵심 단계에 선택적 활용 가치 — 특히 **S8 Risk Reviewer**(주문경로 완성 후 필수 검토)와 b3-④ 셰이크아웃 전 점검에서 ultracode/워크플로 기반 적대 검증이 적합. 단 토큰 비용이 크므로 *상시 켜기보다 안전 핵심 단계에 한정*하는 게 V3 1인 개발 경제성에 맞음. **대표님 결정 사항**(임의 활성화 안 함).

---

## 배치 #5 (2026-05-30) — 퀀트/자동매매 GitHub 레포 큐레이션 [관련도 ★★★★☆ 트레이딩]

> 출처에 medium 등 2차 인용 포함. 별점·활성도는 인용값(미검증, 원칙 A). V3 설계와 대조해 "배울 점 / 무관 / 철학 충돌"로 분류.

### 5-1. 크립토 자동매매 봇
- **Freqtrade** (★50k+, Python+CCXT, FreqAI ML 재훈련, dry-run/live, Telegram/WebUI): V3와 가장 구조 유사. **dry-run/live 분리** = V3 paper/counterfactual 방화벽과 동일 발상. **FreqAI 실시간 재훈련**은 V3 미보유(V3는 rolling-percentile 적응으로 경량 대체). Telegram 알림은 V3도 보유. → 거래소·자산만 다름(크립토 vs KR주식).
- **OctoBot** (Grid/DCA/TradingView, 비개발자 UI): V3와 목표 상이(룰 자동화 UI). 무관.
- **Jesse** (★6k+, 백테스트 정확도↑, JesseGPT): 배울 점 = **백테스트 정확도/충실도**. V3 MC 유의성 갭과 연결.

### 5-2. AI/RL 퀀트 프레임워크
- **FinRL** (★12k+, DRL: PPO/DDPG/SAC): V3와 **철학 충돌**. DRL 에이전트=과적합·blackbox 위험. V3는 rule-based+adaptive threshold(설명가능) 고수가 맞음. 연구 참고만.
- **Nautilus Trader** (★9k+, Rust코어+Python, 이벤트드리븐, **백테스트==라이브 동일코드**): **가장 중요한 배울 점이자 V3가 이미 가진 강점**. V3 DataFeedProtocol seam이 동일 원리. V2 트라우마(백테스트≠봇)의 구조적 해답. 저지연 HFT 지향은 V3(KR 모의투자 분단위)엔 과함.
- **AI-Trader** (agent-native 완전자동): V3는 의도적으로 인간 게이트 유지 → 방향 다름.

### 5-3. Multi-Agent/LLM 신흥 (2025~26 트렌드)
- **TradingAgents** (LangGraph 멀티에이전트 Analyst/Trader, LLM): V3 Ollama advisor와 유사하나 **결정권 위치가 다름** — TradingAgents는 LLM이 trader. V3는 LLM 최종주문 금지(architecture.md). 배치 #1과 동일 교훈으로 V3 스탠스 재확인.
- **TradeSight** (Alpaca paper trading, 전략 진화), **FinGPT** (금융 LLM sentiment): sentiment→구조화신호는 배치 #1 alt-data use case와 연결. V3 EVENT/catalyst 미래 입력 후보(후순위).

### 5-4. Awesome 리스트 / Qlib(Microsoft)
종합 참고 자료. Qlib은 팩터/ML 파이프라인 참고 가치. 즉시 적용 아님.

### 5-5. 구현 스택·워크플로·위험 (글 말미)
- 표준 워크플로(데이터→피처→모델→**비용·슬리피지 반영 엄밀 백테스트**→**paper→live**): V3가 그대로 따름(PaperBroker KR 비용모델, run_mode 방화벽, attended 셰이크아웃).
- 위험(과적합·model drift·API비용/보안·**paper trading 필수**): 전부 V3 원칙과 일치(원칙 G, security.md, 5D paper-only).

**종합 판정:** 즉시 도입할 단일 레포는 없음. 가장 큰 소득 = ①V3의 DataFeedProtocol "동일코드" 설계가 Nautilus 모범과 일치함을 검증 ②LLM-advisor 스탠스가 안전상 옳음을 재확인 ③MC 유의성 갭 구현 시 vectorbt 등 성숙 라이브러리 활용 후보. KR/KIS 단일시장·rule-based 철학은 유지.

---

## 배치 #6 (2026-05-30) — #5 확장 + 멀티에이전트/LLM 트렌드 [관련도 ★★★☆☆ 트레이딩]

> #5와 80% 중복(Freqtrade·OctoBot·Jesse·FinRL·Nautilus·Qlib·TradingAgents·AI-Trader·awesome). 아래는 **순수 신규/트렌드만**.

**신규 레포/도구:**
- **virattt/ai-hedge-fund** (★49k): LLM 에이전트가 Ben Graham/Cathie Wood 등 *투자 스타일 페르소나*로 분석. 교육·시뮬레이션. → **창의 후보:** V3 Ollama advisor를 다중 페르소나 렌즈(가치/성장/역발상)로 확장하되 *조언만*. 후순위.
- **QuantDinger** ("AI 자율 진화 트레이더, 전략 자동생성·LLM 파인튜닝"): **안티패턴으로 기록.** 자율 진화·자동 파인튜닝 = 과적합 + 설명가능성 상실 → V3 원칙 G/오버피팅 최소화와 정면 충돌. **도입 금지 리스트.**
- **Hummingbot** (마켓메이킹·아비트라지): 크립토 전용, 주식 V3 무관.
- **OpenBB** (금융 데이터 플랫폼, AI 에이전트 연동): **데이터 소스 참고** — 주식·크립토 양쪽. 즉시 도입 아님.
- **NoFxAiOS/nofx** ("안전 모드 AI 트레이딩 어시스턴트"): 이름만 참고, 미검증.
- **AlphaLoop/LLM-TradeBot**: RL 피드백 멀티에이전트, 트렌드 참고.
- **Polymarket/예측시장 봇** (2026.5 트렌딩 급부상): V3와 도메인 다름. 무관.

**로드맵 신규 시사점:**
- **"모델 drift 모니터링 필수" + "paper trading 3~6개월"** → 스톡봇 Sharpe저하/drift 모니터(1-B)의 우선순위·정당성 강화. drift가 바로 그 대상.
- 한국 크립토: 업비트/빗썸 CCXT 연동 — 크립토봇 청사진에 반영.

**종합:** 새 즉시도입 레포 없음. 소득 = ①drift 모니터 정당성 강화 ②다중 페르소나 advisor 창의안 ③QuantDinger식 자율진화는 명시적 금지 ④OpenBB 데이터 참고.

---

## 배치 #7 (2026-06-16) — 전체 좋아요 재추출 + V3 구조 대조 [관련도 ★★★★☆]

> 추출 명령: `twitter status`, `twitter whoami --json`, `twitter likes ddolmange00 -n 167 --json -o /tmp/stockbot_twitter_likes_ddolmange00_20260616.json`, 재검증 `-n 200`.
> 인증 계정: `@ddolmange00`. 프로필 표시 likes=167, CLI 반환=165. `-n 167`과 `-n 200` 결과의 id 목록은 동일했다. 반환되지 않은 2건은 삭제/비공개/접근불가/플랫폼 카운트 지연 중 하나로 보며 원인 단정 금지.
> 기간: 2026-04-08T05:31:42Z ~ 2026-06-15T14:22:37Z. 언어 분포: en 92, ko 25, zh 18, es 14, ja 8, zxx 6, tr 2.

### 프로젝트 구조 대조 결과

- `common/`: 공통 계약, KIS 읽기 코어, 시장데이터 타입, 지표/퀀트 검증 수학. 신규 통계·검증 primitive는 여기 또는 `v3_discord/scanner/reject_tracker/`가 우선 위치.
- `v3_discord/scanner/`: 후보 생성·데이터소스·gates·pipeline·specialists·signal_enrichment·reject_tracker가 이미 분리돼 있다. 좋아요에서 나온 새 신호는 여기서 **family_scores 비움 + tag/measurement 먼저**가 원칙.
- `v3_trader/`: activation, watch, entry, risk, execution, runtime이 분리돼 있다. 좋아요 기반 아이디어를 trader에 넣을 때는 **진입/청산 권한을 넓히지 말고**, 먼저 관측·veto·sizing advisory로만 배선해야 한다.
- `dashboard/`, `shared/`: 실행 상태와 scan/verdict 산출물을 읽는 표면. 새 인사이트는 대시보드 즉석 계산보다 scanner/trader가 산출한 필드를 읽게 해야 한다.
- 현재 진행 커서상 V3는 섀도우 기본거래, thesis/scenario/invalidation, Market Map, measure-first edge 측정 substrate가 이미 있다. 따라서 배치 #7의 핵심은 "새 시스템"이 아니라 **기존 substrate에 측정 후보를 꽂는 것**이다.

### 핵심 채택 후보

| 후보 | 출처 예시 | V3 판정 | 적용 위치 |
|---|---|---|---|
| **시장 메모리/자기상관 라벨** | `@L1vsun` autocorrelation test, Markov state tweets | 즉시 주문 gate 금지. 현재 시장이 trend/range/choppy인지 **label/cohort**로 측정할 가치 큼. | `common/quant` primitive + `reject_tracker/tag_edge_report` 또는 `market_breadth` 계열 |
| **비상관 playbook 포트폴리오** | `@ZorveX_Trader` uncorrelated strategies | PF/Recovery Factor 주장은 미검증. 다만 V3의 archetype quota와 P7 측정→가중에 잘 맞음. | P7: tag/playbook correlation, drawdown-aware quota |
| **주간 베이스/10·20MA rider** | `@investingluc`, `@VCPSwing` weekly base/strong stock scan | V3에 `weekly_bars`, VCP, trend_state, rs_rating 토대가 있다. 새 gate가 아니라 **trend-continuation specialist/tag** 후보. | `v3_discord/scanner/specialists/` + forward edge |
| **스마트머니 선행 축적 탐지** | `@RohOnChain` pre-announcement smart money theme | 논문/성과 주장은 미검증. V3에는 foreign_member, broker_flow, credit_balance, OBI, DART가 있어 KR식 축적 관측 후보로 전환 가능. | flow/broker/credit/DART event-window cohort |
| **시장 급락 + 신호비율 역전 가드** | `@breakawaych` 지수 급락·매수/매도 신호 비율 | 예전 kospi gate처럼 hard 차단하면 섀도우 표본이 죽는다. **regime/breadth/signal-ratio label**로 먼저 측정해야 한다. | breadth between-day edge, dashboard alert, advisory only |
| **박스권 청산 보류** | `@danjang1205` SK텔레콤 청산보류 | 손절/합성스톱 완화는 금지. 다만 이익실현/조기청산 보류의 range label로는 측정 가능. | exit analytics, take-profit deferral 후보 |
| **상한가/매물대/do-not-chase 보강** | breakout, VWAP, chart cheatsheet 계열 | 이미 Market Map 상한가·매물대와 watcher/scenario가 생겼다. 좋아요는 방향 검증에 가깝고 즉시 새 기능은 아님. | 기존 Market Map 효과 측정 우선 |
| **한국 리포트/뉴스 데이터 소스 후보** | `@DeepDive_KR` 한국 커버리지 리포트 언급 | 트윗 주장만으로 채택 금지. 서비스 접근·라이선스·커버리지 실측 후, advisor-only 요약 데이터로 제한. | 별도 probe 후 `aibrain/intake` 또는 docs 후보 |

### 에이전트 지침 후보

1. **좋아요/외부 글은 곧바로 PHASES에 넣지 않는다.** 먼저 `aibrain/intake/IN-*.md` 식으로 출처·주장·V3 적합성·검증 방법을 분리하고, 측정 가능한 것만 detail/backlog로 승격한다.
2. **LLM 트레이딩 에이전트 글은 "조언자 패턴"만 채택한다.** TradingAgents, ai-hedge-fund, Claude/Gemini stock prompt류는 반복 등장하지만 V3의 LLM=advisor only 원칙을 바꾸는 근거는 아니다.
3. **무료/로컬 모델·opencode류는 개발 보조 후보일 뿐 매매판단 후보가 아니다.** local coder/model fallback은 검토 가능하지만 order-path 검수·계좌 의사결정 권한을 주면 안 된다.
4. **스킬/MCP/메모리 도구는 유용하지만 자동 적재를 늘리면 안 된다.** agent-reach는 이번 추출에 실제로 유효했다. 반대로 skill-cleaner, CodeGraph, Memanto류는 도입 전 Python 지원·실제 토큰/시간 절감 실측이 필요하다.
5. **작업일지/implementation notes 패턴은 V3에 이미 맞다.** STATUS.md, PHASES 3분할, refactor_plan 교훈처럼 장기 작업의 결정 이유와 금지사항을 남기는 방식은 유지한다.
6. **보안/런치 전 감사 스킬류는 order-path에 한해 강화 가치가 있다.** 단, 자동 "통과" 선언 금지. 실제 코드를 대조하고 `/codex-safety` 또는 현재 internal_review 티어와 결합해야 한다.

### 명시 기각/보류

- **"프롬프트 3개로 수익", "좋아요+리트윗+DM", "무료 PDF" 계열**: 소스 검증 불가·광고성 패턴. V3 입력으로 쓰지 않는다.
- **RL/자율진화/LLM trader**: V3 원칙 G와 LLM=advisor only에 반함. 연구 참고만 가능.
- **Polymarket/crypto latency arbitrage**: 도메인·체결구조가 KR 주식/KIS와 다르다. 아키텍처 참고 외 즉시 적용 없음.
- **TradingView 자동조작**: V3는 자체 scanner/trader와 KIS read/order seam이 있다. 외부 UI 자동조작은 운영 리스크만 늘어난다.

### 우선순위 제안

1. **가장 V3다운 첫 작업**: `market_memory_state` 또는 `signal_ratio_regime`을 **tag/cohort 측정축**으로 추가한다. hard gate 금지, family_scores 비움, P7 edge table에서 검증.
2. **두 번째**: playbook 간 상관/동시 drawdown을 측정해 archetype quota의 근거를 만든다. "비상관 전략" 트윗의 안전한 V3식 번역이다.
3. **세 번째**: 주간 베이스/MA rider를 기존 VCP·weekly_bars·trend_state 위에 얇은 specialist로 설계하되, activation 승격은 forward edge 확인 뒤로 둔다.

### 소스 메모

- Twitter likes raw extract: `/tmp/stockbot_twitter_likes_ddolmange00_20260616.json`, 재검증본 `/tmp/stockbot_twitter_likes_ddolmange00_20260616_n200.json`.
- 주요 예시 링크: `https://x.com/ZorveX_Trader/status/2066140418585014707`, `https://x.com/L1vsun/status/2064050386085028011`, `https://x.com/L1vsun/status/2061475741078839655`, `https://x.com/investingluc/status/2060832499014439039`, `https://x.com/VCPSwing/status/2055170079340573064`, `https://x.com/breakawaych/status/2055632893528121775`, `https://x.com/danjang1205/status/2049768270354628933`, `https://x.com/RohOnChain/status/2066220156804837408`, `https://x.com/FakeMaidenMaker/status/2066082968242667904`, `https://x.com/lucas_flatwhite/status/2050966098875703679`.
