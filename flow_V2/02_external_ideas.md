# 외부 아이디어 차용 등록부 — owner 트위터 좋아요 검증 (2026-07-11)

> owner 지시: "내 트위터 좋아요에 주식 관련 깃허브랑 작업 도움되는 스킬 올려놨으니 제대로 검토하고 아이디어 차용".
> 방법: agent-reach(twitter-cli·본인 계정 인증)로 좋아요 100건 수집 → opus researcher 3트랙 병렬 실검증
> (레포 직접 열람·원문 정독 — 트윗 과장 배제, 원칙 A) → lead 종합. 설치 0·코드 실행 0(vetting only).
> 원자료: 좋아요 원본 JSON은 세션 스크래치(휘발), 본 문서가 검증 결과 SSOT.

## §1. 채택(ADOPT) — 스테이지 귀속 확정

| # | 차용물 | 출처(실검증) | 귀속 | 내용 |
|---|---|---|---|---|
| **A1** | **눌림목 3-tier 매트릭스 행 + 신규 스캔 전략 `PULLBACK_MOMENTUM_LEADER`** | @donsan_4 눌림매매 전업 트레이더 X 아티클 2건 전문 정독 | **S3 (D3)** | 모집단 = "거래대금 급증 + 일봉 +15% 장대양봉" 급등일 종목 · 테마/섹터 **대장주만**(2·3등주 배제) · 순환매장세(주도주 블랙홀 장세 회피). 되돌림 3구간: **Tier-1** 고점 -8~-15%·3/5일선·"첫 투매만"·+5~10% / **Tier-2** -15~-30%·15/20일선·다일 분할(당일 반등 미기대)·종목당 MAX 비중캡 / **Tier-3** -33/-55% 통발 적립·+10~15%·**V3 CRR 반전확인 게이트 유지**(donsan "통발만"보다 falling-knife 방어 문헌근거 우위). 무효화 = 지수 꺾임·큰 악재·장대양봉 저점 하회. **핵심 발견: 현 pullback.py는 52주 신고가 얕은 눌림(미국식) — donsan식 급등일-되돌림 눌림은 V3 부재** → 별도 archetype으로 분리 신명(같은 "pullback" 이름 재사용 금지, §3-J). 상세 초안 = 트랙C 보고(아래 §4 미확정 항목 포함) |
| **A2** | **`Signal` 단일 인터페이스 패턴** | virattt/ai-hedge-fund `v2/signals/base.py` 실코드 인용(61k★·MIT) | **S3 (strategy)** | 모든 전략(퀀트·LLM 무관)이 `Signal(conviction ∈ [-1,+1] + 근거 thesis, 0.0=abstain)` 하나의 계약으로 산출, `predict(ticker, date)` **date-as-of 인자 강제로 look-ahead를 인터페이스 계약화**. "views vs positions 분리"(전략은 의견만, 사이징/타이밍은 portfolio/execution 몫) 명문화. V3 이질적 전략 산출(S01~S08·screener) 정규화의 골격. ⚠️ PEAD·조직도(allocator/sleeve/ledger)·risk manager는 V3 기존과 수렴/중복 — 차용은 인터페이스 패턴 1개만 |
| **A3** | **거래량 임계 피벗 게이트 + 종가 돌파 시 S/R 역할 반전** | TradingView BigBeluga "High Volume Pivot S/R Zones" 알고리즘 정독 | **S1 (levels)** | ①스윙 피벗 중 **피벗 봉 거래량 > 거래량 MA×배수**인 것만 존 승격(약한 소매 레벨 사전 제거) ②가격이 존을 **종가로 돌파하면 저항↔지지 역할 자동 반전**(상태 전이 — M-8 종가확정 이탈과 정합, breakout→리테스트 사다리와 결합). **선행 조건: 기존 level_map·VAP 매물대·level_confluence와 중복 대조(S1 research 항목)**. CVD(존 내 order flow)는 분봉 tick 필요 → AB-0002 데이터 게이트 귀속 |
| **A4** | **위생 감사 레시피(9차원 + Python 툴 3종)** | ksimback/tech-debt-skill(529★·⚠️무라이선스 → 아이디어만) | **S7 (청산 게이트)** | deep-review(적대적 정합성)와 상보인 **위생 인벤토리** 축: dead code(`vulture`)·의존성 취약(`pip-audit`)·순환의존(`madge` 상당)·doc drift 등 9차원 체크리스트를 S7 "dead code 0·잔재 0" 게이트에 툴 검증으로 편입. 무라이선스라 코드 도입 금지 — 체크리스트·툴 레시피만 |

## §2. 참고 보관(REFERENCE — 코드/즉시 이식 아님)

- **regime→action 명시 lookup 표** (arxiv 2605.27848, HMM+RL — 학습 정책이 3×3 표로 응축): regime별 sleeve 노출/heat를 해석가능한 표로 관리하는 설계 원칙 → observe/market_context 설계 시 참고.
- **vnpy.alpha cross-sectional 팩터 정규화**(42k★): V3의 횡단면 rank pct 결합(c192ec8)과 동일 연산 — 접근 검증(수렴 확인). ML 팩터 랩 전체는 prior-first 철학 상충.
- **Kronos**(32k★·AAAI 2026, 45거래소 OHLCV foundation model): "예측 prior" 한 축 후보이나 GPU 추론+KR fine-tune 필요 — 별도 트랙(지금 아님).
- **DojoAgents**: 실체 = LLM 코파일럿 하네스(매매 알고리즘 없음). 토큰 예산·컨텍스트 압축 패턴만 LLM advisor 확장 시 참고.
- **DeerFlow planner/reporter 노드 분리**(76k★·MIT) · **ECC instinct 학습 모델+strategic-compact**: aibrain 하네스 개선 아이디어 → aibrain self-improve 사이클로 환류(LESSONS 등재, V3 코드와 무관).
- **Archify**(다이어그램 스킬): flow_V2 시각화 옵션 — 텍스트 SSOT 우선이라 marginal, owner 원하면 도입.

## §3. 기각(KILL — 근거)

크립토 전용(ccxt·hyperliquid·바이낸스류) · tavily(유료 검색 — agent-reach 보유) · nose(실레포 미확인·1★ 쌍둥이 미검증, 능력은 vulture/ruff로 대체) · fable-agent-orchestration(레포 부재) · 355 skills/215 library(트레이딩 엣지 0·잡화·인젝션 표면) · SNS MCP(agent-reach 중복) · last30days 통짜 도입(핵심이 유료 API 게이트, doctor 헬스체크 아이디어만 보관).

**보안 메모**: 외부 SKILL.md는 프롬프트 인젝션 표면(last30days는 "STEP 0 자기지시 실행" 강제 구조 실확인) — 어떤 외부 스킬도 통짜 신뢰·설치하지 않고 규율 텍스트만 발췌한다. 무라이선스 레포 코드 재사용 금지.

## §3-b. 미장(US) 승계분 · aibrain 저장분 (owner 후속 지시 2026-07-11)

- **미장 아이디어 → `us_flow/research.md` §15 등재**(US SSOT): US 데이터 소스맵 9종(Finviz·FRED 등) ·
  BostonRob **regime 사이징 오버레이**(vol 1년평균 × 세션/주간 VWAP 정렬 → 유닛 ±1, 전략 자체는 불변 —
  과적합 방지·KR sleeve에도 이식 후보) · ZorveX 포트폴리오>전략 원칙(수렴 확인) · regime lookup 표 ·
  Heston(옵션 진출 시 참고).
- **비주식 유용분 → aibrain `domains/ai/coding/README.md` 백과사전 항목 2건 등재**: 위생 감사 축(tech-debt
  레시피) · 하네스 자동화 3종(instinct 학습·strategic-compact·planner 노드).
- **검토 완료 좋아요 100건 = unlike 집행**(owner 지시 — 종전 "absorbed 기록으로 unlike 대체" 관례를 owner가
  override. LEDGER 관례 줄 갱신).

## §4. 미확정(창작 금지 — 실측/owner 지정 대상)

donsan 글에 없어 채우지 못한 값: 거래대금 절대 컷 · 손절 구체 % · intraday 진입 확인 신호(캔들/호가) ·
분할 비율 · 장중 시간대 · "첫 투매" 판정 알고리즘 → S3 research에서 이론 prior + shadow 실측으로 보정
(prior-first). BigBeluga↔기존 level_map 중복 정도 → S1 research 선행 대조.
