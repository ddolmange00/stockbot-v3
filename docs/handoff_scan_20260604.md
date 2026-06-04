# 스캔 시스템 인수인계 — 2026-06-04 야간 세션 → 다음(장중) 세션

> 이 문서 1개로 다음 세션이 바로 장중 작업에 진입한다. SSOT 로드맵은 `PHASES.md` "🔭 스캔 시스템 완전구축 로드맵".
> 작성 시점: 2026-06-04 03:30 KST. baseline commit = `e61fdab` (1532 passed, ruff clean).

---

## 0. 한 줄 요약

스캔 시스템의 **구조적 척추(ScanProfile) + 신호 2종(momentum·종가강도) + activation 정책**이 완성됐다(야간, 8커밋). 남은 건 전부 **장중 라이브 데이터 게이트** 또는 **안전 크리티컬 대형 리팩터**라서 다음 세션의 첫 일이 **장중(09:00–15:30 KST) 라이브 probe**다.

---

## 1. 오늘(야간) 완료 — 커밋 목록

| commit | 슬라이스 | 한 줄 |
|---|---|---|
| `a261f86` | SCAN-8 momentum | 52w breakout(Minervini)+pocket pivot(O'Neil) V2 1:1 디텍터+어댑터+등록 |
| `169aeca` | SCAN-2a | ScanProfile 정책테이블 + capability 게이팅 + dispatch |
| `e97ba4e` | SCAN-2b | /scan refresh를 profile 경로로(INTRADAY→CLOSE_REVIEW honest degrade) |
| `291b211` | SCAN-7 | archetype별 baseline activation(rvol_confirm 비universal) |
| `e389323` | SCAN-9 종가강도 | close_strength soft 신호 + always-run 엔진 |
| `e61fdab` | SCAN-9 측정배선 | 종가강도를 RANK_QUOTA reject snapshot에 기록(측정 가능화) |
| `e121ca0`·`11a56ee` | docs | PHASES/CLAUDE 갱신 |

**규율 준수**: 신규 신호 전부 `family_scores 비움`(랭킹 무영향, 측정후가중) · 미배선 데이터 profile은 fail-loud(dangling 금지) · 모든 슬라이스 Codex 교차검수 후 2단계 판단.

---

## 2. 내일 장중 — 우선순위 1: SCAN-5 라이브 probe (09:00–15:30 KST에만)

> ⚠️ 새벽엔 불가. KRX/KIS 라이브 응답이 있어야 검증된다. 휴장일이면 다음 거래일로.

### 2-1. observe_loop 라이브 — 신규 SCAN-2/7 배선이 candidate를 깨지 않는지 (최우선)
```bash
python -m v3_trader.runtime.observe_loop --env-file env/trader.paper.env --max-passes 2
```
**확인 항목(주문 0건이어야 함 = 구조적)**:
- candidate의 `activation_required`에 **rvol_confirm이 SCAN-7 정책대로** 붙는지(INTRADAY_MOMENTUM/SWING_BREAKOUT엔 있고, mean-reversion엔 없는지) — 이번에 바꾼 핵심.
- watcher가 실 key-level 크로스에 발화하는지(V2 vwap 필드명류 사고 사전탐지).
- `kospi_trend_ok`가 라이브 KOSPI 지수로 PASS 평가되는지.
- 빙그레(005180 1주, manual_probe)는 external 격리 유지.

### 2-2. by_ticker(today) 15:30 후 완료봉 검증 (SCAN-3 MAJOR 잔여)
**문제**: `KrxBarProvider._cutoff()`는 15:30 KST 후 오늘을 완료봉으로 포함하지만, **pykrx `get_market_ohlcv_by_ticker(today)`가 15:30 후 실제로 완료봉(양수·확정)을 주는지 미검증**. partial/lagged를 주면 RVOL/turnover 오염 가능.
```bash
# 15:30 KST 이후 실행. by_ticker(오늘)의 종가/거래량이 장중값 아닌 확정 완료봉인지 수동 확인.
.venv/bin/python -c "from pykrx import stock; import pandas as pd; \
df = stock.get_market_ohlcv_by_ticker('<오늘YYYYMMDD>', market='KOSPI'); \
print(df.loc['005930'])"  # 삼성전자 종가가 당일 종가와 일치하는지
```
→ 결과를 `docs/`에 기록. 미완료봉이면 cutoff에 "by_ticker today 완료성 검증 가드" 추가(PHASES SCAN-3 MAJOR 잔여 참조).

### 2-3. KIS NXT 통합시세 probe (SCAN-5 본체)
**목적**: NXT(넥스트레이드) 프리(08:00–08:50)/애프터(15:40–20:00) 데이터를 KIS read-only로 받을 수 있는가 → INTRADAY/NXT profile의 데이터 소스 확정.
- FHKST01010100(현재가)·0200(호가)·FHKST03010200(분봉)이 **NXT/통합 필드를 주는지**, 시간외 전용 TR이 있는지, WebSocket 필요한지.
- 산출물: `docs/kis_nxt_probe_<date>.md` + fixture + capability matrix.
- ⚠️ 필드명 추정 금지(원칙 A, V2 vwap 사고). 실 응답에서 직접 복붙.

---

## 3. 우선순위 2: SCAN-4 KisQuoteOnlyConfig + common read-only KIS 승격

> **전용 세션 권장**. 야간/짧은 세션 부적합.

- **목적**: 계좌 없는 read-only KIS quote stack을 `common/`으로 승격(discord가 v3_trader import 불가 → 공유 1차요소는 common). INTRADAY_HOT/NXT profile의 데이터 전제.
- **⚠️ 안전 크리티컬**: 현 `v3_trader/execution/`의 kis_config/auth/transport/client를 옮기면 **order_loop·observe_loop·kis_order_client 등 주문경로 import 표면을 광범위하게 건드린다**. → `/codex-safety` + `/codex-review` 필수, v3_trader는 common 재export로 무동작 변경 보장.
- **결정 필요**: 승격(이동+재export) vs 신규 common 모듈(중복). architecture.md는 "승격"을 명시.
- config(KisQuoteOnlyConfig) 자체는 야간 빌드 가능하나, NXT TR_ID/필드는 SCAN-5 probe 후 확정. 소비자 없는 선제 config = dangling(원칙 D) → 승격과 묶어서.

---

## 4. 우선순위 3+: SCAN-6 / SCAN-8 잔여 / SCAN-9 잔여

- **SCAN-6 분봉 provider**: SCAN-4/5 후. IntradayBarProvider(기존 `kis_minute_feed.fetch_live_minute_bars` 바인딩)+ORB/VWAP+live RVOL pace. **완료 시 `scan_profile.py`의 INTRADAY_HOT를 minute_bars로 runnable화 + `scan_runner._LEGACY_MODE_TO_RUNNABLE_PROFILE`의 INTRADAY 매핑을 INTRADAY_HOT으로 복귀**(현재는 분봉 부재로 CLOSE_REVIEW degrade).
- **SCAN-8 잔여**: ORB/VWAP(분봉 의존=SCAN-6 후) · Swing/Gap/Event(일봉 추가 디텍터, 단 VCP/oversold/gapdown와 중복 회피 + 측정 전 점수가중 금지).
- **SCAN-9 잔여**: sector RS rotation(섹터 주도주, 한국 테마장) · DART swing/long soft · **VKOSPI 공포지수는 4소스 전멸(메모리 `reference-vkospi-kospi-regime-20260603`)이라 소스 확보 전 보류**.

---

## 5. 연기 항목 (방치 아님 — 명시 추적, 원칙 B/D)

| 항목 | 왜 연기 | 트리거 |
|---|---|---|
| candidate 파일명 profile 충돌 | NXT_PRE↔PREMARKET_DAILY 둘 다 legacy "PREMARKET" — 현재 NXT 게이트 OFF라 무충돌 | NXT profile 배선(SCAN-4/5) 시 candidate 스키마에 profile 필드 추가 or 파일명에 profile |
| CLOSE_REVIEW 익일 carryover | "내일 주목 종목"=candidate trading_date를 다음 거래일로+trader loader 수용 = **cross-process 대표님 결정 필요** | 대표님 결정 후 |
| gapdown_reclaim rvol_confirm 재검토 | Codex 지적: reclaim≠continuation이라 거래량 게이트 의미 어긋남 | 별 슬라이스(어댑터 조건 변경) |
| 종가강도/수급/공매도/뉴스 tag의 reject 측정 | 종가강도는 RANK_QUOTA reject 측 완료(`e61fdab`). 나머지 soft tag(supply/short/news)는 미측정 | Track2 verdict 슬라이스서 soft_score_snapshot 확장 |
| Track2 첫 verdict 실행 | reject_records 축적 중(`shared/reject_records/KR_*.jsonl`) | 장 종료 후 아래 명령 |

**Track2 verdict 실행**(장 종료 후, reject 효용 측정):
```bash
.venv/bin/python -m v3_discord.scanner.reject_tracker.verdict_runner \
  --reject-file shared/reject_records/KR_<date>.jsonl --git-sha <cohort-sha>
# --git-sha 미지정=현재 HEAD cohort만(다른 코드버전 reject 제외). 현 HEAD=e61fdab
```

---

## 6. 라이브 스캔 트리거 (참고)

```bash
# 장전 스캔(launchd 평일 08:30 자동, 수동 실행도 가능). profile 명시(시각 auto-resolve 금지).
.venv/bin/python -m v3_discord.scan_runner --env-file env/discord.env --profile premarket_daily --log-json
# 현재 runnable profile: premarket_daily, close_review (daily 데이터). 나머지는 ScanProfileUnavailable fail-loud.
```

---

## 7. 주의사항 (사고 방지)

- **원칙 A**: KIS/NXT 필드명은 probe 실응답에서 직접 복붙(추정 금지, V2 vwap 사고). 도구 스키마 예시·자기보고는 출처 아님.
- **측정후가중(⑤)**: 새 신호는 family_scores 비움으로 먼저 emit → reject_tracker 측정 후 가중. 매직넘버 curve-fit 금지.
- **Codex 의무**: 의미있는 코드 작업은 Codex(`/codex-review`·`/codex-safety`·`/codex-quant`) 교차검수 후 완료 선언. 2단계 판단(사실검증→V3적합성) + 채택/기각 근거.
- **dangling 금지(D)**: 데이터 없는 경로 만들지 말 것. capability 게이트가 이미 fail-loud로 강제.
- **세션 분리**: SCAN-4(대형 리팩터)는 전용 세션. 한 세션 2 Phase 금지(컨텍스트 압축).

---

## 8. 라이브 검증 결과 (2026-06-04 장중 세션, 14:51–15:04 KST)

> 핸드오프 작성 시 "야간 불가"로 적었으나, 실제로는 목요일 장중이라 🔴 라이브 검증을 실행함.

### 8-1. observe_loop 라이브 (2-1) — ✅ PASS
`run_id=paper-20260604054930-4d6c`, 2패스. `auth_ok=true`·`orders_submitted=0`(구조적)·`priced_symbols=10/10`(unpriced 0)·gate 전부 `allowed:true`.
- **SCAN-7 정밀 검증**: candidate 파일(08:31 launchd 산출, SCAN-7 커밋 02:11 이후)의 `activation_required`가 정책 코드와 **정확히 일치**. 예 007310(INTRADAY_MOMENTUM,INTRADAY_ORB,SWING_PULLBACK) → `[spread_ok,kospi_trend_ok,rvol_confirm,vwap_control,orb_hold,level_respect]` = universal+by_type 합집합 그대로. 모든 candidate가 universal baseline으로 시작 → SCAN-7 merge 프로덕션 작동.
- **kospi_trend_ok**: 어느 candidate unmet에도 없음 = 전부 PASS → B-1-6 KOSPI 레짐 라이브 작동.
- **발견(Track2 calibration 항목, 로직변경 아님)**: 10종목 전부 `INTRADAY_ORB` 타입(분류기 `bar.rvol>=1.5`→ORB). INTRADAY_ORB→rvol_confirm이므로 GAP_FOLLOW·SWING_PULLBACK(rvol 미요구) 후보도 ORB 타입 때문에 rvol_confirm이 붙음 → SCAN-7의 mean-reversion 면제가 실무에서 거의 inert. 버그 아님(분류기 정직). 원칙 G: 측정 전 변경 금지 → Track2가 "rvol_confirm이 좋은 mean-reversion 진입을 죽이는지" 측정 후 결정.

### 8-2. KIS NXT/통합시세 probe (2-3) — ✅ 메인세션 확정 → `docs/kis_nxt_probe_20260604.md`
**핵심**: `FID_COND_MRKT_DIV_CODE='UN'`만으로 통합(KRX+NXT) 시세를 기존 TR에서 획득(UN 거래량≈J+NX 합 실측). inquire-price/orderbook/minute 3 TR 전부 J/NX/UN rt_cd=0. UN은 J 대비 `ovtm_vi_cls_code`+`stac_month` 2필드만 누락, 스캐너 소비필드(VWAP·OHLCV·status 5종) 전부 존재 → 기존 파서 무변경 호환. **별도 NXT TR 불요 → SCAN-4/6 리스크 대폭 감소.**
- ✅ **NXT 애프터마켓(15:46 KST 추가 probe) 확정**: KRX 마감 후에도 NX/UN가 라이브 시세 제공(NX 거래량 증가·분봉 생산·UN=J+NX 유지) → NXT_AFTER profile 데이터 소스 확정. **잔여 미검증=프리마켓(08:00–08:50)만**(익일 장전 probe).

### 8-3. by_ticker(today) 완료봉 (2-2) — ✅ 확정 (15:48 KST)
`get_market_ohlcv_by_ticker(today, KOSPI)` [KRX authed] 948행, 005930 C=351500=라이브 J 종가 MATCH·full-day vol. → 마감 ~18분 후 확정 완료봉, **SCAN-3 cutoff 오늘 포함 신뢰**(CLOSE_REVIEW는 15:45+ 권장). 정정: by_ticker는 KRX 인증 필요(익명 아님), 실 provider는 이미 인증=버그 없음.
