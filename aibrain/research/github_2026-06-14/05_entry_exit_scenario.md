# 진입/청산 타이밍 · 트레이드 신호·시나리오 — GitHub 핫 리포 (2026-06-14 수집)

> STOCKBOT V3 ActivationEngine·EntryDecider·풀백 LIMIT 진입·추적스톱/scale-out/time-stop 강화 목적.
> 수집: 2026-06-14. gh search 키워드: "trading signals", "entry exit strategy", "trade management",
> "breakout strategy", "pullback entry", "mean reversion strategy", "trading bot signals".
> topic: trading-strategies, trading-signals. 전부 실 gh 출력 기반(환각 0).

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ | 언어 | 최근활동 | 한줄 | V3 관련성 |
|---|---|---|---|---|---|
| [je-suis-tm/quant-trading](https://github.com/je-suis-tm/quant-trading) | 10,079 | Python | 활발 | MACD·ORB·지지선 반전·Parabolic SAR·London Breakout 등 다전략 백테스트 모음 | **높음**: ORB 진입·지지선 반전(풀백과 유사)·SAR 추적스톱 참조 |
| [IlJuniorlI/TradingBot](https://github.com/IlJuniorlI/TradingBot) | 6 | Python | 활발 | 14 전략 플러그인·multi-regime adaptive_ladder 포지션 관리·time-stop·peak-giveback·peer-confirmed key-level | **매우 높음**: time-stop·scale-out ladder·peak-giveback·regime 분기·re-entry cooldown 직접 참조 |
| [bennycode/trading-signals](https://github.com/bennycode/trading-signals) | 954 | TypeScript | 활발 | 스트리밍 지표 라이브러리 + ProtectedStrategy(SL/TP kill-switch 내장) | 중간: ProtectedStrategy 설계 패턴 참조 |
| [naimkatiman/tradeclaw](https://github.com/naimkatiman/tradeclaw) | 32 | TypeScript | 활발 | 5 전략 프리셋(Classic/HMM/regime-aware/VWAP+EMA+BB/Full-Risk Pipeline)·TP1·TP2·TP3 분할 청산 | 중간: TP1/TP2/TP3 단계별 청산 구조 참조 |
| [SC4RECOIN/simple-crypto-breakout-strategy](https://github.com/SC4RECOIN/simple-crypto-breakout-strategy) | 26 | Go | 보통 | Larry Williams 일봉 레인지 돌파·k 파라미터 limit-order 진입·EOD 청산 | 중간: 일봉 레인지 돌파(ORB 동형)·limit 진입 로직 참조 |
| [bigmacman1129/crypto-ai-trading-bot](https://github.com/bigmacman1129/crypto-ai-trading-bot) | 76 | JavaScript | 활발 | 호가장 공백·hidden wall·liquidity sweep 탐지 기반 신호 | **높음**: OFI/OBI 계열 신호 보완 방향 참조 |
| [xMattC/mt5-quant-lib](https://github.com/xMattC/mt5-quant-lib) | 7 | MQL5 | 활발 | 모듈식 MQL5 라이브러리: 고정/breakeven/trailing/rule-based SL, TP 관리, 세션 필터 | 높음: breakeven 전환·trailing SL 규칙 기반 클래스 설계 참조 |
| [edgetrader/mean-reversion-strategy](https://github.com/edgetrader/mean-reversion-strategy) | 31 | Jupyter | 낮음 | Johansen 공적분+Ornstein-Uhlenbeck half-life 기반 평균회귀 | 낮음: 단일 자산 관련성 낮음(페어트레이딩 전용) |
| [bideeen/Building-A-Trading-Strategy-With-Python](https://github.com/bideeen/Building-A-Trading-Strategy-With-Python) | 64 | Jupyter | 낮음 | SMA 크로스오버·모멘텀/평균회귀 전략 기초 튜토리얼 | 낮음: 입문 교육용 |

---

## 2. 주목 리포 심층 (top 5~8)

### 2-1. IlJuniorlI/TradingBot ⭐6 — multi-regime adaptive trade management (V3 최고 관련성)

> **진입 트리거 방식**: TradingView screener → max_candidates 필터 → 14 전략 플러그인이 각각 `Candidate` 객체를 생성. `Candidate.activity_score`, `directional_bias`, `setup_quality_score`, `execution_quality_score` 필드로 시스템이 우선순위 결정. 전략별 entry는 `peer_confirmed_key_levels`처럼 HTF 지지/저항 레벨 터치 후 LTF 트리거 확인(2단계 시간대 구조) 또는 `volatility_squeeze_breakout`처럼 압축 구간 돌파 확인.

**청산 규칙 (실제 config 값 기반)**:
```
trade_management_mode: adaptive_ladder  # 기본 모드
- adaptive: R-multiple 기반 적응형 관리 + 기본 trailing-stop
- adaptive_ladder: 사다리형 TP 승격 + 구조적 SL 래칫, generic trailing 억제
- sr_flip: 지지/저항 플립 시 청산
- none: 고정 SL/TP만

time_stop_minutes: 45           # 45분 경과 + |return| < 0.3% 시 scratch 청산
time_stop_min_return_pct: 0.003

peak_giveback_enabled: true     # 피크 R-배수 도달 후 되돌림 청산
peak_giveback_min_r: 1.0        # 1R 피크 이후 활성화
                                # 1R 피크 → 50% 되돌림 / 2R 피크 → 40% / 3R+ → 30%

trailing_stop_pct: 0.014        # adaptive fallback용 1.4%
default_stop_pct:  0.018        # 기본 SL 1.8%
default_target_pct: 0.038       # 기본 TP 3.8%
```

**시나리오 분기**:
- **re-entry 쿨다운**: `cooldown_direction_aware=true` → (symbol, side) 키로 쿨다운, 반대 방향 즉시 허용
- **same-level block**: 손절 후 동일 레벨(ATR 기준 범위 내) 재진입 30분 차단 → 연속 손절 방지
- **Fib-pullback override**: 새 진입이 [0.5, 0.786] 피보나치 되돌림 구간이면 same-level block 무시
- **breakeven 보호**: +0.5R 도달 시 BEP로 SL 상향 (0.5~1R 구간 보호)
- **peak-giveback**: 1R+ 도달 후 tiered 되돌림 비율 초과 시 청산 (1R~3R+별 floor 다름)

**V3 격차 대비**: V3는 time-stop, peak-giveback, same-level block, direction-aware cooldown 미구현. adaptive_ladder의 전략별 ladder 메타데이터 기반 SL 래칫 구조 미구현.

---

### 2-2. je-suis-tm/quant-trading ⭐10,079 — 다전략 백테스트 모음 (V3 참조 알고리즘)

**진입 트리거 방식**:
- **MACD Oscillator**: short MA > long MA → long / 역전 → exit. 추세 모멘텀 기반.
- **London Breakout**: 특정 시간대(런던 세션 개장 전) 고/저 범위 → 돌파 시 limit-order 진입. V3 ORB와 동형.
- **Parabolic SAR**: 각 봉에서 SAR 계산 → 가격이 SAR 위면 long, 아래면 short. **추적 청산 지표**로 직접 활용.
- **Heikin-Ashi**: 평균 봉으로 소음 필터 후 연속 같은 색 봉 = 모멘텀 확인. 단 "느린 반응 → SL 반드시 병행" 명시.
- **Shooting Star**: 캔들 패턴 기반 반전 신호 (고점 긴 위꼬리 = 매도세 우위). 단독 entry보다 확인 신호로.

**공통 패턴**: 기술적 진입 신호 + 시간대 필터(런던 ORB처럼) + SL 포지션 명시.

---

### 2-3. bennycode/trading-signals ⭐954 — ProtectedStrategy 패턴

**핵심 설계 패턴**:
```typescript
// ProtectedStrategy 베이스 클래스 - SL/TP kill-switch 내장
// 서브클래스는 OrderAdvice (BUY/SELL) 반환에만 집중
// 세션 상태·브로커 주문·체결 처리는 프레임워크가 담당

interface Strategy {
  update(candle: Candle): OrderAdvice;  // 전략 로직만
}
class ProtectedStrategy extends Strategy {
  // stop-loss / take-profit kill-switch 자동 관리
  // replace-mode: 이미 포지션 있을 때 중복 진입 차단
}
```

**지표 특징**: 스트리밍-first (매 봉 incremental update), replace-mode (이전 봉 값 교체 가능 = 미완성 봉 처리), lazy evaluation (백테스트 최적화).

---

### 2-4. naimkatiman/tradeclaw ⭐32 — 3단계 TP 구조

**신호 생성**: RSI + MACD + EMA + Bollinger Bands + Stochastic + ADX 멀티 지표 confluence → 신뢰도(confidence) 점수 45~92% 산출 → BUY/SELL/HOLD 분류. Confidence 70~84 = Standard, 85+ = Premium.

**청산 구조**:
```
TP1  — 초기 목표 (Free 플랜도 제공)
TP2  — 중간 목표 (Pro)
TP3  — 최종 목표 (Pro)
```
→ scale-out 방향성: TP1 도달 시 일부 청산 → 잔량 TP2/TP3 유지. V3의 `ENTER_SMALL` 후 추가 진입과 대칭적으로, **청산의 분할 실현**. 모든 신호를 DB에 기록하여 Track Record 공개(체리피킹 방지, 원칙 A와 동일 철학).

---

### 2-5. SC4RECOIN/simple-crypto-breakout-strategy ⭐26 — Larry Williams 일봉 레인지

**전략**:
1. 전일 고/저 레인지 계산
2. `limit_price = prev_low + k × (prev_high - prev_low)` (k=0.6 기본) 로 limit-order 제출
3. EOD(장 마감) 전 포지션 청산 (time-stop의 극단 형태)

**주목점**: limit-order 진입이 market-order보다 평균 진입가 개선. k 파라미터가 V3의 activation 임계값과 유사한 역할. stoploss=2% 하드코딩.

---

### 2-6. bigmacman1129/crypto-ai-trading-bot ⭐76 — 유동성 기반 신호

**신호 유형**:
- 호가장 공백(order book gap) 탐지 → 가격이 공백 구간 향할 때 진입 신호
- hidden wall 탐지 → 대형 지정가 주문이 숨겨진 레벨 식별
- liquidity sweep 탐지 → stop-cluster 건드린 후 반전(stop-hunt reversal)

**V3 관련성**: V3의 OFI/OBI 신호(호가 불균형)와 방향 동일. "stop-cluster 아래 SL 배치 → sweep 후 반전" 패턴은 V3 SWING_TREND_FOLLOW의 지지선 직하단 SL 원칙과 일치.

---

### 2-7. xMattC/mt5-quant-lib ⭐7 — 모듈식 SL 관리 클래스

**SL 관리 유형 (MQL5)**:
- 고정 SL (fixed distance)
- Breakeven SL (수익 X% 도달 시 SL → 진입가)
- Trailing SL (가격 상승에 따라 SL 자동 상향)
- Rule-based SL (구조적 레벨/ATR 기반 SL 재산출)
- Time/session 필터 (특정 시간대 외 주문 차단)

**설계 패턴**: 각 SL 타입이 독립 클래스 → EA(봇)는 조합만. V3의 `ChandlierStop` + `order_loop.py` 구조와 동형.

---

## 3. 진입/청산 패턴 카탈로그

### 3-1. Breakout (돌파) 계열

| 패턴 | 진입 트리거 | SL 위치 | TP/청산 | V3 archetype |
|---|---|---|---|---|
| **ORB** (Opening Range Breakout) | 초기 N분 고/저 돌파 시 market-order | 레인지 반대편 | ATR 배수 or EOD | ORB archetype (있음) |
| **London Breakout** | 세션 개장 전 레인지 돌파 | 레인지 내부 | 고정 TP or EOD | ORB와 동형 |
| **Larry Williams 일봉 레인지** | 전일 저가 + k×레인지 도달 시 limit-order | 2% 고정 | EOD 강제 청산 | PULLBACK_LIMIT과 유사 |
| **Volatility Squeeze Breakout** | Bollinger Band + ATR 압축 후 팽창 시 | BB 내부 경계 | Adaptive ladder | 없음 (추가 후보) |

### 3-2. Pullback (되돌림) 계열

| 패턴 | 진입 트리거 | SL 위치 | TP/청산 | V3 archetype |
|---|---|---|---|---|
| **Fib Pullback** | 추세 후 0.5~0.786 되돌림 구간 limit-order | 0.786 직하 (롱 기준) | 전고점 돌파 후 | PULLBACK_LIMIT (있음) |
| **Trend Pullback Continuation** | HTF 추세 확인 + LTF 되돌림 종료 확인 | 직전 구조적 저점 | 구조적 고점 or Trailing | SWING_TREND_FOLLOW 부분 |
| **Support Reclaim** | 레벨 이탈 후 복귀(reclaim) 확인 | 레벨 직하 | 레벨 위 구조적 목표 | WATCH_TRIGGER 계열 |

### 3-3. Mean Reversion (평균 회귀) 계열

| 패턴 | 진입 트리거 | SL 위치 | TP/청산 | V3 관련성 |
|---|---|---|---|---|
| **RSI Oversold** | RSI < 30 or Connors RSI2 극단 | 직전 저점 아래 | RSI 중립 복귀 or 이평 | Connors RSI2 (있음) |
| **Bollinger Reversion** | 볼린저 하단 이탈 후 복귀 | 이탈 저점 | 중심선 or 상단 | 없음 (추가 후보) |
| **Intraday Pullback/Rebound** | 강한 종목 내 당일 되돌림 | 당일 구조적 지지 | 당일 고점 or EOD | VALUE_PULLBACK 방향 |

### 3-4. 포지션 관리 패턴

| 패턴 | 트리거 | 효과 | V3 현황 |
|---|---|---|---|
| **Breakeven move** | 진입 후 +0.5R 도달 | SL → 진입가 상향 (무위험화) | 구현 필요 |
| **Adaptive Ladder (scale-out)** | TP1 도달 | 일부 청산 + SL 래칫 + 잔량 TP2/TP3 | 구현 필요 |
| **Peak Giveback** | 피크 R 도달 후 되돌림 비율 초과 | 잔량 전부 청산 | 구현 필요 |
| **Time-Stop** | N분 경과 + |수익| < X% | Scratch 청산 (dead-capital 회수) | 구현 필요 |
| **Same-Level Block** | 손절 후 동일 레벨 재진입 | N분간 차단 | 구현 필요 |
| **Direction-Aware Cooldown** | 손절 후 재진입 | 같은 방향만 쿨다운, 반대 허용 | 부분 구현 (중복 체크) |
| **Parabolic SAR Trailing** | 매 봉 SAR 재산출 | SL을 SAR 위치로 자동 추적 | Chandelier로 대체됨 |

---

## 4. V3 적용 아이디어 (측정 전제·원칙 G)

> **원칙 G 선제 명시**: 아래 아이디어는 전부 "family={} 상태로 forward edge 측정 → DSR/PBO 통과 → 가중 활성화" 순서. 측정 없이 진입 조건 변경 금지.

### 아이디어 1. Time-Stop (dead-capital scratch 청산)

**출처**: `IlJuniorlI/TradingBot` `risk.time_stop_minutes=45, time_stop_min_return_pct=0.003`.

**내용**: 진입 후 45분(또는 N봉) 경과 + |수익률| < 0.3% 이면 손절 없이 scratch 청산. "움직이지 않는 포지션"이 다음 셋업 자본을 잠그는 문제 해결. V3 archetype 중 SWING_TREND_FOLLOW는 수일 보유 가능 → time-stop 기간 조정 필요(일봉 기준 N일 이상 횡보).

**V3 구현 경로**: `order_loop.py` `_manage_position` 내 time-based scratch 조건 추가. `RiskParams`에 `time_stop_bars: int = 0`(기본 OFF)·`time_stop_min_return_pct: float = 0.003` 추가 → env 배선. `PaperBroker.held_bars_since_entry` 카운터 또는 `position.entry_time` 비교.

**측정 전제**: time-stop 발동 건의 익일/3일 forward 수익률 분포를 측정해 "scratch가 맞았는가 아니면 그 후 회복했는가" 검증 후 파라미터 확정.

---

### 아이디어 2. Breakeven + Peak-Giveback 조합 (수익 보호 2-layer)

**출처**: `IlJuniorlI/TradingBot` `peak_giveback_enabled=true, peak_giveback_min_r=1.0`.

**내용**:
- Layer 1 (Breakeven): 진입 후 +0.5R 도달 → SL을 진입가로 상향 (무위험 상태 진입).
- Layer 2 (Peak-Giveback): 이후 피크 R 기록 → 되돌림 비율(1R→50%, 2R→40%, 3R+→30%) 초과 시 잔량 전부 청산.

**V3 구현 경로**: `PositionManager` 또는 `order_loop._update_protective_order`에 추가. `position.max_favorable_r`(피크 R 추적)·`position.breakeven_applied` 플래그. Chandelier stop과 병렬: min(chandelier_stop, breakeven_stop) 사용.

**측정 전제**: 현재 V3 포지션(paper 섀도우 포함)의 MFE 분포 측정 → "평균 몇 R까지 갔다가 얼마나 되돌아오나" 확인 후 tier 숫자 결정.

---

### 아이디어 3. Adaptive Ladder TP (단계별 scale-out + SL 래칫)

**출처**: `IlJuniorlI/TradingBot` `trade_management_mode=adaptive_ladder`·`naimkatiman/tradeclaw` TP1/TP2/TP3.

**내용**: TP1 도달 → 전체 수량의 1/3 청산 + SL을 진입가로 래칫(무위험화). TP2 도달 → 추가 1/3 청산 + SL을 TP1으로 래칫. 잔량은 Trailing Stop 또는 Peak-Giveback으로 관리.

**V3 구현 경로**: `TranchePlan` (P6 분할진입, 이미 구현) 구조를 청산 방향으로 역용 → `ExitLadder` 유사 dataclass 추가. `order_loop`에서 TP1/TP2 가격 도달 감지 → 분할 SELL. V3 현재 ENTER_SMALL 계획(anti-martingale)과 대칭적으로 "exit ladder"가 완성.

**측정 전제**: 단일 TP 대비 ladder TP의 net-of-cost 수익 비교(특히 runaway 종목에서 ladder가 얼마나 더 캡처하는가) forward 측정.

---

### 아이디어 4. Same-Level Block + Direction-Aware Cooldown (연속 손절 차단)

**출처**: `IlJuniorlI/TradingBot` `same_level_block_minutes=30, same_level_block_atr_mult=0.3, cooldown_direction_aware=true`.

**내용**: 손절 후 동일 레벨(ATR 0.3배 이내) 재진입 30분 차단 → "breakout-chase → stop → 재진입 → stop" 연속 손절 패턴 방지. Direction-aware: LONG 손절은 LONG 재진입만 차단, SHORT 셋업은 즉시 허용.

**V3 구현 경로**: `observe_loop._dry_run_entry` 또는 `order_loop._evaluate_and_submit_entry`에 `position_store`에서 최근 손절 정보 조회 → 레벨 ATR 비교 → BLOCK. Fib-pullback 진입이면 override(V3 PULLBACK_LIMIT은 이미 구조적으로 다른 레벨).

**측정 전제**: 연속 손절 발생 빈도(paper data 누적 후) 측정 → block이 실제로 유효한지 확인 후 임계값 결정.

---

### 아이디어 5. Parabolic SAR를 추적스톱 보조 지표로 추가

**출처**: `je-suis-tm/quant-trading` Parabolic SAR 전략, `xMattC/mt5-quant-lib` rule-based trailing SL.

**내용**: 현재 Chandelier Exit(ATR 기반)가 V3 주 추적스톱. SAR를 병렬로 계산해 `max(chandelier_stop, SAR)` 사용 → SAR가 가파른 추세에서 Chandelier보다 빠르게 추적하는 구간에서 수익 보호 강화.

**V3 구현 경로**: `common/indicators/` 또는 `KisIndicatorFeed`에 SAR 계산 추가(공식: `SAR_n = SAR_{n-1} + AF × (EP - SAR_{n-1})`, AF 초기 0.02 스텝 0.02 최대 0.20). `order_loop._update_protective_order`에서 두 스톱 중 높은 값(롱 기준) 사용.

**측정 전제**: Chandelier-only vs Chandelier+SAR max의 보유일·MFE·MAE 비교 측정.

---

## 5. 제외/주의 항목

| 리포/패턴 | 제외 사유 |
|---|---|
| AI 신호 서비스형 리포 (roman-rr/trading-skills, luuisotorres/polymarket-intelligence 등) | 백테스트 없는 신호 장사, 출처 불명 승률, 과최적화 의심 |
| 페어 트레이딩 계열 (edgetrader/mean-reversion-strategy, garvit-kudesia91/Statistical-Arbitrage 등) | KR 단일 자산 롱 전략과 무관 (양방향 헤지 전제) |
| 0DTE 옵션 전략 (IlJuniorlI/TradingBot 내 zero_dte_etf_options) | KR 주식 현물 V3와 상품 구조 다름 |
| ML/LSTM 신호 (anknpolley123/BTCDump, 암호화폐 ML 예측형 다수) | 원칙 G 위반(백테스트≠V3 진입 조건 반영), 과적합 위험 |
| HMM/GMM 기반 regime 분류 (tradeclaw HMM preset) | V3에서 이미 기각 (aibrain/state/STATUS.md ⛔ hmm/gmm) |
| 초단타(HFT)/마이크로초 레이턴시 전략 | KIS API 레이턴시·주문 구조와 불합치 |

---

*수집: 2026-06-14 · gh search (search rate-limit 30회 소진 후 재시도 포함) · README 직접 확인 리포: je-suis-tm/quant-trading, IlJuniorlI/TradingBot, bennycode/trading-signals, naimkatiman/tradeclaw, SC4RECOIN/simple-crypto-breakout-strategy, bigmacman1129/crypto-ai-trading-bot, xMattC/mt5-quant-lib, edgetrader/mean-reversion-strategy.*
