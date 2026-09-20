# GPT DATA INTELLIGENCE / INTERPRETATION HANDOFF — KR + US

Date: 2026-09-20. Authority: research proposal.

## 0. 목표
RAW → NORMALIZED → EVIDENCE → CONTEXT → STRATEGY ROLE → DECISION/SCENARIO.
데이터를 많이 모으는 봇이 아니라 모든 데이터를 같은 의미 파이프라인으로 처리하는 Brain을 만든다.
금지: raw call volume=bullish, missing=neutral, 새 데이터마다 global HARD_GATE, Strategy의 provider raw field 직접참조, 미래 revision 사용.

## 1. 공통 Contract
datum metadata = instrument_id, market, source_id/field, event_time, available_at, ingested_at, decision_at, value/unit/currency, adjustment_policy, quality/freshness, revision_id, provenance_ref.
Quality = HEALTHY / DEGRADED / STALE / MISSING / UNSUPPORTED / CONFLICTED.
Evidence = feature_id/version + raw_refs + normalization + lookback + cross-section + value/rank/z + sample_n + confidence + available_at.
Context = context_id/version + evidence_refs + producer + state/strength + observed/available + expiry.
Strategy Role = REQUIRED_IDENTITY / HARD_GATE / SOFT_EVIDENCE / CONTEXT / RISK_CONTEXT / INFO_ONLY / OFF.
## 2. 수집 계층
COLD=전 universe 저비용. WARM=Candidate/Watchlist enrichment. HOT=Entry/Position/Order stream. ON_DEMAND_HOT=사용자 검색.
Provider 호출은 Orchestrator만 소유. Strategy/Dashboard 직접호출 금지.

## 3. KR
KIS Open API: REST baseline/reference + WebSocket HOT price/trade/quote. 종목정보/일분봉/현재가/호가/체결/예상체결/업종·순위.
OpenDART: 공시·재무·주요사항·지분/임원. receipt/availability timestamp 보존.
KRX: 종목/시장 reference, 투자자 거래, 공매도 공개통계, 지수/시장통계, corporate-action 후보. 이용조건 확인 후 adapter.
Fundamental: DART+KIS. TTM은 당시 공개 분기만.
Flow: 외인/기관/개인 raw보다 flow/ADV, 시총/거래대금 정규화, streak/rank.
KR derivatives: 개별 옵션 없는 종목은 UNSUPPORTED. index futures/options를 market context로 우선.
## 4. US
Price: Alpaca/Massive HTTP/WS 후보. KIS 해외는 broker truth/quote fallback.
Filings: SEC EDGAR Submissions + CompanyFacts/XBRL, bulk bootstrap. filing acceptance/availability 기준 PIT.
Options: Alpaca OPRA/indicative 또는 Massive.
Raw chain = contract/underlying/expiry/strike/type/bid-ask/trade/volume/OI/IV/greeks/timestamps.
처리 = liquidity filter → expiry bucket → moneyness/delta bucket → earnings separation → own-history normalize → cross-section normalize.
Short: FINRA Reg SHO daily short-sale volume는 short interest와 별개. short_sale_volume_ratio / short_interest_pct_float / days_to_cover / borrow_fee / utilization 분리.
Macro: FRED/ALFRED. observation date와 release/available time 분리.
## 5. Options Intelligence v1
Evidence = option_liquidity_score, delta_weighted_call_put_imbalance, unusual_volume_z, volume_to_oi_z, atm_iv, iv_percentile, front_back_term_slope, put_call_skew, oi_strike_concentration, gamma_exposure_proxy, stock_option_divergence, earnings_iv_premium.
Context = OPTIONS_BULLISH_CONFIRM / OPTIONS_BEARISH_CONFIRM / OPTIONS_DIVERGENCE / VOL_EVENT_PRICED / PIN_RISK / SQUEEZE_POSITIONING.
Dealer gamma sign은 공개 OI만으로 확정 사실이 아니다. proxy/model_version/assumption/uncertainty 보존.
Options role은 Weapon별 HARD_GATE/SOFT_EVIDENCE/CONTEXT/INFO_ONLY. global hard gate 금지.

## 6. Price/Volume
raw execution price와 split-adjusted research view 분리.
Evidence = returns/ATR/RVOL/turnover/spread/gap/volume contraction-expansion/MA slope-distance/swing geometry/SR relation/RS.
장기하락→거래량 감소→MA200 volume breakout 예시는 Evidence→APPROACH/BREAK/ACCEPT→SELLING_PRESSURE_DECAY/RECOVERY_ATTEMPT→F08 또는 F02. Strategy Hit 전 매수 아님.
## 7. Fundamentals/Event/Flow
Fundamental Evidence = profitability/cash_conversion/balance_sheet/growth/valuation/estimate_revision/earnings_surprise/capital_allocation. fiscal period와 available_at, restatement revision 보존.
Event = dedupe→entity→taxonomy→source confidence→materiality→parser→필요 시 LLM.
LLM output은 typed EVENT_IMPACT_ASSESSMENT. BUY/SELL 직접 생성 금지.
Flow = slow ownership와 fast microstructure 분리. float/ADV/market cap/time-of-day normalize.
Context 예 = INSIDER_CLUSTER_BUY / INSTITUTIONAL_ACCUMULATION_PROXY / FLOW_CONFIRM / FLOW_DIVERGENCE / LIQUIDITY_STRESS.

## 8. Market/Sector/Theme/Macro
시장·섹터·테마는 shared broadcast context. sector/industry RS, breadth, residual, beta/correlation, theme momentum.
Theme taxonomy는 versioned Registry, Strategy ABI와 분리. THEME_SCREEN default OPTIONAL.
Macro는 level 하나보다 change/surprise/revision/event proximity를 Evidence로 보존.
## 9. Historical Lab
검증 = coverage/missingness/PIT/stability/redundancy/incremental information/forward distribution/MFE-MAE/calibration/regime sensitivity/cost.
승격 = OBSERVATION→CONTEXT_CANDIDATE→VALIDATED_CONTEXT→STRATEGY_INPUT→필요 시 HARD_GATE/CAPITAL_RELEVANT.
Ablation = Base / +Evidence A / +Context B / +A+B. 실패 feature도 보존.

## 10. Storage
Bronze=immutable raw/provider metadata.
Silver=canonical normalized.
Gold=evidence/context/features.
Decision Memory=당시 실제 본 refs/values/revisions.

## 11. Provider Matrix
KR: KIS / OpenDART / KRX.
US: Alpaca / Massive / SEC EDGAR / FINRA / FRED-ALFRED / KIS overseas.
한 provider 몰빵 금지. canonical field별 primary/fallback/unsupported Registry.
## 12. 필수 Registry
Provider / Feature / Context / Capability / Instrument Identity / Corporate Action / Event Taxonomy / Theme Taxonomy / Calibration / Failed Evidence.

## 13. 구현 순서
P0 IDs+PIT+quality/freshness+corporate actions.
P1 Price/Volume Shared Feature+Market/Sector.
P2 DART/SEC Fundamentals/Event.
P3 US Options+Short/Flow.
P4 LLM Typed Impact.
P5 Lab ablation/calibration→승격.

## 14. 연구원 규칙
API부터 붙이지 말 것. provider마다 entitlement/terms, field inventory, batch/rate benchmark, timestamp semantics, historical coverage, missingness, cost, PIT suitability를 Provider Registry에 조사한 뒤 채택.
현재 DATA 문서 TODO를 이 Contract에 맞춰 정렬.
