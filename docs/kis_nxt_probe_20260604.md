# KIS NXT/통합시세 라이브 probe — 2026-06-04 (SCAN-5)

> **환경**: KIS 모의(paper), read-only(`KisReadOnlyClient`, 주문 메서드 0=구조적 무주문).
> **시각**: 2026-06-04 15:00–15:04 KST (KRX 연속세션 중, **NXT 메인세션** 09:00–15:20).
> **종목**: 005930 삼성전자 (NXT 상장·유동성 충분).
> **원칙 A**: 아래 모든 필드명·값은 **라이브 실응답에서 직접 기록**. 추정 없음.
> **방법론 주의**: MRKT_DIV 코드 NX/UN은 "추정 후 baking"(V2 vwap 사고)이 아니라 **코드를
> 바꿔 호출→실응답 기록**한 경험적 probe. 가설 검증이지 가정 채택이 아님.

---

## 1. 핵심 결론

**`FID_COND_MRKT_DIV_CODE`를 바꾸는 것만으로 통합(KRX+NXT) 시세를 기존 TR에서 받는다. 별도 NXT TR 불요(적어도 메인세션 quote/depth/intraday).**

| 코드 | 의미 | 검증 |
|---|---|---|
| `J` | KRX 단독 | 기존 코드 기본값 |
| `NX` | NXT(넥스트레이드) 단독 | rt_cd=0, 별도 거래량 |
| `UN` | **통합(KRX+NXT)** | rt_cd=0, **거래량 ≈ J+NX 합** |

→ **SCAN-4(KisQuoteOnlyConfig)·SCAN-6(분봉 provider) 리스크 대폭 감소**: 통합시세 = 신규 통합이 아니라 파라미터 플립.

---

## 2. Capability matrix (3 TR × 3 코드, 전부 rt_cd=0)

| TR (tr_id) | J | NX | UN |
|---|---|---|---|
| inquire-price (`FHKST01010100`) | 80키, vol 29.58M, prpr 355000 | 78키, vol 15.57M, prpr 355500 | 78키, **vol 45.22M**, prpr 355000 |
| orderbook (`FHKST01010200`) | bid 354500 / ask 355000 | bid 355000 / ask 355500 | bid 354500 / ask 355000 |
| minute-chart (`FHKST03010200`) | 30봉, 150200, vol 40615 | 30봉, 150200, vol 9162 | 30봉, 150200, vol 94650 |

- **통합 거래량 확인**: inquire-price acml_vol — UN(45.22M) ≈ J(29.58M)+NX(15.57M)=45.15M (콜 간 ~1.5s 시차로 미세 증가분 일치). 통합=KRX+NXT 합산 명확.
- minute-chart: 세 코드 모두 동일 anchor(150200) 30봉, 분당 거래량은 venue별 상이(J 40615 / NX 9162 / UN 94650).
- orderbook: 세 코드 모두 output 71키, bid/ask 정상.

## 3. 응답 구조 호환성 (기존 파서 무변경 작동)

inquire-price 필드 diff (vs J 80키):
- **NX/UN 공통 누락 2필드만**: `ovtm_vi_cls_code`(시간외 VI), `stac_month`(결산월). 추가 필드 없음.
- **스캐너 소비 필드는 UN에 전부 존재** (실측):
  - `wghn_avrg_stck_prc`(VWAP)=355862.43 · `stck_prpr`/`stck_hgpr`/`stck_lwpr` · `acml_vol`
  - stock_status 5필드: `mang_issu_cls_code`=N · `temp_stop_yn`=N · `mrkt_warn_cls_code`=00 · `sltr_yn`=N · `iscd_stat_cls_code`=55
- → **`v3_trader/execution/kis_feed.py`(가격+VWAP)·`v3_discord/scanner/stock_status.py`(거래상태 필터)가 UN에서 필드 변경 없이 작동.** orderbook(71키)·minute(probe-확정 키셋)도 구조 동일.

---

## 4. NXT 애프터마켓 거동 — ✅ 확정 (2026-06-04 15:46 KST 추가 probe)

KRX 마감(15:30) 16분 후·NXT 애프터(15:40–20:00) 6분차 재probe(005930):

| code | prpr | acml_vol | minute(154600) vol |
|---|---|---|---|
| J(KRX) | 351500 | 34,279,034 | 3,158,809 |
| NX(NXT) | 351000 | **16,631,498** (15:02 15.57M→증가) | 67,126 |
| UN | 351000 | **50,911,030** (=J+NX **정확 일치**) | 68,096 |

- **NXT 애프터마켓 데이터가 NX/UN로 라이브 제공됨**: NX acml_vol이 마감 후에도 증가(NXT 계속 체결), 분봉도 생산. UN=J+NX 합이 장후에도 성립. → **NXT_AFTER profile 데이터 소스 = UN/NX inquire-price/minute 확정.**
- `ovtm_vi_cls_code` UN 누락은 시세 가용성과 무관(시간외 시세 정상 제공).

**2차 datapoint(15:52 KST, 15:46 대비) — 애프터마켓 진성 체결 확증:**
| code | 15:46 acml_vol | 15:52 acml_vol | Δ |
|---|---|---|---|
| J(KRX) | 34,279,034 | 34,289,962 | +10,928 (마감후 거의 정지) |
| NX(NXT) | 16,631,498 | 16,755,977 | **+124,479** |
| UN | 50,911,030 | 51,046,075 | +135,051 (≈J+NX, 3회째 합 일치) |
- NX 가격 351000→**352500 이동** + 신규 분봉(155200) 생산 → 일회성 프린트 아님, **NXT 애프터마켓 실시간 가격발견 진행**.
- ⚠️ **J(KRX) 분봉은 마감 후 동결**(154600=155200 동일 vol 3,158,809=마감 단일가 프린트 고정) → **애프터마켓 intraday는 J가 아닌 NX/UN 필수**(SCAN-6/NXT_AFTER provider 행동지침).

### 미검증 잔여
- **NXT 프리마켓(08:00–08:50)**: 메인/애프터만 실측. 익일 장전 probe로 확인(프리 거동은 애프터와 대칭일 가능성 높으나 실측 전 단정 금지, 원칙 A).
- WebSocket 실시간(틱) 필요여부(현 probe는 REST 폴링).

## 4-bis. SCAN-3 by_ticker(today) 완료봉 — ✅ 확정 (15:48 KST)

`get_market_ohlcv_by_ticker('20260604', KOSPI)` [KRX authed] → 948행. 005930 C=351500 = **라이브 J 종가와 MATCH**, vol 34.33M(full-day). 000660/035720 정상 OHLCV.
- → **마감 ~18분 후 pykrx by_ticker(today)는 확정 완료봉 제공. `KrxBarProvider._cutoff()` 오늘 포함 신뢰 가능.** ⚠️ 마감 직후 정산 윈도우 존재 가능 → **CLOSE_REVIEW 스캔은 15:45+ 권장**(15:30 즉시 실행 시 미정산봉 위험).
- **정정(원칙 A 자가적발)**: `get_market_ohlcv_by_ticker`(전종목 1일)는 **KRX MDC 인증 필요**(naver 익명 아님 — 익명 keyless는 `get_market_ohlcv_by_date` 단일종목 시계열만). 실 `KrxBarProvider`는 `authenticate_krx` 선행하므로 버그 없음. 메모리/문서의 "OHLCV는 keyless" 표현은 by_date 한정으로 정밀화 필요.

## 5. 다음 작업 함의

- **SCAN-4**: `KisQuoteOnlyConfig`에 `market_div` 파라미터화. 통합시세 default를 `UN`으로 두면 KRX+NXT 모두 커버. v3_trader 주문경로는 `J` 고정(주문은 KRX, NXT 주문은 별도 검토) — config 분리 시 안전 크리티컬, `/codex-safety`.
- **SCAN-6**: 분봉 provider가 `market_div='UN'`으로 통합 분봉 → INTRADAY_HOT runnable. (기존 `build_minute_chart_params(market_div=...)` 이미 지원.)
- **SCAN-2**: NXT_PRE/NXT_AFTER profile의 데이터 소스 = UN inquire-price/minute (애프터마켓 거동 확인 후 capability advertise).

---

## 6. SCAN-6 discord quote 스택 라이브 검증 ✅ (2026-06-04 19:01 KST, NXT 애프터마켓)

discord.env에 paper KIS 키 주입(trader.paper.env=V2-origin 복사, **계좌 제외**, 0600) 후 `v3_discord/scanner/kis_quote_feed` 라이브 검증:
- `DiscordEnvGuard` **PASS**(KIS_APP_KEY/SECRET 허용·KIS_ACCOUNT_NO 없음=주문/잔고 구조적 불가).
- `build_quote_client` → KisQuoteOnlyConfig(redacted, 비밀없음, quote_only).
- **`fetch_intraday_minute_bars('005930', market_div='UN')` 라이브**: anchor 19:01:14 → stop 13:00, max_pages 8 → **240봉**, 15:02 close 355000(15:02 probe와 일치)→**19:01 close 345500**(NXT 애프터 15:40–20:00 진행 중), **chronological·unique ts 모두 True**.
- → **다중페이지 concat+dedup 라이브 실측 완료**(이전 "13콜 종일 concat 미검증" 플래그 해소) + **UN이 NXT 애프터 분봉까지 통합 제공** 확인. SCAN-6 데이터층 end-to-end 검증.

## 부록: probe 스크립트
`/tmp/kis_nxt_full_probe.py`(throwaway). 재현: `PYTHONPATH=<repo> .venv/bin/python /tmp/kis_nxt_full_probe.py <HHMMSS>`. 영구 보존 필요 시 `tests/` fixture로 승격(원칙 D — 소비자 생길 때).
