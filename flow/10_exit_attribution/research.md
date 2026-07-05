# Stage 10_exit_attribution — 자료조사 (exit attribution·MFE/MAE·net-cost·trade journal 표준)

> 조사 2026-06-21(4갈래 종합·Codex GPT-5.5 xhigh 적대합성[이후 ⛔중단]·WebSearch/WebFetch 1차·Twitter 실무·yt-dlp 인덱스·
> V3 grep). 목적 = trade_journal schema·sink substrate 설계 근거. 규율(원칙 A): 모든 식별자·수치·출처 1차 확인·미확인은 "미확인" 표기.
> 이 문서 = 근거·출처·prior 검증도. 계약·구현현황 = `plan.md`. 관통 = `flow/system_flow_map.md` §8/§4-A4.

## 0. 핵심 결론

**진짜 갭 = 청산 시점에 exit_reason·entry-context·MFE/MAE·cost/tax를 한 행으로 봉인하는 sink 부재**(옛 `shared/events/`=빈 디렉토리).
인프라(순수 수학·비용모델·JSONL sink·look-ahead firewall 템플릿)는 이미 존재 → substrate 1차 = 순수 schema + 비용분해 헬퍼 +
exit-leg sink + 오프라인 로더, 라이브 배선은 후속. no-entry counterfactual(REJECTED 반사실)은 `RejectVerdict`+`is_missed`(net-of-cost)로 **이미 구현**.

## 1. Exit reason taxonomy (1순위 attribution key)

- **원칙**: exit_reason = "체결 후 가격 모양"이 아니라 **"청산 주문을 만든 원인"**. per exit-leg 정확히 하나(mutually-exclusive)·TP scale-out은 `exit_tier`로 leg 보존.
- 핵심 분리: V3 `stop_hit` 하나가 보호 stop + 트레일 혼재 → `current_stop==initial_stop`(보호) vs `>`(트레일)로 분리. entry-context 4필드
  (entry/initial_stop/current_stop/high_water)가 Position에 **이미 존재** → 추가 데이터 없이 분류 가능. TIME_STOP만 신규 트리거(미구현).
- 동시발생: `exit_reason_primary` + `exit_triggers_all[]` 둘 다 저장(stop∧kill-switch 같은 tick에도 attribution 생존). risk/data/manual/unknown 청산=alpha 랭킹 **제외 or 별도 cohort**.

## 2. MFE/MAE·거래 품질 정량화 (Sweeney 1996)

- **MAE**(최대 불리 excursion·롱 `(entry−low)/entry`, ≤0 부호) — 수익 마감 거래도 겪은 "최대 heat" 표면화. **MFE**(최대 미실현 이익) — 높은 MFE+낮은 최종 = target 너무 짧음.
- **R-정규화**: `MFE_R = MFE/|entry−stop|`·`MAE_R`(=−1.0R=스톱까지 다 옴). V3 `compute_mfe_mae`가 정확히 이것(floor −2.0/cap 10.0·honest-None).
- **E-Ratio**(Curtis Faith·Turtle): `mean(MFE/ATR)/mean(|MAE|/ATR)` — bar별 곡선이 "엣지가 사는 보유기간" 진단(cliff at bar N). V3 `multi_horizon`의 per-trade 버전.
- **집계**: Expectancy·R-multiple(Van Tharp)·**SQN=√N·mean(R)/σR**(N>30 권장)·efficiency(entry/exit/total·Chande)·edge_ratio·ETD(giveback).
- **승자/패자 MAE 분포 경계**가 데이터 기반 스톱 위치 — 단 **walk-forward 검증 필수**. 실무 corroboration: @kieran__duff·@CryptoCred·@apterostrading·@holantei(MAE=최적화 1순위·trade metric).

## 3. Net-of-cost·counterfactual 분해 (Perold IS)

- **alpha ⊥ execution 분리**(첫 분해축): `strategy_alpha_pnl = s·q·(exit_decision_px − entry_decision_px)` vs entry/exit `execution_cost`(fill−decision). 신호 엣지 vs 주문 품질 귀속.
- **Implementation Shortfall**(Perold 1988·CFA L3 Reading 24)=paper vs realized net 부모 차이 → 자식(slippage/cost/tax/impact) **합**으로 분해(나란히 더하면 중복).
- **counterfactual fill**: resting limit = adverse selection(채워진 limit=역방향 간 것·Lehalle-Mounjid arxiv 1610.00261) → fill state tri-state(CONFIRMED/POSSIBLE/UNKNOWN/NO_FILL), **UNKNOWN을 수익으로 세면 look-ahead 오염**. REJECTED 반사실은 `RejectVerdict`가 SSOT(재구현 금지·nullable link만).
- **market impact** square-root(Bouchaud/Almgren-Chriss): `impact ≈ Y·σ·√(qty/ADV)`·temp vs perm(post-trade mid 추정). `Y`/`kappa` calibration 전 None(기본값 박지 말 것·원칙 A/G).

## 4. KR 시장 특성 (1차 출처 확인)

- **증권거래세 2026 = 0.20%·매도측만**(2026-01-01 시행·0.15%→0.20%): KOSPI 증권거래세 0.05%+농특세 0.15%, KOSDAQ 0.20%+0, KONEX 0.10%. **매수측 없음.**
  1차 확인: 기재부 정책·머니투데이(2025-12-01)·KNN·키움자산운용·PwC KR tax summary. → V3 `cost_model.py:45 tax_rate_pct=0.20` 주석과 **정확 일치**(검증된 값). 하드코딩 아님 — 설정값+출처필드 유지.
- schema 함의: 세금은 각 **SELL leg notional**에만 → 부분청산(TP1/TP2/runner)은 leg마다 독립 과세 → leg별 세금 분해 필수. STT/surtax 분리 필드 보존(시장별·법개정 추적).
- 소액주주 양도차익 비과세(금투세 폐지 환원) → 대주주 플래그/양도세 필드 기본 OFF. 메커니즘(tick·±30%·T+2·VI 2분 단일가·exit_blocked_by_limit) = KRX 가이드(구체수치는 라이브 배선 시 1차 재검).

## 5. Look-ahead / measure-first 방화벽 (원칙 G)

- MFE/MAE/E-ratio는 **anti-causal**(미래 high/low 본 outcome)·entry/ranking 필터로 쓰면 즉시 look-ahead(@aliaskar92 경고 verbatim).
- 구조적 방화벽(RejectRecord 2-phase 미러): ①entry_snapshot(진입 동결) ⊥ closed_outcome(청산 후) 구조 분리 ②entry_features allowlist(mfe/mae/pnl/exit_reason 금지·드리프트 가드)
  ③outcome log 프로세스 경계 격리 ④measure-then-weight 강제(raw journal → 04 weight 직결 금지).
- **환류 경로**: `entry-time snapshot → closed outcome → cohort 통계 → forward 검증 → 랭킹 가중`. 다중검정=BHY FDR(V3 `multiple_testing`/`tag_edge_report` q-value 재사용)·
  DSR/PBO(Bailey-LdP·소표본)·≥2 disjoint cohort·shrinkage. gate 예시(운영 기준): n_closed≥50 ∧ n_opp≥100 ∧ net_expectancy_R lower_ci>0 ∧ 2 cohort positive ∧ top-trade<30% ∧ FDR q≤threshold. `improvement_loop`의 DSR/PBO probation이 이미 구현.

## 6. V3 재사용 vs 갭

**재사용(호출만 배선)**: `trade_attribution.py`(compute_mfe_mae·Excursions·TradeAttribution 컨테이너)·`cost_model.py`(KrCostModel.round_trip_pct·tax 0.20 검증)·
`slippage.py`(size-aware·sqrt-impact)·`risk_metrics.py`(VaR/CVaR/maxDD)·`reject_tracker/{verdict,improvement_loop,tag_edge_report}`(net-of-cost 반사실·DSR/PBO/BHY)·
`stratified_test.py`/`tag_day_stratified.py`(day-clustering exact 2x2 CMH)·`Position`(entry/initial_stop/per_share_risk=1R/current_stop/high_water/qty_initial/state)·`ManageResult.reason`·`atomic_json.append_jsonl`(단일 writer).

**갭(신규 substrate)**: ①exit_reason taxonomy 매핑 ②trade_journal record dataclass(~40필드·frozen·None-honest) ③arrival-price 캡처 ④JSONL sink
⑤라이브 MFE/MAE 트래킹(low_water 보강·loop는 high만) ⑥agriculture_surtax 분리 ⑦closed_trades 파생 빌더. **substrate-우선**(봇 off): ①②⑥은 trade-inert 즉시 가능·③④⑤는 order-path 인접 후순위.

## 7. Pitfalls (설계 함정)

look-ahead 봉인 금지(entry_snapshot ⊥ closed_outcome) · realized vs unrealized 혼동(open trade=cohort 제외/OPEN 명시) · 부분체결 중복집계(trade_id 단위) ·
반올림/화폐(broker statement 정합) · 시간대(UTC 저장+KST 파생·holding_market_minutes=장중만) · same-bar entry/exit(이벤트 ts 순서) · 정책버전 혼입(policy_version 분리) · consumer-less schema=dead infra(원칙 D).

## 8. 출처

**1차 학술/서적**: Perold(1988) IS · CFA L3 Reading 24 · Sweeney(1996) *Maximum Adverse Excursion* · Faith(2007) *Way of the Turtle*(E-Ratio) ·
Van Tharp(1998)(expectancy/R/SQN) · Almgren-Chriss(2000)·Bucci arxiv 1811.05230·Tóth arxiv 1602.03043(sqrt-impact) · Lehalle-Mounjid arxiv 1610.00261(limit adverse selection) ·
Lo(2002)·Bailey-López de Prado(DSR/PBO) · Backtrader/pyfolio/AmiBroker(trade 정의·round-trip·expectancy).
**KR 세금 1차**: PwC KR·기재부·머니투데이·KNN·키움자산운용(증권거래세 0.20% 2026 매도측) · KRX 가이드(±30%·tick·T+2·VI) · nextrade.co.kr(NXT venue fee·read-only 측정만).
**실무(twitter 본문 확인)**: @kieran__duff·@CryptoCred·@apterostrading·@holantei·@aliaskar92(look-ahead 경고)·@spicyofc·@Gaurav_Cx10.
**미확인(원칙 A)**: Sweeney 1996 원문 서지 세부 · Edgewonk/TraderVue 내부 exit enum · 증권거래세 본세 vs 농특세 시장별 정확분해(브로커 원장 확인) · YouTube 강의 본문(자막 SABR 차단·제목만).
**도구 정직표기**: ollama_web_search=API키 부재 불발(WebSearch 대체) · yt-dlp 자막 차단 · Codex 합성=file:line 실코드 대조 후 채택(맹신 아님).

---

## 부록 — 출처 원장 (구 문서 인용 URL 기계 승계 · 2026-07-05 재편)
> 위 본문 요지의 근거 링크 전수. 구 문서(git 이력 보존)에서 자동 추출 — 항목별 맥락은 git 이력 원문 참조.

- `flow/10_exit_attribution/research/trade_journal_standard.md`:
  - <https://en.wikipedia.org/wiki/False_discovery_rate>
  - <https://govinfoportal2026.com/korea-stock-policy-2026/>
  - <https://journalplus.co/metrics/maximum-adverse-excursion/>
  - <https://news.knn.co.kr/news/article_sns/282>
  - <https://quantopian.github.io/pyfolio/notebooks/round_trip_tear_sheet_example/>
  - <https://vantharpinstitute.com/tharp-think-trading-concepts/>
  - <https://www.amibroker.com/guide/h_portfolio.html>
  - <https://www.amibroker.com/guide/h_report.html>
  - <https://www.backtrader.com/docu/trade/>
  - <https://www.goodreads.com/book/show/1412571.Maximum_Adverse_Excursion>
  - <https://www.kiwoomam.com/lounge/KI0502010102M?kijaNo=554>
  - <https://www.mt.co.kr/economy/2025/12/01/2025120108471236062>
  - <https://www.quantconnect.com/docs/v2/writing-algorithms/trading-and-orders/order-events>
