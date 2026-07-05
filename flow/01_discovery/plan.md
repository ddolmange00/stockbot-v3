# Stage 01_discovery — engine/discovery

> 발굴 펀넬: universe → filter → quality → scout → classify → orchestration. 시총DF → ClassifiedCandidate[].
> 관통 계약·불변식 = `flow/system_flow_map.md`(SSOT §2 stage 01 = ✅ CLEAN). 이 문서 = stage 세부·구현현황.

## ① 역할·입출력 계약

- **입력**: KRX/KIS provider 원천(시총·OHLCV·상태·breadth·factor·flow) → **출력**: ClassifiedCandidate[](다중라벨).
- **funnel**: gates(hard 필터+cheap scout) → classify(유형 다중라벨) → orchestration(01→05 배선). order-path 아님(scanner-side·trade-inert).

## ② 현구현 파일 매핑 (구 `v3_discord/scanner/*` → 현행)

| 서브패키지 | 구 경로 | 모듈 |
|---|---|---|
| `engine/discovery/gates/` | scanner/gates | data_quality_gate·stock_status·universe_filter·cheap_scout_runner |
| `engine/discovery/classify/` | scanner/pipeline/candidate_type_classifier | candidate_type_classifier(113줄·7 임계 `ClassifierParams`) |
| `engine/discovery/providers/` | scanner/datasources | KIS 8종·KRX 10종·naver_news·dart_client(20 모듈·I/O 배관) |
| `engine/discovery/orchestration/` | scanner/pipeline/{scan_orchestrator,provider_bundle}·live_providers | scan_orchestrator(650줄)·provider_bundle·live_providers |

- ⚠️ scan mode 라우터는 `v3_discord/scan_runner.py:529 current_scan_mode`(미이동·discord 프로세스 진입점).

## ③ 구현 현황 (Stage 2 — 전 서브패키지 완료)

- **gates**: `git mv`(4모듈 R100)·재배선 7 소비처·로직 변경 0. pytest 4323 회귀 0. 4종 전부 증거기반·결함 0.
- **classify**: `git mv`(R97)·재배선 3 소비처. **보완 1건**: INTRADAY_VWAP 분기 `bar.vwap > 0` 가드
  (div-by-zero 차단·유효데이터 동작 불변·회귀 test_zero_vwap_no_crash). pytest 4324(+1).
- **providers**: `git mv datasources→providers`(20+__init__ R100/R98)·재배선 41참조·잔여 `scanner.datasources` 0.
  **데이터무결성 보완 2건**(적출 3 중): #2 krx_breadth per-submarket `if not sub_rows: return None`·#3 sector_rs
  per-market None 가드+회귀test. pytest 4327(+3).
- **orchestration**: `git mv`(3모듈 R100/R98)·재배선(scan_orchestrator 8·provider_bundle 2·live_providers 2). pytest 4327.
- 임계 defaults 전부 동결(prior-first·forward edge 후 재보정, env `SCAN_CLASSIFY_*`로만 조정).
- 검수: 당시 Codex xhigh 적대검수(이후 ⛔중단) — 이동 순수성·순환 0·parser 배치 스캔 clean(적출분 아래 ⑤).

## ④ 잔여 작업·owner 결정 대기

- **#1 krx_bar_provider owner 정책결정**(아래 ⑤와 동일 — universe 실패정책 택1).
- **§5b-C2 reject-side count**(05로 deferred·measure-integrity 슬라이스): reject accepted_count/RANK_QUOTA도
  실제 written set 기준이어야 함. 근본=writer가 accepted_symbols 미노출. → 05_boundary plan ⑤.
- 측정-후 보완(prior-first): scout 0.5/0.5 가중·cap 10x·min_rvol/score 임계 · stock_status 'Y'=block 양성확증 ·
  7 classify 임계 defaults.

## ⑤ 감사 findings 귀속 (2026-07-05)

- **universe 실패정책 owner 대기**(⏳ owner·MIGRATION §5b #1): `krx_bar_provider.get_universe_bars:207`의 floor
  가드(`:226-234`)가 **merged TOTAL만 검사** — KOSDAQ outage 시 KOSPI-only universe로 둔갑해도 KOSPI 종목수가
  floor(`_min_latest_tickers`)를 넘으면 통과 → 조용히 KOSPI-only. 권고=**per-submarket fail-loud**(breadth #2·
  sector_rs #3와 동형). owner 택1(fail-loud vs degraded). "버그 아님" 아니라 owner-accepted risk로 격상됨.
- **공휴일 캘린더 미인식**(S3): `scan_runner.py:529 current_scan_mode`가 `is_kr_continuous_session`(공휴일 미인식·
  time_utils 명시) 의존 → 공휴일 09:00-15:20을 INTRADAY 오판(KIS 분봉 비어 태그 omit·일봉은 직전 완료봉,
  `KR_INTRADAY_<holiday>.json` 생산 가능). 근본수정=거래일 캘린더(코드 `:536-542` 주석에 등록됨).

## ⑥ 불변식·latent coupling

- **불변식**: look-ahead/PIT 규율(완결봉 전용·exact-stale 주말/공휴일-safe)·honest-None(미구현 신호 날조 0)·
  hard 게이트 = 안전+진짜 쓰레기만(전략 신호 soft). 임계 defaults 동결(측정 전 튜닝=과적합·원칙 G).
- **latent coupling**: 위 두 findings 모두 "partial-market 빈응답을 정상 둔갑"의 동일 뿌리(krx_breadth·sector_rs는
  해소·krx_bar만 owner 대기). classify → `v3_discord.scanner.models` 과도기 ref는 models→shared 이동 시 해소.
