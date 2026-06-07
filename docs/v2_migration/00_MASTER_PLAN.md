# V2 → V3 완전 이식 마스터 플랜 (V2 삭제 가능 목표)

> 출처: 6개 병렬 정밀감사 에이전트 + Codex 교차검증 (2026-06-07).
> 상세 근거: `01_engine.md` `02_pipeline_bot_web.md` `03_utils_data_codex.md` `04_v2_1.md` `05_aibrain.md` `06_env_keys.md`
> 규율: 신호 코어만 이식·스코어링(매직넘버/100점/N/A→0) 폐기 / hard·soft 분리 / 측정후가중(원칙 G) / 프로세스 격리 / Codex 의무.

---

## 핵심 발견 (수렴)

모든 에이전트가 한 곳을 가리킴: **V3에 정직한 측정·검증·자가발전 인프라가 전무**.
- 백테스트 엔진 0 · 통계적 엄밀성(DSR/PBO/CPCV/walk-forward/cost model) 0 · 거래귀속(MFE/MAE/feature) 0.
- 유일한 측정(reject_tracker forward verdict)은 **gross·비용무시·다중검정 무보정** → 낙관 편향.
- 이것이 대표님 "완벽한 자가발전 + DB" 목표 그 자체이자, **V2 신호를 정직하게 가중하기 위한 전제조건**(못 재면 못 가중).

→ 따라서 이식 순서는 "신호부터"가 아니라 **"측정 substrate 먼저"**.

---

## 트랜치 순서 (의존성 기반)

### T1 — 측정 프리미티브 (순수, common/quant/) ✅ 진행중
즉시 라이브 소비자 있음 = 비dangling. 안전(주문경로 무관).
- `common/quant/cost_model.py` — KR 현금시장 비용 단일소스(commission 양방향·증권거래세 매도·slippage). PaperBroker 중복 통합은 후속(Codex parity).
- `common/quant/multiple_testing.py` — BH/BHY FDR + 이항검정 tail. tag_verdict 다태그(~15) 거짓발견 게이트.
- 배선: tag_verdict/reject verdict/baseline `is_missed()` net-of-cost 일관 + TagReport에 p/q-value·significant.
- **효과**: 측정후가중 루프가 net-of-cost·통계게이트로 정직해짐 → 이후 모든 신호 가중의 신뢰 기반.
- **Codex 검수 채택**: p-range fail-loud(코드) + 정직성 4건 문서화. **추적 후속(다일 데이터 축적 후)**:
  per-tag p-value의 일내 클러스터링 보정 = forward_date STRATIFIED 검정(CMH/stratified permutation).
  현재 `significant`=스크리닝 플래그(인과증거 아님). 1-2일 데이터엔 stratify 무의미 → 표본 성장 후
  T3 백테스트/calibration과 함께 구현(지금 빌드=dangling rigor·§G 위반).

### T2 — 자가발전 + 데이터베이스 control-plane (`STOCKBOT_V3/aibrain/`)
대표님 명시 목표. 상세=`05_aibrain.md`.
- aibrain engine v0.7.0 verbatim 복사 + KR/KIS charter/profile 재작성.
- DB=파일기반(YAML-frontmatter backlog · hash-chained events.jsonl · journal · MEMORY · Obsidian) — **SQLite는 brain 밖**(측정 시계열 무거워지면 별도 소스로만).
- **측정 게이트=원칙 G**: 증거=reject_tracker forward + tag_verdict lift(T1로 정직화). 백테스트 생기면(T3) 추가. crypto의 "verified→default-ON" 거부(실주문).
- crypto 대비 enforcement 2갭 보강: 30일 loosening freeze · done-evidence attestation(pytest 실행+git-diff vs touched_paths).
- 프로세스 격리 무위반(v3_discord/v3_trader 위 control-plane).

### T3 — 백테스트 하니스 (honest OOS)
T1 프리미티브의 진짜 소비처.
- `HistoricalMarketDataProvider`(V2_1 `app/backtest/data_loader.py`) — look-ahead 게이트(`ts<=now`, **close-stamped 강제 필수**=trap).
- `triple_barrier`(상단 TP/하단 SL/수직 시간배리어 first-touch) → window-max 대체(낙관 제거).
- cost model + DSR + PBO + CPCV + walk-forward(V2 버그 line314 수정후 이식) + backtest_metrics.
- **dangling 방지**: 소비 entrypoint(전략/가중 검증 CLI)와 함께. 측정 표본 부족 동안은 게이트가 hold.

### T4 — KR 미시구조/수급 신호 (soft 태그, 측정후가중)
전부 engine_votes 태그·family_scores 비움. KIS probe 필요분 표시.
- ✅ 체결강도(execution strength, **데이터 이미 흐름**=최저비용, `06385d2`) · OFI(orderbook L1-5, probed) · 동일자 외인+기관 dual-buy(KIS) · program-trade net accel · **IBD RS Rating(per-stock, keyless)** · OBV divergence · gap-UP continuation.
- KR negative-news block(naver_news 배선됨 — 텍스트 악재 hard 제외 전 단계).
- ⛔ **NR7 compression 제외**(2026-06-07 소스확인): V2 `pipeline/scanners/volatility.py:379` "R39.2.2 NR7 폐기 — 3변형×3년 백테스트 모두 FAIL" = 저자 문서화 음의 엣지 → hard 폐기(원칙 G). 감사 에이전트가 "cheap add" 제안했으나 소스 직접확인이 뒤집음. **OBV도 포팅 전 V2 백테스트 deprecation note 확인 필수.**
- ⚠️ **RS Rating 배선 = 데이터소싱 설계 선결(2026-06-07)**: 순수 모듈(`rs_rating.py`)은 완료(`c21893a`). 그러나 provider 배선은 sector_rs 단순미러 불가 — sector_rs는 KRX 분류(등락률) 1콜로 전종목 cross-sectional이지만 RS Rating은 **종목당 252일 history** 필요 → full-universe 분포는 rate-limit 부담, scout 통과분(~10)만으론 min_symbols 미달. **선결 설계: 전 universe 일봉 캐시(예: 일별 종가 store) vs 정의 변경**. 별도 집중 설계 후 배선(졸속 금지, 원칙 D/H).
- ✅ **gap-up continuation 완료**(`981c604`, 종목당 일봉·specialist 패턴·tag-only). gap-DOWN/UP 대칭.
- ⛔ **OBV breakout divergence 제외**(2026-06-07 소스확인): V2 `momentum.py:799` "R39.1 v2 OBV direction filter 모두 효과없음. 최종 verdict: FAIL (-42.7/n=55) — 폐기 권장" = 저자 문서화 음의 엣지(NR7과 동일). OBV-rising 피처는 RS Rating/모멘텀 중복·저가치 → 거부.
- **결론: 깨끗한 순수-일봉 신호 트랜치 소진**(NR7·OBV 검증된 실패, 나머지 V2 일봉 디텍터는 V3 기보유[SCAN-8 매트릭스] 또는 US전용). **잔여 T4 = 데이터경로 선결 신호**(각각 다음 세션 신선 컨텍스트):
  - **OFI**(order-flow-imbalance): ⚠️ V3 `kis_feed.py`는 현재 **L1(best bid/ask 가격)만** 추출 — OFI가 필요한 **L1-5 호가 잔량(size)** 미파싱. 선결=⑴KIS inquire-asking-price 응답의 10단계 호가/잔량 파싱 확장(데이터경로) ⑵trader-side 진입 veto(주문측=**셰이크아웃 후·Codex safety**). 셰이크아웃 직전 부적합.
  - **동일자 dual-buy**(외인+기관): KIS 실시간 투자자 endpoint probe 선결(V3 supply_flow는 KRX T+1 streak — 다른 데이터).
  - **RS Rating provider**: 전 universe 252일 history 데이터소싱 설계(일별 종가 store vs 정의변경) 선결.

### T5 — 청산/리스크 거버너 (v3_trader, Codex safety 필수)
- 샹들리에 ATR 트레일 · 타임스톱/max-hold(stalled가 MAX_POSITIONS 슬롯 영구점유 방지) · 장마감 방어청산(intraday-close flatten) · MDD 블록(V3 `_compute_mtm` 위에 unrealized 포함) · 섹터/상관 포지션 캡 · 재진입 쿨다운.
- V2_1 매직넘버 테이블 거부 — shape만, 숫자는 재측정.

### T6 — DART 펀더멘털 + BOK 매크로 + VKOSPI (data-gated, 대표님 결정)
- DART: dart_api + dart_cache(SQLite TTL) → Piotroski F(soft decile) · SUE-PEAD(YoY proxy) · 부정공시(상폐/감리) hard 제외.
- BOK ECOS: KR 매크로(금리/CPI/yield) regime context.
- VKOSPI 공포게이트: 라이브 소스 4종 전멸 → 보류(소스 확보시).

### T7 — 운영 표면 (Discord ops + 브리핑 + 대시보드)
- Discord: !perf/!risk/!pnl/!chart/!news/journal + 예약 브리핑(preopen/close/daily_pnl digest). 매매제어 cog는 v3_trader.
- 대시보드: per-engine firing-rate + win-rate route(측정후가중 피드).

### T-env — API 키 이관 (소규모)
- 갭=Discord snowflake ID 3종(GUILD/SCAN_CHANNEL/ALERT_CHANNEL)→discord.env(대표님이 **KR 채널** 선택). 자격증명 값은 안전 이관(transcript 노출 금지).
- prod KIS 키·DISCORD_TOKEN_TRADING·crypto·US 키 = hard 제외(Phase 6/별도봇/저가치).

---

## 폐기 확정 (이식 안 함)
- tradingview/(crypto) · US 스캐너/13F/SEC-Form4/WSB/leveraged-ETF · 100점 SCORE_MODEL · pullback_to_ma20(V2 자가폐기 Sharpe<0) · weekly_evolution_summary(코드수정 카운트=vanity) · v2_1_candidate_exporter(candidate_writer로 대체) · HMM/GMM regime(과적합) · config/contracts 구버전.

## V2 삭제 precondition
T1~T7 완료 + 각 이식분 pytest/ruff green + (신호분) Track2 측정 배선 + env 키 이관 확인 → 그때 V2 디렉토리 폐기.
