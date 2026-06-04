# SCAN-6 intraday signals 설계 (ORB/VWAP/RVOL-pace) — V2 매핑 + V3 포팅 계획

> 슬라이스 3 (다음 세션). 데이터층(슬라이스1+2: KisQuoteOnlyConfig + fetch_intraday_minute_bars)은
> **라이브 검증 완료**(2026-06-04 19:01 KST, UN intraday 240봉). 입력=`common.market_data.kis_minute_records.MinuteBar`
> (timestamp tz-aware KST + OHLCV). V3 규율: **family_scores 비움**(측정후가중, Track2 전 점수 금지)·
> 매직넘버는 `IntradayParams`·honest-None·**look-ahead 가드**(평가시점 이후 봉 미사용)·Codex `/codex-quant` 필수.

## 1. ORB (Opening Range Breakout) — V2 1:1 포팅 가능
출처: `/Users/ljm/STOCKBOT_V2/pipeline/scanners/orb_breakout.py` (KR)
- **레인지**: 정규장 첫 **15분**(09:00–09:15 KST) 봉 → `range_high=max(High)`, `range_low=min(Low)`. (V2 `_RANGE_END_HHMM="09:15"`, `opening=df.iloc[:15]`)
- **돌파**: 최신봉 `close > range_high`.
- **거래량 surge**: `vol_ratio = cur_vol / mean(prev 14 bars vol)`, 임계 **2.0** (`_VOL_LOOKBACK=14`, `_VOL_SURGE_MULT=2.0`). shadow 변형은 strict 3.0.
- **turnover 게이트**: `Σ(Close*Volume) ≥ ₩5B` (`_MIN_TURNOVER_KRW=5e9`).
- **plan(참고, V3는 trader activation이 결정)**: SL=range_low, TP1=entry+range_size, TP2=entry+2*range_size.
- **V3 포팅**: `compute_orb(bars, params)` → ORB(range_high/low·broken·vol_ratio·turnover). 정규장 첫15분 필터(UN 애프터봉 제외 주의)·<15봉 None·lookahead 없음(최신봉만 비교). candidate_type INTRADAY_ORB activation=orb_hold+rvol_confirm(SCAN-7 이미 매핑).

## 2. VWAP — V2에 분봉 VWAP **없음** → V3 신규(grounded)
- ⚠️ V2 `vwap_reclaim_dip.py`는 **분봉 VWAP 아님** = 일봉 proxy(gap-down + close>midpoint). 진짜 누적 VWAP은 `engine/anchored_vwap.py`(일봉, 미사용).
- **anchored_vwap TP 공식 채택**: `TP=(H+L+C)/3`, `VWAP_t=Σ(TP_i*V_i)/Σ(V_i)` 누적.
- **V3 분봉 VWAP**: `compute_vwap(bars)` → VWAP(vwap_price·`vwap_dev_pct`=(close-vwap)/vwap*100·above_vwap·reclaim flag). ⚠️**필드명 명시 확정**(V2 vwap_dev_pct vs vwap_chg 사고 재발 방지): `vwap_price`/`vwap_dev_pct`/`above_vwap`. honest-None(빈 봉·Σvol=0). lookahead 없음(누적 up-to-last).

## 3. RVOL intraday pace — V2엔 세션정규화 **없음** → V3 KisIndicatorFeed가 레퍼런스
- V2 volume scanner 전부 daily(money_mult·vol_mult), 세션경과 정규화 없음.
- **V3 레퍼런스 = `v3_trader/execution/kis_indicator_feed.py` `session_normalize`**(V2 surge_monitor parity): 부분 누적 acml_vol ÷ 종일 baseline은 장초반 과소·장후반 과대 → KR 정규장 390분 경과분율로 종일페이스 환산, floor 0.05. discord는 v3_trader import 불가 → **동일 순수 로직을 intraday_signals에 재구현**(또는 common 승격 검토).
- `compute_rvol_pace(today_cum_vol, avg_daily_volume, session_elapsed_frac)` → pace. baseline(avg_daily_volume)=daily history 주입(KRX). honest-None(baseline≤0). ⚠️UN 애프터봉 포함 시 정규장 분율 모델 재검토(애프터=정규장 외).

## 4. 슬라이스 3 → 4 순서
- **슬라이스3**: `v3_discord/scanner/intraday_signals.py`(ORB+VWAP 우선, RVOL-pace는 세션모델 정리 후) 순수 디텍터 + 테스트 + Codex `/codex-quant`(lookahead·공식·KR세션). family_scores 비움.
- **슬라이스4**: 펀넬 배선 — scan_orchestrator에 `intraday_provider` seam(daily_history_provider 패턴=scout 통과분만 분봉 fetch, rate-limit) + INTRADAY_HOT capability advertise(scan_profile minute_bars) + activation_policy INTRADAY 매핑 갱신 + reject_context. **이것이 dangling 제거(생산 소비자) 단계** → Codex safety. 라이브 e2e(키 주입됨).

## 5. KR strength(체결강도)·orderbook imbalance (V2 kr_strength_surge, 향후)
- KIS `inquire-ccnl`(FHKST01010300) `tday_rltv`(체결강도, ≥150) + 호가 `total_bidp_rsqn`/`total_askp_rsqn` bid/ask≥1.5. SCAN-9/추가 specialist 후보(분봉 아님=실시간 체결/호가, 별 TR probe 필요).
