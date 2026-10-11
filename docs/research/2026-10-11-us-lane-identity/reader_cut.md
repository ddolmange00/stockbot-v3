# 레인 신원 리더 컷(안 B) — 설계안 (2026-10-11, 5a → 97 검토)

97 요청 순서대로 정리했다.
- ARIS·B 를 먼저 다룬다: 경계 날짜, 1차 근거, 컷에 필요한 기록 형태.
- 이어서 어느 모듈이 어떤 기록으로 자르는지 적는다.
- '거래량 0 반복 봉' 규칙은 따로 다루고, 적용 전에 대상 구간 목록부터 보인다.

구현 = af(97 결정 2026-10-11 — view.rs 를 B 가 만지는 중이라 한 사람, 순서 B → C0 → IDENTITY_CHANGE), 5a = 판정 행 공급·dry-run 검토. 판정 9행 `--apply` 는 새 종류가 든 릴리스(바이너리 + 휠) 설치 뒤, dry-run 도 그 휠로. 이 문서는 설계와 대상 목록뿐이고 코드·lake 는 바꾸지 않았다.

## 1. ARIS·B

| 레인 | 지금 id(뷰가 레인을 읽는 id) | 자르는 세션 | 1차 근거(5a 가 직접 다시 열람) | 잘려 나가는 봉 | 컷 뒤 |
|---|---|---|---|---|---|
| **B** | US-000000592 Barrick | **2025-05-09** | Barrick 6-K EX-99.1(2025-05-06): GOLD → B, "effective at the start of trading on May 9, 2025" | yfinance 2016-09-06..2024-08-28(Barrick 이력) · KIS 2024-08-29..2025-01-24 Barnes 실체결 40.75–47.48 · 2025-01-27..02-28 Barnes 종가 반복 24봉(거래량 0) | 357봉 — 252 충족. 존·돌파가 Barnes 가격대를 더는 읽지 않는다 |
| **ARIS** | US-000000422 Aris Mining | **2026-02-19** | Aris Mining 6-K EX-99.1(2026-02-19): "began trading today on the NYSE … under the symbol ARIS following its uplisting from the NYSE American" | yfinance 2016-09..2024-08-28(Aris Mining TSX·ARMN 이력, 2026-02-19 와 이어지지 않음) · KIS 2024-08-29..2025-10-14 Aris Water 실체결 · 2025-10-15..11-14 반복 23봉 | 162봉 — warmup 미달이라 기존 fail-closed 로 빠진다(약 2027-02 까지) |

- 앞 보유자의 끝은 lake 로도 맞춰 봤다.
  - Barnes 마지막 실거래 = 2025-01-24(거래량 348만). 2025-01-27 개장 전 상장폐지(8-K 3.01)와 맞는다.
  - Aris Water 마지막 실거래 = 2025-10-14(거래량 1,065만). 2025-10-15 Western Midstream 합병 종결(8-K 2.01·3.01)과 맞는다.
- 심볼 마스터는 두 경계를 이미 날짜까지 정확히 갖고 있다. Barrick 의 B 창은 2025-05-09 부터, Aris Mining 의 ARIS 창은 2026-02-19 부터다(massive-reference 티커 변경 사건). 판정 행의 티커 판독이 세션 날짜(SESSION) 그대로 맞는다.
- 기록 형태: 아래 §2 의 `IDENTITY_CHANGE` 판정 행이다. 두 행이 `identity_verdicts.csv` 에 들어 있다.
- **이어 붙이기(선택, 마스터 쓰기 없음)**: 마스터에는 같은 id 의 다른 별칭 창이 이미 있다(Barrick GOLD 창 ~2025-05-09, Gold.com AMRK 창 ~2025-12-02).
  - 리더가 id 기준으로 두 레인을 이으면 B·GOLD 는 컷 뒤에도 긴 이력을 유지한다.
  - ARIS 는 ARMN 레인에 봉이 0 이라 수집이 먼저다.

## 2. 기록 형태 — `lane_verdicts.csv` → lake

- **데이터셋**: 기존 `break_verdicts.v1` 에 새 판정 `IDENTITY_CHANGE` 를 더한다.
  - 뜻: "이 세션 앞의 이 티커 레인 봉은 이 증권의 가격 계열이 아니다." 다른 회사의 체결이거나, 재편으로 소각된 옛 주식이라는 뜻이다.
  - 출처는 `fact_check` 이고, 시각 셋(checked·available·ingested)·revision·supersedes 규칙은 그대로다.
- **행**:
  - `ticker` = 레인.
  - `session_date` = 새 증권의 그 레인 첫 세션.
  - `instrument_id` = 그 세션에서 레인을 이어받은 증권. 레인의 지금 id 와 같다.
  - `evidence_*`·`confidence`·`checked_at` = 판정 원장의 값.
- **레인마다 최신 경계 하나면 된다.** 뷰는 레인을 마지막 봉 시점의 id 로 읽는다. 그래서 그 전 보유자의 판정은 지금도 나중에도 어느 뷰에도 닿지 않는다(판정의 available_at 은 오늘이다).
- **대상 9 레인**(`identity_verdicts.csv`): 경계 앞에 다른 증권의 봉이 실제로 있는 레인만이다.

  | 레인 | 세션 | 잘리는 봉 | 러너 유니버스 |
  |---|---|---|---|
  | AA | 2016-11-01 | yfinance 46봉 = 분사 전 Alcoa Inc. | O |
  | AKTS | 2026-01-09 | Akoustis KIS 97봉 | O |
  | ARIS | 2026-02-19 | 위 표 | O |
  | B | 2025-05-09 | 위 표 | O |
  | GOLD | 2025-12-02 | Barrick KIS 193봉 | O |
  | WOLF | 2025-09-29 | 파산으로 소각된 옛 주식 KIS 270봉 | O |
  | OBX | 2026-08-04 | Galera 셸 6봉 | O |
  | RNA | 2026-02-27 | Avidity KIS 374봉 | X |
  | SHOT | 2026-07-17 | Safety Shot KIS 300봉 | X |

  - OBX·RNA·SHOT 은 2026-10-10 팩트체크가 `OTHER_ACTION`(표지만, 컷 없음)으로 기록한 티커 재사용이다. 같은 세션·같은 id 의 다음 revision 으로 대신한다.
  - 마스터 창 대조: 9 행 모두 세션 날짜(AA·ARIS·B·GOLD) 또는 확인 시각(나머지 — 새 창이 월 단위로 늦게 열림)에서 `expected_instrument_id` 로 판독된다. 두 시각이 엇갈리는 행은 없다.
- **자를 것이 없는 54 레인**: REUSE 60 + 연속성 없는 REORG 5 를 레인별 최신 경계로 줄이면 60 레인이다. 이 중 위 9 에 든 6(AA·AKTS·ARIS·B·GOLD·WOLF)을 뺀 나머지다.
  - **경계 앞에 봉이 없다 9**: AI·AMLX·FLY·HAWK·MNR·TW 는 상장일부터, HTZ·NE·VAL 은 새 주식부터 레인이 시작한다.
  - **경계 앞 봉이 오늘 회사의 과거이고 경계 전날까지 이어진다 15**: AYA·BBT·BNY·CALY·CCC·CNR·DOO·ECHO·FWDI·JOYY·P·SGI·TE·VELO·VISN. yfinance 이관분이 새 티커의 첫 KIS 봉 전날까지 이어진다.
  - **경계 앞이 같은 증권의 when-issued·정규거래 전 몇 봉이다 7**: BAM·BHVN·CR·LAC·MSGE·NATL·Q. 신원 문제가 아니라 기존 MFP `DATA_ERROR` 관행으로 다룰 일이다.
  - **더 이른 경계(2024-07 이전)에서 경계 앞 봉이 오늘 회사의 이력이다 23**: DOC=Healthpeak, COHR=II-VI, COR=AmerisourceBergen, META=FB, TEN=Tsakos 등. ERO·SERV·TLN 은 같은 회사의 장외 기간이다. 판정 메모에 레인별로 적혀 있다.

## 3. 읽는 쪽 — 어느 모듈이 자르나

| 모듈 | 바꾸는 것 |
|---|---|
| `stock_domain::canonical::break_verdicts` | `BREAK_VERDICT_KINDS` += `IDENTITY_CHANGE`. 모듈 문서 "What a verdict is" 에 뜻을 적고, `OTHER_ACTION` 설명의 "다른 증권의 상장" 문구는 이 판정으로 옮긴다. 열은 그대로다 |
| `stock_data::adjust::verdict` | `BreakVerdictKind::IdentityChange` |
| `stock_data::adjust::view` "Remaining breaks" | 다른 판정은 종가 비율 이탈에서만 찾는다. `IDENTITY_CHANGE` 는 **비율과 무관하게** 그 세션 앞에서 자르고(`CutReason::VerifiedIdentityChange { verdict_id }` = `VERIFIED_IDENTITY_CHANGE`, `VERIFIED_DATA_ERROR` 와 짝 — af 와 2026-10-11 합의), 봉 정정으로 낫지 않는다. ARIS 2026-02-19 는 ×0.84 라 이탈이 아니다 |
| `stock_analysis::price_basis` | 판정은 지금처럼 레인의 id 로 모은다. 다만 `IDENTITY_CHANGE` 는 **판정의 `ticker` = 레인 티커**일 때만 넘긴다. 같은 id 가 옛 별칭으로 쓴 다른 레인을 자르지 않게 하려는 것이다(예: Barrick 의 GOLD 시절) |
| `stockbot_io.jobs.commit_break_verdicts` | `VERDICTS` 상수 + 테스트 |
| 데스크 | 차트 큰 변동 표지 이름 `VERIFIED_IDENTITY_CHANGE` = '회사 교체'(chart.ts `BREAK_LABEL`, 5a 정합 worktree) |

- 그 밖은 손대지 않는다. 같은 cut 을 러너 일봉(`DailyLane::of` — 마지막 cut 뒤만), 등급(`segments`, 마지막 구간), 차트(`overlay_from`)가 그대로 읽는다.
- **시점(PIT)**: available_at = 확인 시각이다. 확인 전 시각을 재생하면 지금처럼 이어 읽는다.
- **테스트**(stock-data 골든에 추가):
  - B: 이탈 ×0.41 + 판정 → 컷.
  - ARIS: 이탈 아님 + 판정 → 컷.
  - 확인 전 시각 재생 → 컷 없음.
  - ticker 가 다른 판정 → 무시.
- **재발 방지(후속)**: 레인의 지금 id 의 창이 레인의 KIS 봉보다 늦게 열리는데 그 id 의 `IDENTITY_CHANGE` 가 없으면 `IDENTITY_PENDING` 표지를 붙인다.
  - 자르지는 않는다 — `PendingVerification` 과 같은 취급이다.
  - 표지는 데스크에 보이고, 확인되면 판정 행을 추가한다.
  - 마스터 창이 월 단위라 표지가 될 뿐 컷 근거가 되지 않는다. 870 러너 레인은 부트스트랩 창만 있다.
- **lake 쓰기**: fact_check 판정 9행이다. 기존 `commit_break_verdicts` 경로로 dry-run 을 먼저 돌리고 리드 판단으로 `--apply` 한다. 코드가 들어간 뒤에 한다(지금의 job 은 `IDENTITY_CHANGE` 를 거부한다).

## 4. 별도 항목 — '거래량 0 + 직전 종가 반복' 규칙 후보: 적용 전 목록

전 US D1(2026-10-11 CURRENT, 최신 revision) 1회 스캔 결과다(`stale_runs.py` — 전량 읽기라 다음부터는 슬롯에서만).

| 무엇 | 수 |
|---|---:|
| 거래량 0 봉 | 219,013 |
| 그중 직전 종가와 같은 값 | 176,609 |
| 연속 구간 | 79,571(1봉 49,102 · 2봉 14,457 · 3봉 이상 16,012) |
| 3봉 이상 구간의 출처 | yfinance 15,187 · Tiingo 139 · KIS 686 |

- **yfinance·Tiingo 구간은 실제 세션이다.** 얇은 종목의 무거래일로, 대부분 $10 근처 SPAC 신탁가 종목이다(FRNM·BRUN·NUAI·PBAM·XXI — 러너 유니버스에도 있음).
- **KIS 686 구간**(`stale_runs_kis.csv`, 구간마다 앞 실거래 봉·뒤 봉·공백 일수·비율):
  - **꼬리 42(규칙 후보의 대상)**:
    - 뒤에 봉이 없는 구간(TAIL_END) 10: SVA·OST·UCFI·EFTY·PC·LAWR·MCTA·MAMK·MAGH·HCHL. 2026-10-06 까지 매일 같은 값이다(SVA 는 2024-08-30 부터 524봉).
    - 10일 넘게 빈 뒤 다른 값이 오는 구간(TAIL_GAP) 32.
    - 러너 유니버스에서는 ARIS·B·GOLD·AKTS 4건뿐이다. 넷 다 재사용 레인이라 §2 의 리더 컷이 먼저 잘라 낸다 → **규칙이 러너에 주는 추가 영향 0**.
    - 나머지 38 은 데스크 차트의 꼬리다. 공백 뒤 값이 크게 다른 레인(WW ×160, QH ×82, OPI ×85 …)은 대부분 파산 재발행·병합 재상장이라 신원·기업행동 판정이 따로 필요하다.
  - **중간 644(후보 규칙의 대상 아님)**:
    - 정지 중 KIS 자리표시가 섞여 있다: NBIS 2024-08-30..10-18 35봉, TJGC 2026-05 병합 전후 5+5봉, JDZG 38봉(50.00 → 6.01), SRL·INHD 등.
    - 얇은 종목의 무거래일도 섞여 있다.
    - 러너 유니버스 3(NBIS·TJGC×2). 정지 표지는 따로 판단할 일이다.
- **제안 규칙(검토용, 미적용)**:
  - 조건: KIS 출처 · 거래량 0 · OHLC 가 직전 종가와 같음 · 그 뒤 봉이 없거나 10일 넘게 비는 연속 구간.
  - 이런 구간은 세션이 아니다. 봉은 지우지 않고 판독 때 뺀다.
  - 판독 때 빼는 위치는 §3 과 같은 `stock_data::adjust::view` 다(자리표시 = 봉 없음). 출처 원본은 그대로 둔다.
