# 러너 필수 데이터 준비도 감사 — S04 1.4.0, Shadow 시작 전

작성: af, 2026-10-11 15시경 KST.

- **관측 방식:** 읽기 전용(lake·`data/state`·`C:\stock\deploy`·예약 작업 목록 읽기만, 쓰기 0).
- **요청:** 리드 97. 대표님 Shadow 체크리스트 "자동매매가 필요한 데이터 전부 완벽·깔끔" 항목으로, 33 의 `docs/research/2026-10-11-shadow-readiness.md` 에 들어간다.

판정 어휘:

| 판정 | 뜻 |
|---|---|
| **READY** | 근거 확인 |
| **NOT_READY** | 결손 확인(사유 포함) |
| **NOT_MEASURED** | 아직 잴 수 없음(이유와 측정 명령 포함) |
| **N/A-계약** | 정본이 그 시장에 요구하지 않음 |

러너 capability 판정은 **러너 자신의 판정**(준비도 탐침)만 인정한다. lake 에 데이터가 있다는 것과 패키지 READY 는 다르다([stage1-readiness](2026-10-08-stage1-readiness.md) §3.2).

## 0. 결론

1. **필수 capability 8종의 러너 판정은 아직 잰 적이 없다(NOT_MEASURED).**
   - 판정 도구 `stock-research readiness` 는 설치본에 있다(`C:\stock\bin\stock-research.exe`).
   - 완결성 리포트에 옵트인으로 붙어 있지만 꺼져 있다. 한 번에 약 3.5 GB 를 쓴다.
   - 설치(fd444624)가 끝난 뒤 무거운 작업 슬롯에서 KR·US 각 1회 돌린다(§7 명령).
2. **입력 데이터(lake)는 신선하고 거의 완전하다.**
   - D1: KR 은 10-08, US 는 10-09 세션까지 커밋됐다. 배포 유니버스 중 그 세션에 거래한 종목은 전부 봉이 있다.
   - 이력: 2024-09-02 부터 KR 508·US 528 세션. D1 warmup 252, S04 등급 이력 KR 445·US 501, W1 20 을 모두 채운다.
   - 장중 부팅 시드(lake M1): KR 99.98 %, US 99.14 %. US 결손은 10-02·10-05 이고 10-06 부터는 완전하다.
3. **US 완결성 리포트는 매일 나온다.**
   - 위치: `data/us/learning/data_completeness/US_<date>.json`. 10-05 부터 평일 22:00, 최신은 `US_2026-10-09.json`.
   - 10-08 문서의 "US 보고 부재"는 데스크가 KR 폴더만 읽던 결함이었다. 121e0e2e(10-08 02:43)가 고쳤고, 그 커밋은 설치본 5ac7ef4f 에 들어 있다.
4. **러너가 그 종목을 잘못 판단할 수 있는 곳(fail-open)은 US 다회사 레인이다.** 이음매에 cut 이 없어 러너가 레인을 연속으로 읽는다(§5).
   - **ARIS:** Aris Water(~2025-10-14)와 Aris Mining(2026-02-19~). 최근 252봉 창 자체가 두 회사다.
   - **B:** Barnes(~2025-01-24)와 Barrick(2025-05-09~). 252봉 창은 Barrick 만이지만, 존(D1·W1 key levels)이 더 긴 창이면 Barnes 가격대를 읽을 수 있다.
   - 그 밖의 결손은 전부 fail-closed 다. 그 종목의 신규 진입을 거부한다.
5. **fail-closed 결손 — 신규 진입이 영구히 막히는 KR 종목:**
   - **kr_status 미수집 46종목**(리츠 22·인프라/투자회사 3·KDR 10·외국주 900xxx 11). 유니버스 게이트와 A16 지정 판정이 "불명"이 되어 늘 NOT_READY 다.
     - 원인: 생산자 대상은 KIS 보통주(`ST`)뿐이다(`python/stockbot_io/providers/kr/listing_dates.py:237-246`). 러너 유니버스는 "일봉이 있는 전 종목"이다(STRATEGY §2).
     - 정본 §2 와 legacy `krx_universe.py` 는 증권 종류로 거르지 않는다.
   - **acc_inputs 스냅샷 미포함 거래 종목 16.** 공시 게이트가 "불명"이다.
     - 16 = 신규 상장 13(어차피 warmup 미달) + 펀드 3(맥쿼리인프라·맵스리얼티·KB발해인프라, 위 46 에도 들어 있음).
     - 그래서 이 결손만으로 추가로 막히는 종목은 **지금 0** 이다.
6. **Shadow 전용 입력 3작업(kr_status_hot·disclosures_kr·disclosures_us)은 한 번도 돈 적이 없다.**
   - 설계상 deploy 단계 m 이 Shadow 때 켠다. 실행 이력·lake 산출물이 없다.
   - Shadow 전에 dry-run 1회를 권장한다. 키가 필요하므로 97 의 1회성 예약 작업으로 돌린다(§7).
7. **LIVE-12 와 F2 A 는 지금 설치 중인 fd444624 에 들어간다.**
   - LIVE-12 전 단계: 2/4 389188b9, 3a 5045792b, 3b 5c9baf3b, 4/4 2a5cb75d, 테스트 36d10f41.
   - F2 A: fd444624 자체.
   - 설치본 5ac7ef4f 에는 둘 다 없다. runtime 세대 21(lot 행동) 이관은 러너 첫 부팅 때 한다.

## 1. 대상 패키지와 배포 상태

- **감사 대상:** `S04_SWING_BREAKOUT@1.4.0` (`strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml`).
  - deploy 단계 o [Shadow] 가 활성화하고 ACC_HIDDEN_GEM 을 RETIRED 로 바꾼다(`scripts/ops/deploy/deploy-20261006.ps1:47`, `:1655`).
- **현재 운영 레지스트리:** `runtime.sqlite` 세대 10, 러너는 10-04 22:41 뒤 미기동.
  - 등록 상태는 `S04_SWING_BREAKOUT@1.0.0=ACTIVE`·`ACC_HIDDEN_GEM@1.0.0=ACTIVE` 다(두 완결성 리포트의 `package.runtime_active`).
  - 탐침은 새 상태 폴더에 1.4.0 을 등록·활성해 판정하므로 이 차이와 무관하다(`rust/stock-host/src/readiness_probe.rs:1-17`).
- **필수 8:** OHLCV.D1(warmup 252)·H1·W1(20)·M15·M30·STRUCTURE.ZONES·SESSION.ACTIVITY·STRUCTURE.BREAKOUT. 결손 시 HOLD_NEW_ENTRY.
- **선택 2:** SECTOR_RS.MAP(200)·HIDDEN_GEM.GRADE. 결손 시 DEGRADE_GRADE.

## 2. Capability Manifest — 시장별 판정

| capability | 배포 결합(`C:\stock\deploy\shadow_config.json`) | KR 입력 | US 입력 | 러너 판정 KR / US |
|---|---|---|---|---|
| OHLCV.D1 | lake D1 (`LAKE_D1`, `daily_history.from` 2024-09-02) | 10-08 봉까지(gen 10, 10-09 08:15 커밋). 10-08 거래 2,654종목 전부. 리포트 99.78 % | 10-09 봉까지(gen 212, 10-10 20:38 커밋). 봉마다 revision 2~3개 — 예: AAPL 10-08 = r0 10-09 07:00 · r1 07:15 · r2 20:20 KST (`Ingest D1 US`·`atlas`·`final` 작업). 2,545종목. 리포트 99.99 % (TCBI 10-08 1건 → 지금은 채워짐) | NOT_MEASURED / NOT_MEASURED |
| OHLCV.W1 | D1 집계(`weekly_from_daily`) | 약 105주 | 약 105주 | NOT_MEASURED / NOT_MEASURED |
| OHLCV.H1·M15·M30 | 장중 = 테이프 롤업(KR M1 = `kr-m1` KIS_REST; US S1 = `us-s1` KIS_WS — `bar_lanes.source` 에 US 가 없으면 S1, `rust/stock-host/src/shadow_config.rs:586-590`). 부팅 시드 = lake M1 | 시드 10-08 2,654종목(gen 55). 리포트 99.98 % | 시드 10-09 2,545종목(gen 14). 리포트 99.14 % (10-02 36·10-05 71 결손) | NOT_MEASURED / NOT_MEASURED |
| STRUCTURE.ZONES·BREAKOUT | 러너 파생(`runner.derivations.facts`) | D1·W1·H1 에서 | 같음 | NOT_MEASURED / NOT_MEASURED |
| SESSION.ACTIVITY | 러너 파생(라이브 테이프 + lake M1 정규장 합계) | 개장 전 부팅 판정 = `live_tape_only`(설계) | 같음 | NOT_MEASURED. 첫 체결 뒤에만 READY |
| SECTOR_RS.MAP (선택) | **배포가 결합하지 않음**(`derivations.facts` 밖, 리포트 `absent_producer`) | — | — | NOT_READY(선택, 배포). 늘 DEGRADE_GRADE. 결합 여부 = 97/대표님 |
| HIDDEN_GEM.GRADE (선택) | 러너 파생(acc_inputs) | 스냅샷 10-08, 2,751종목 | 스냅샷 10-09, 2,549종목 | NOT_MEASURED / NOT_MEASURED |

라이브 원천은 러너가 기동해야 생긴다. Shadow 첫 세션에 확인할 항목이다.

- **라이브 테이프**(리포트 `deploy.live_tape`): KR `bars_rest` M1 0/5 세션 — 러너가 이끄는 수집기만 쌓는다. US S1 4/5 세션.
- **호가**(`deploy.quotes`): KR 3/5, US 4/5 세션.

## 3. 완결성 리포트

| 시장 | 파일·주기 | 최신 | 창 | 축 |
|---|---|---|---|---|
| KR | `data/learning/data_completeness/KR_<KST date>.json`, 평일 16:50 (`STOCK Data completeness KR`) | `KR_2026-10-09.json` | 09-30~10-07 | 38: OK 12 · GAP 21 · NOT_MEASURED 5 |
| US | `data/us/learning/data_completeness/US_<date>.json`, 평일 22:00 (`STOCK Data completeness US`) | `US_2026-10-09.json` | 10-02~10-08 | 36: OK 9 · GAP 22 · NOT_MEASURED 5 |

두 리포트에 공통인 GAP 은 데이터 원천 실패가 아니라 다음 넷이다.

- `package_readiness = not_measured` — 탐침 옵트인이 꺼져 있다.
- `runtime.*` 12축 `absent_imprint` — 러너가 10-04 뒤로 돌지 않았다.
- `deploy.quotes`·`deploy.live_tape` — 러너 미기동.
- `pkg.SECTOR_RS.MAP` — 배포가 결합하지 않았다.

관측 전용(가중 0) 생산자 결손도 있다: KR `scan.kr_symbol_estimates` 2/5, US `scan.us_symbol_rankings` 4/5·`scan.us_cot`. 다음 리포트는 KR 10-12 16:50, US 10-12 22:00 이다.

## 4. 러너 일봉 백필 범위·신선도

| 항목 | 관측 | 판정 |
|---|---|---|
| 범위 | `daily_history.from` 2024-09-02 (KR·US). lake D1 실측(005930·SPY): KR 508세션(2024-09-02~10-08), US 528세션(2024-09-03~10-09). 요구: D1 warmup 252, W1 20(일봉 집계), S04 등급 이력 KR 445·US 501(`rust/stock-host/src/composition/derive_grade.rs:197`, `runner.rs:9192`) | READY(구조) |
| 신선도 | KR D1 2026-10 gen 10(10-09 08:15) · US D1 2026-10 gen 212(10-10 20:38) · M1 KR 10-08 gen 55 · US 10-09 gen 14. 최근 완료 세션 = KR 10-08(10-09 한글날), US 10-09 | READY |
| KR D1 생산자 | `STOCK Ingest D1 KR morning` 하나뿐이다(08:15, 재시도 09:20). 세션 S 의 봉이 S+1 08:15 에 커밋되어 09:00 개장 전에 들어온다. 08:15 가 실패하면 09:20 재시도는 개장 뒤라 그날 발견이 늦어진다(fail-closed). 2026-10 세대의 18:30 커밋은 10-06 이 마지막이고, 완결성 리포트가 적는 `STOCK Ingest D1 KR evening` 은 예약 목록에 없다(리포트의 작업 이름이 낡음) | READY(감시) |
| US M1 시드 생산자 | `STOCK Ingest M1 US` 10-10 10:20 결과 0x4 = exit 4. 9종목 left(ANDG·BKU·COF·DK·EGP·EVRG·FTV·LEN·SPXC). 같은 날 18:09~18:42 KST 보정 실행이 exit 0·left 0 으로 채웠다 → 10-09 시드 2,545종목 전부(`data/state/logs/backfill_minute/US-2026-10-09.log`, `US-2026-10-10.log`) | READY(감시) |
| 종목별 결손 | 신규 상장(`insufficient_warmup`/`not_yet_listed`)·거래정지(`halted`)·가격 기준 cut(§5)은 탐침 판정 몫 | NOT_MEASURED |

D1 쪽 잡음 두 가지:

- **상장폐지 종목:** KR 배포 유니버스 2,854 중 119 는 이미 상장폐지다(리포트 structural `delisted` 119). 판정 대상이 아니라 잡음이다.
- **반복 D1 결손 코드**(리포트 5세션): 084180·348950·900100·900120·004920·051980·084680·001770·007110·196490. 원인은 확인하지 않았다.

## 5. 가격 이음매·이관 기준이 러너 판단에 들어가는 길

### 경로

- 러너의 일봉 레인은 가격 기준 뷰에서 **마지막 cut 뒤의 봉**만 읽는다(`rust/stock-host/src/composition/derive.rs:1817` `DailyLane::of`). 뷰를 못 만들면 전부 cut 이다.
- **cut 이 있으면:** 그 종목은 warmup 미달로 걸러진다(fail-closed).
- **달력 공백은 cut 이 아니다.** US 의 설명 안 된 이음매도 cut 하지 않고 pending 으로 둔다(대표님 2026-10-10). 그래서 D1 사실(존·돌파)은 이음매를 가로질러 읽는다(`derive.rs:95-101`, fail-open 위험).
- **등급은 연속 구간(last segment)만 읽는다**(`derive_grade.rs:790`).

### US 이관(migrated) 전용 세션

배포 유니버스 2,549, 러너 창 2024-09-02~ 기준이다. raw KIS 행 없이 이관 행만 있는 세션을 셌다.

- **러너 창 전체:** 231 레인, 78,951 세션(yfinance 131 레인 29,209 · `kis_us_daily_history` 110 레인 49,742).
- **최근 252 세션 안:** 177 레인, 30,758 세션.
- **품질:** yfinance 행은 lake 에서 DEGRADED 다. F2 A(fd444624, 설치 중)가 "거래대금 부재만의 DEGRADED"를 가격·거래량에 대해 HEALTHY 로 읽는다(실측 132 중 130).

### 진행 중인 수정이 러너에 주는 영향

| 수정 | 러너 영향 | 상태 |
|---|---|---|
| B (수신 배치별 기준) | 창 안 8,993 행이 두 수신 배치 사이의 배당을 잘못 되돌림(오차 중앙 0.51 %, p90 1.21 %, 최대 3.03 %) | 승인. worktree 에 있음, 설치 뒤 첫 cargo 슬롯 |
| C0/C (깨진 yfinance 61종목 raw 재수집) | 61 중 배포 유니버스는 ABTC 하나. 깨진 행 3개는 2019 지만, `--replace-migrated` 는 첫 원가 봉 앞 이관 세션을 모두 바꾸고 ABTC 는 러너 창 안에도 이관 행이 있다 → 러너 입력이 바뀐다(정정 10-11 밤). 그래서 원가 단계에서 ABTC 를 뺀다. 실행 단계 = [us-yf-extreme-rows §4-4](2026-10-11-us-yf-extreme-rows.md) | C0 1e454250 커밋. 설치 뒤 실행 |
| F2 잔여 (이관 구간별 실측 반영 기준 — 배당 포함. JBIO 처럼 Yahoo 가 빠뜨린 배당이 있으면 undo 가 오히려 이음매를 만든다) | 위 177 레인 | B·C0 다음 |

### 다회사 레인(분리 판정 = 5a 레인 조사)

배포 유니버스 안:

| 티커 | 이음매 | 러너 영향 |
|---|---|---|
| **ARIS** | Aris Water 2025-10-14 23.69 → Aris Mining 2026-02-19 19.84 (128일 공백, 비율 0.837) | 연속 442봉으로 읽혀 252 창이 두 회사 → **판단 오류 위험** |
| **B** | Barnes 2025-01-24 47.48 → Barrick 2025-05-09 19.46 (105일 공백, 비율 0.41) | 252 창은 Barrick 만. 존이 긴 D1·W1 창이면 Barnes 가격대를 읽을 수 있음. 등급은 연속 구간만 |
| JBIO | 2025-04-28 yfinance 91.40 → 04-29 KIS 10.14 (합병 + 특별배당 84) | 252 창 밖. 등급의 연속 구간 안 |
| OBX | 2026-07-28 첫 봉, 51봉 | warmup 미달(fail-closed) |

SPWR·STRR·TRON·RMSG·YDES·QNME·CYCN·INHD 는 배포 유니버스 밖이다.

**권고:** 레인이 분리될 때까지 ARIS·B 를 배포 유니버스에서 빼거나, 이음매에 사건 행을 둔다(97/대표님 결정). 두 종목의 실제 판정은 탐침 결과에서 확인한다.

**결정(리드 97, 같은 날):** 5a 의 `IDENTITY_CHANGE` 판정으로 9 레인을 새 회사 첫 세션 앞에서 자른다([reader_cut.md](2026-10-11-us-lane-identity/reader_cut.md)). 결과: ARIS = warmup 미달 fail-closed, B = Barrick 357봉. 구현 af, B·C0 다음.

## 6. runner_inputs 생산 상태

| 입력(소비자) | 생산자·최신 산출 | 판정 |
|---|---|---|
| KR 공시 게이트 A11 = acc_inputs 스냅샷 `disclosures` (`composition/disclosure.rs`) | `STOCK ACC inputs KR` 평일 19:30. 최신 `data/state/acc_inputs/KR/2026-10-08.1791542206328344200.acc_inputs.v1.json`(10-09 19:36). 2,751종목 PRESENT/HEALTHY, 창 2026-06-30~10-09(A11 90일 이상), `dart_list` OK | READY. 단 10-08 거래 유니버스 종목 16 미포함 → 그 종목은 공시 게이트 불명(§0-5) |
| KR 300초 폴 `dart_list_poll` (`runner_inputs.rs` → 같은 세션 차단·청산) | `STOCK Data runner_inputs disclosures_kr` Disabled, 실행 이력 없음(0x41303). lake `events/market=KR/source=dart_list_poll` 없음. 단계 m 이 Shadow 때 켬(`deploy-20261006.ps1:65`, `:284`) | Shadow 때 켜짐, 첫 실행 미검증. 폴은 보조 입력이다 — 침묵은 아무것도 증명하지 않고 "clear"는 스냅샷이 정한다(`disclosure.rs:18-34`) |
| US 공시 | 정본에 US RISK_ONLY 공시 원천이 없다(`disclosure.rs:35-41`). 스냅샷 `disclosures` = UNSUPPORTED. `disclosures_us`(SEC 폴 → `sec_edgar`)는 러너가 읽지 않음 — `rust/stock-host/src`·`rust/stock-strategy/src` 에 `sec_edgar` 0건(데스크·리서치 게이트용) | N/A-계약 |
| kr_status (A16·KR 유니버스 게이트) | `STOCK Data symbol_features kr_status` 평일 07:40. 최신 10-09 07:42~47, 2,719종목 × 5필드 | READY. 러너는 그날 관측만 쓴다(`fresh_from = today`, `runner.rs:5716`) → 매 거래일 07:40 실행이 KR 신규 진입 전체의 단일 의존(다음 10-12 07:40). 거래 종목 46 미수집(§0-5) |
| kr_status_hot (장중 지정·정지 변화, 보유·대기 종목) | Disabled, 실행 이력 없음. 단계 m 이 켬. 입력 `C:\stock\state\hot_demand.v1.json` 은 10-04 22:41 것(마지막 러너, 145항목: KR 137·US 8, S04 1.0.0 시절) — 러너가 기동하면 다시 씀 | Shadow 때 켜짐, 첫 실행 미검증 |
| 스크리너 태그 `scrin_fund/flow/short/select`·`scan_setup` (관측 전용, 가중 0) | `data/lake/features`: KR 매일 08:15·09:20(최신 10-11 09:20, scrin_fund 2,638·scrin_flow 2,751종목), US 20:45·20:50(최신 10-10) | READY |
| `macro_releases` (§9 매크로 창) | `events/market=GLOBAL/source=macro_releases` gen 8, 10-11 07:15. 최대 나이 8일(`rust/stock-data/src/macro_window.rs:49`) | READY |
| acc_inputs US (HIDDEN_GEM.GRADE 등) | 스냅샷 2026-10-09(10-10 20:00), 2,549종목. 작업 결과 0x8007042B 는 스냅샷 기록·lake 커밋(rows 7,653) **뒤** 프로세스 종료 이상(`data/state/logs/ingest_acc_inputs/2026-10-10.log`) | READY(감시) |

### kr_status 미수집 46종목

10-08 거래, 심볼 마스터로 판정한 결과다. 범주:

| 범주 | 수 | 해당 종목 |
|---|---|---|
| 부동산투자회사 | 22 | 0030R0·088260·145270·293940·330590·334890·338100·350520·357120·357250·357430·365550·377190·395400·396690·400760·404990·417310·432320·448730·451800·481850 |
| 사회간접자본투융자회사 | 2 | 088980·415640 |
| 투자회사 | 1 | 094800 |
| 주식예탁증권 | 10 | 950130~950260 |
| 외국주 | 11 | 900070·900110·900120·900140·900250~900340 |

- **원인:** `symbol_features` kr_status 의 대상은 `kis_sector_master.json` 중 KRX 보드 보통주(`ST`)뿐이다(`universe_symbols`, `python/stockbot_io/providers/kr/listing_dates.py:237-246`).
- **정본과의 대조:** 정본 §2 KR 유니버스는 "일봉이 있는 전 종목 + 시총·유동성·HARD 지정 게이트"이고 증권 종류로 거르지 않는다. legacy `stockbot/markets/kr/sources/krx_universe.py` `passes_kr_universe` 도 시총·거래대금·가격 임계값뿐이다.
- 그러니 이것은 전략 선택이 아니라, 생산자 대상 규칙과 러너 유니버스 규칙이 어긋난 것이다.
- **정리하려면 둘 중 하나:**
  - kr_status 대상을 러너 유니버스로 넓힌다. 이 종류들이 KIS 상태 API 로 조회되는지는 미확인이다.
  - 유니버스(또는 §2 게이트)에서 이 종류를 규칙으로 뺀다. 데이터 부재로 빠지는 지금 상태를 명시 규칙으로 바꾸는 것이고, 결정 사항이다.

## 7. 측정 안 됨 — 실행할 명령

### 준비도 탐침 (KR·US 각 1회)

조건: 설치 끝 뒤, 무거운 작업 슬롯, 차례로 1개씩. 각 약 3.5 GB, 상한 30분.

- **누가 돌리나:** 97 의 1회성 예약 작업(또는 97 실행)이다. `run_data_completeness.py` 는 저장소 루트 `.env` 가 있으면 읽는데(`_settings`), `.env` 가 있다. af 세션은 보안 훅 규칙상 env 파일을 읽는 실행을 하지 않는다.
- **순서:** 탐침은 cargo 가 아니지만 메모리 약 3.5 GB 로 B·C0 빌드와 겹친다 — B 앞인지 C0 뒤인지 97 이 정한다.

```
cd C:\Users\ddolm\orca\stockbot-v3
C:\stock\venv-desk\Scripts\python.exe scripts\run_data_completeness.py --market KR --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json --readiness-bin C:\stock\bin\stock-research.exe --readiness-scratch C:\t\af-ready --out-dir C:\t\af-ready\out
C:\stock\venv-desk\Scripts\python.exe scripts\run_data_completeness.py --market US --runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json --readiness-bin C:\stock\bin\stock-research.exe --readiness-scratch C:\t\af-ready --out-dir C:\t\af-ready\out
```

- **탐침 시각:** 최근 완료 세션의 정규장 개장 5분 전 부팅 판정. KR 은 10-08 08:55 KST, US 는 10-09 09:25 ET.
- **읽기·쓰기:** lake·설정은 읽기만 한다. 쓰기는 `--readiness-scratch` 아래(끝나면 지움)와 `--out-dir` 뿐이다. 운영 `data/learning`·`C:\stock` 에는 쓰지 않는다.
- **주의:**
  - SESSION.ACTIVITY 는 개장 전이라 `live_tape_only` 다(설계).
  - US D1 월은 매일 아침 다시 쓰인다. 탐침은 그 시각의 세대를 읽고, 지워진 세대는 not measured 로 보고한다. 현재 2026-10 세대는 212개 모두 디스크에 있다.
- **결과 반영:** §2 판정과, §5 의 ARIS·B 개별 판정을 이 문서에 채운다.

### Shadow 전용 입력 dry-run

키가 필요하다. 97 의 1회성 예약 작업으로 돌린다(값은 출력되지 않음).

```
scripts\ops\data_jobs\runner_inputs.py --phase disclosures_kr --hot-demand C:\stock\state\hot_demand.v1.json --dry-run
scripts\ops\data_jobs\runner_inputs.py --phase disclosures_us --hot-demand C:\stock\state\hot_demand.v1.json --dry-run
scripts\ops\data_jobs\symbol_features.py --phase kr_status_hot --hot-demand C:\stock\state\hot_demand.v1.json --dry-run
```

hot_demand 가 10-04 것이라 "stale hot demand — following the last set" 으로 돈다. 대상 수가 아니라 호출·정규화·행 형식이 정상인지 보는 시험이다.

## 8. 공백 목록 (기록만 — 리드 2026-10-11)

| 공백 | 영향 | 상태 |
|---|---|---|
| `SECTOR_RS.MAP` route 없음 — derive_grade 가 S04 등급 안에서만 업종 RS 지도를 만들고 capability 상태로 게시하지 않는다(`stock-strategy/src/registry/capability.rs:334` "not routed", 호스트 파생 목록 밖) | 매매 영향 0: 선택 capability 는 막지 않고, `DEGRADE_GRADE` 적용 코드가 없다. 결정 표지·완결성 리포트에 "선택 결손" 으로만 보인다 | 기록만, 지금 구현 안 함 |
| KR 펀드 3종목(088980 맥쿼리인프라·094800 맵스리얼티·415640 KB발해인프라) acc_inputs 스냅샷 미포함 → 공시 게이트(A11) 불명 | kr_status 를 넓혀도(후속 ②) 이 셋은 A11 에서 계속 신규 진입 불가(fail-closed) | 별도 항목 — acc_inputs KR 대상 확장 필요 |

설계·결정: [후속 설계안](2026-10-11-readiness-followups-design.md).

## 9. 확인한 범위와 못 한 것

**확인했다:**

- 배포 설정·패키지 선언
- 두 완결성 리포트(10-09)
- lake D1·M1 최신 세대와 세션별 유니버스 커버리지
- 러너 창 안 이관 행
- acc_inputs 스냅샷 입력별 상태
- features lake 세트별 최신 실행
- kr_status 커버리지(심볼 마스터 판정)
- 예약 작업 상태·최근 결과
- 관련 코드 경로(인용한 파일:줄)

**못 했다:**

- 러너 capability 판정 — 탐침, §7.
- 키 존재 여부 — 비밀 경계, 읽지 않음.
- 라이브 테이프·호가 — 러너 기동 뒤에만 생긴다.
- kr_status 46종목이 KIS 상태 API 로 조회되는지.
- KR 반복 D1 결손 10코드의 원인.

**trial 라벨:**

- shadow_config `runner.trial.corporate_action_revision = "lake-d1:as-committed-2026-09-26"` 은 trial 기록의 출처 라벨이다. 비어 있으면 거부되고 trial spec 과 대조될 뿐, 원장을 그 시점으로 고정하지 않는다(`runner.rs:2579-2591`, `:8786`). 러너는 현재 원장을 읽는다.
- 10-10~11 팩트체크·Tiingo 원장 커밋 뒤에도 라벨이 09-26 이라, trial 기록이 실제로 읽은 원장보다 옛 라벨을 단다. deploy.toml 갱신 여부는 97 이 정한다.
