# 준비도 감사 후속 — 설계안 6건 (2026-10-11, af)

## 리드 결정 (97, 2026-10-11)

| 항목 | 결정 |
|---|---|
| ① | ~~E1 승인~~ → **같은 날 변경: E1 커널 변경 취소, 5a 의 `IDENTITY_CHANGE` 판정 하나로 자른다.** 설계는 [5a reader_cut.md](2026-10-11-us-lane-identity/reader_cut.md) §2·§3, 판정 행은 `identity_verdicts.csv` 9 레인(AA·AKTS·ARIS·B·GOLD·WOLF·OBX·RNA·SHOT). 같은 경계를 자르는 장치를 둘 두지 않는다. 구현 = af(view.rs 를 B 가 만지므로 한 사람), 순서 B → C0 → IDENTITY_CHANGE → ⑥ → ②. B 는 Barrick 357봉, ARIS 는 warmup 미달 fail-closed 로 결과는 같다. 가격 정책 판본은 B(.8) 다음 차례로 올린다. |
| ② | **넓히기 승인.** 대상은 kr_status·kr_status_hot 만, 6종류, 하루 +46 호출. `--symbols` 통과 인자를 넣고, 표본 8종목 dry-run 은 97 의 1회성 작업으로 한다(설치 끝 뒤 명령 전달). 펀드 3 의 A11 불명은 별도 항목으로 둔다. |
| ③ | 매매 영향 0 확인. 빠진 route 는 공백 목록에 기록만 하고 지금 구현하지 않는다([준비도 감사 §8](2026-10-11-runner-data-readiness.md)). |
| ④ | **승인.** 값 형식은 `정책|ledger-sha256:16hex`, deploy init 직전에 읽기 전용으로 계산한다. 구현은 설치 끝 뒤 scripts/ops 동결이 풀릴 때. |
| ⑤ | **승인.** |
| ⑥ | **정산 프로필 승인.** 평단은 (가) 재기준 + 보정 현금 실현 처리. |

**순서:** 설치 → 탐침 → B → C0 → (2a·33 안전 슬롯) → ① E1 → ⑥ → ②.

### IDENTITY_CHANGE 구현 합의 (af·5a, 2026-10-11)

- **이름:** 판정 = `BreakVerdictKind::IdentityChange` / `"IDENTITY_CHANGE"`. cut 사유 = `CutReason::VerifiedIdentityChange { verdict_id }` / `"VERIFIED_IDENTITY_CHANGE"`(판정이 낳는 cut `VERIFIED_DATA_ERROR` 와 짝).
- **데스크:** 두 곳 모두 `VERIFIED_IDENTITY_CHANGE` 로 나간다. `chart.rs` verdict 표지의 status 와 `cut_value` 의 reason 이다. 라벨 `chart.ts BREAK_LABEL` '회사 교체' 는 5a 가 넣는다. 뷰는 이 판정으로 자를 때 `AppliedVerdict` 를 남긴다(비율 이탈 자리가 아니어도 표지가 선다).
- **판독:** 비율과 무관하게 그 세션 앞에서 자르고, 봉 정정으로 낫지 않는다. PIT 는 available_at = 확인 시각이다.
- **ticker 일치:** `price_basis` 가 판정 ticker = 레인 ticker 일 때만 넘긴다(`BreakVerdictRow.ticker`).
- **배포 순서:** 9행 `--apply` 는 새 종류가 든 바이너리 + stockcore 휠 **설치 뒤**에 한다. dry-run 도 그 휠로 돌린다. 옛 판독기가 모르는 판정을 만나면 거부된다.
- **STR-31 과의 겹침:** `chart.rs` 한 파일뿐이다(계약 `plan/impl/STR-31-setups.md`, 8110d896). af 의 IDENTITY_CHANGE 커밋이 먼저 들어가고, WP-E(5a)가 3줄(모듈 선언·규칙 맵·overlay 항목)을 그 위에 리베이스한다.
  - `OVERLAY_RULE`(overlay 수식·창 판본)은 둘 다 올리지 않는다.
  - cut·표지 코드는 가격 정책 판본(`PRICE_POLICY_RULE`)이 식별한다.
- **교차 확인:** FIG(Figma 만, 첫 봉 2025-07-31)·SPCX(새 보유자만)는 자를 것이 없다. BLK(2024-10 지주사 재편, 연속)는 승계 연결 몫이다. 셋 다 대상이 아니다.

### DELIST 행을 원장에 넣지 않는 이유 (af 판단, 리드가 맡김)

E1 취소로 DELIST 행에 cut 의미가 없어졌다. 원장 사실로 남길 값은 있지만, 지금 경로로 커밋하면 **엉뚱한 종목에 붙는다**.

- `commit_fact_check_actions` 는 티커를 효력일에 판정하고, 안 되면 확인 시각에 판정한다(`normalize.fact_check.resolve_checked`).
- 그런데 두 효력일(ARIS 2025-10-15, B 2025-01-27)은 마스터 매핑 공백(ARIS 10-14~02-18, B 01-24~05-08) 안이다. 그래서 확인 시각의 주인 — Aris Mining 422, Barrick 592 — 에 붙는다.
- CSV 에 영구 id 를 직접 적는 열이 없으므로 넣지 않는다. 1차 출처는 아래 표와 5a 판정 근거에 남긴다.

### (취소된 E1 기록) E1 과 E2 의 관계 — 두 장치는 다른 사실을 읽어서 서로 모순되지 않는다

- **E1** = 원장 사건의 의미다. 그 id 가 상장폐지된 뒤의 봉은 그 id 의 시계열이 아니다.
- **E2** = 봉의 id 귀속이다. 마스터 티커 창으로 각 봉이 어느 id 에 속하는지 정한다.
- 같은 레인에 둘 다 있으면 둘 다 같은 경계(옛 id 창의 끝 ≤ DELIST ex)에서 자른다.
- E2 가 들어온 뒤 E1 의 cut 은 중복이지만 틀리지 않는다(같은 이음매, 더 이른 쪽이 이김).

### DELIST 행의 1차 출처 (확인 완료)

| 행 | ex | 근거 |
|---|---|---|
| US-000015194 Aris Water `DELIST` | 2025-10-15 | Aris Water 8-K 0001193125-25-240243 Item 3.01: "The Company Class A Common Stock ceased being traded prior to the opening of the market on October 15, 2025", NYSE Form 25 제출. 보강: WES 8-K ex99.1 0001423902-25-000097 인수 완료. lake 마지막 봉 2025-10-14. |
| US-000011953 Barnes `DELIST` | 2025-01-27 | Barnes 8-K ex99.1 0001140361-25-001965(2025-01-27): "With the completion of the acquisition, Barnes' common stock has ceased trading and will be delisted from the New York Stock Exchange". lake 마지막 봉 2025-01-24(금) → 첫 비거래 세션 01-27(월). |

리드 97 결정(같은 날)의 후속이다. 결정 원문: ① ARIS·B 러너 유니버스 제외 ② kr_status 생산자 넓히기 ③ SECTOR_RS.MAP 결합 ④ trial 라벨 갱신 ⑤ 낡은 작업 이름. 여기에 2a 확인 사항 ⑥(모의 venue 기업행위)을 더했다.

- 이 문서는 설계안이다. 읽기 전용 실측과 코드 근거로 썼고, 코드·원장은 바꾸지 않았다.
- 구현은 B·C0 뒤에, 각 안이 승인된 다음 한다.
- 근거 감사 문서: [러너 필수 데이터 준비도](2026-10-11-runner-data-readiness.md).

## ① ARIS·B — 기존 제외 장치 없음, 사건 행 설계안

### 기존 장치 점검 — 쓸 수 있는 것이 없다

| 장치 | 결과 |
|---|---|
| 배포 유니버스 (`deploy.rs` `UniverseDecl`) | `LAKE_D1` 또는 `FILE` 뿐이고 제외 목록 키가 없다(`deny_unknown_fields`). US `FILE` 판본은 규칙으로 만들고 다시 쓰지 않는다(`us_universe.rs` "A version is never rewritten"). 손으로 고치면 판본 위조다. |
| 팩트체크 판정 (`break_verdicts`) | 판정은 US "남은 단절"(비율 0.56 밖·1.79 밖)에서만 읽힌다(`stock-data/src/adjust/view.rs:88-111`). ARIS 이음매 비율 0.837 은 단절이 아니어서 판정이 닿지 않는다. B(0.41)에 `OTHER_ACTION`("a listing of a different security under the ticker")을 두면 깃발만 서고 자르지 않는다(Flags never cut). `DATA_ERROR` 는 자르지만 "저장된 봉이 틀렸다"는 뜻이라 거짓 표기다. |
| 원장 행 DELIST·MERGER·RENAME | 셋 다 `NotApplicable` 이라 자르지 않는다(`stock-data/src/adjust/resolve.rs:773-794`, `breaks_basis` 밖). |
| 가격 뷰의 원장 조회 | 레인 마지막 봉 시점의 **id 하나**의 행만 읽는다(`stock-analysis/src/price_basis.rs` `Ledger::for_ticker`). 옛 id 에 사건 행을 둬도 레인에 닿지 않는다. |

### 실측 — 심볼 마스터는 이미 정체를 안다

`stockcore.symbol_resolve`, kis 기준:

| 티커 | 이음매 전 | 공백 | 이음매 뒤 |
|---|---|---|---|
| ARIS | US-000015194 Aris Water(~2025-10-14) | 2025-10-14~2026-02-18 매핑 없음 | US-000000422 Aris Mining(2026-02-19~, 그 전 ARMN) |
| B | US-000011953 Barnes(~2025-01-24) | 2025-01-24~2025-05-08 매핑 없음 | US-000000592 Barrick(2025-05-09~, 그 전 GOLD) |

lake 봉은 원시 티커로 묶여 있어서 레인이 두 id 의 봉을 잇는다.

### 설계안 E1 — "상장폐지는 시계열을 끝낸다" + 팩트체크 DELIST 행 (취소 — 리드 2026-10-11, `IDENTITY_CHANGE` 로 대체)

1. **원장 행 2개**(`commit_fact_check_actions`, 1차 공시 근거):
   - `DELIST` US-000015194 ex 2025-10-15 — WES 인수 완료(8-K ex99.1 0001423902-25-000097, Aris Water 마지막 세션 10-14).
   - `DELIST` US-000011953 ex = Barnes 상장폐지일 — Apollo 인수 완료 2025-01 하순. 날짜는 Form 25·8-K 로 확정할 것.
2. **커널** (골든 먼저, `PRICE_POLICY_RULE` 올림 — B 의 .8 다음 .9):
   - ⓐ DELIST 는 그 id 의 시계열을 끝낸다. 레인이 그 ex 뒤에도 이어지면, ex 뒤 첫 봉에서 cut 한다(사유 `ListingEnded`). resolve.rs 의 DELIST 사유 문장 "a delisting ends the series" 가 이미 말하는 뜻을 실제로 만든다.
   - ⓑ 원장 조회는 그 티커가 레인 구간 안에서 가리켰던 **옛 id 들의 DELIST 행**도 읽는다(마스터 티커 창 `Ledger.windows`). 창은 행이 있는 id 만 읽히므로 ①의 행이 곧 창을 불러온다.
3. **효과:**
   - ARIS: 2026-02-19 에서 잘려 Aris Mining 162봉 → D1 252 미달 → **fail-closed**(신규 진입 불가). 레인 분리나 252봉 도달(약 2027-02)까지 그렇다.
   - B: 2025-05-09 에서 잘려 Barrick 만 357봉 → 정확한 데이터로 READY. 빼는 게 아니라 **고친다**. 97 의도가 B 도 빼는 것이라면 E1 로는 안 되니 말해 달라.
4. **영향 범위:** 현재 원장 DELIST 행은 US 3(`kis_us_rights`)·KR 0 뿐이다. 그 3 레인이 ex 뒤에 이어지는지는 구현 때 확인한다.
5. **해제 조건:** 5a 레인 판정의 REUSE 컷(마스터 정체로 레인 분리)이 들어가면 ARIS·B 는 그쪽 규칙으로 갈린다. DELIST 행은 참 사실이므로 그대로 둔다. 커널 ⓐ 도 일반 규칙으로 남는다.

### 대안 E2 — 사건 행 없이 마스터 창으로 자르기 (= REUSE 컷)

레인 마지막 id 의 티커 창이 시작되기 전의 봉은 다른 상장으로 보고 자른다.

- 배포 US 유니버스에서 창 시작·끝 id 가 다른 티커는 **10**: AKTS·ARIS·B·BLK·BNY·CALY·FIG·GOLD·SPCX·WOLF. KR 은 0.
- 이 중 BLK(2024-10 지주사 재편, 1:1 승계)처럼 **같은 시계열의 승계**가 섞여 있다. 승계와 재사용을 가르는 것이 5a 레인 판정의 몫이다.
- 그래서 E2 는 5a 쪽 설계로 둔다. 지금 af 가 만들면 5a 일과 겹친다.

**권고:** E1 승인 시 B·C0 뒤에 구현한다. 5a 에는 E2(REUSE 컷)와 이 표 10종을 넘긴다.

### F4 ② 정정 (af 오류)

US-000000422 는 Aris Water 가 **아니라 Aris Mining**(ARMN→ARIS)이다.

- Tiingo 2013 1:25·2017 1:15·2020~22 월배당은 **맞는 id 에 붙어 있다**.
- 잘못 붙은 것은 Aris Water 의 배당 7행이다. Tiingo 2025 분기 0.14 ×3 과 Massive 2024-12-05~2025-09-04 ×4 가 받은 순간 판정으로 422 에 붙었다. 원래는 US-000015194 다.
- 영향은 Aris Mining 의 yfinance 구간(~2024-08-28, 러너 창 밖)에 총수익 되돌림이 이 배당들을 잘못 되돌리는 것이다(합계 약 +2 %).
- `verdicts_f4.md` 의 해당 줄은 설치 뒤 고친다.

## ② kr_status 46종목 — 생산자 넓히기

### 실측

- **생산자 대상:** kr_status 는 `kis_sector_master.json` 에서 KRX 보드 보통주(`ST`)만 고른다(`listing_dates.py:237-246`). 그 파일 자체가 `ST` 만 담는다(KOSPI 914 + KOSDAQ 1,805 = 2,719 = kr_status 일일 수).
- **KIS 공개 마스터:** `symbol_dictionary.json`(`kospi/kosdaq_code.mst` 전 그룹)은 46종목 전부를 종류와 함께 갖고 있다.
  - REIT 22 · INFRA_FUND 2 · FUND 1 · FS(외국주) 11 · DR 10.
  - 마스터 전체로는 REIT 23 · INFRA_FUND 2 · FUND 1 · FS 12 · DR 10 · ETF 1,172 · ETN 367 · STOCK 2,719 등이다.
- **KIS 시세 응답(간접 근거):** 같은 KIS 국내 시세 계열(시장 코드 `J`)이 이 종류들에 분봉을 준다. lake KR M1 10-08 에 REIT 088260·330590·0030R0, 인프라 088980·415640, 투자회사 094800, KDR 950130·950160, 외국주 900140·900250 이 모두 있다(`kis_domestic_minute_history`).
- **직접 실측 미완:** kr_status 엔드포인트 `FHKST01010100` 의 다섯 칸이 이 종류들에 제대로 오는지는 아직 확인하지 못했다.

### 실측 절차 (설치 끝 뒤)

1. `scripts/ops/data_jobs/symbol_features.py` 에 `--symbols` 통과 인자 한 줄을 추가한다. 잡 모듈 `ingest_symbol_features` 는 이미 `--symbols` 를 받는다. 래퍼에는 없고, `py-module.cmd` 는 이 잡이 모르는 `--env-file` 을 붙이므로 래퍼 경유만 가능하다.
2. 97 의 1회성 작업으로 아래를 돌린다(KIS 시세 키, 값 출력 없음).

   ```
   symbol_features.py --phase kr_status --symbols 0030R0,088260,088980,094800,900070,900140,950130,950160 --dry-run
   ```

   다섯 칸이 MISSING 없이 오고, `stock_data::kr_status::classify_features` 가 판정을 내리는지 본다.

### 설계 (실측이 통과하면)

- **대상 함수 신설:** `status_symbols(dictionary, kinds)` — `symbol_dictionary.json` rows 의 종류로 고른다.
  - 대상 종류 = `KR_STATUS_KINDS = (STOCK, REIT, INFRA_FUND, FUND, FS, DR)`. 러너 KR 유니버스(KRX 보드 일봉)에 있는 종류 전부다. ETF·ETN 은 lake KR D1 에 없다.
  - 거래정지 종목도 마스터에 남아 있으니 대상에 든다. 그래서 "최근 일봉이 있는 종목"을 대상으로 하는 안보다 낫다.
- **범위:** kr_status 와 kr_status_hot 의 대상만 바꾼다. `universe_symbols`(`ST`)와 kr_est·kr_flow·kr_short 는 그대로 둔다 — 종목 추정치·수급은 보통주 의미다.
- **비용·커버리지:** 하루 +46 호출(0.15 s 간격 약 7 초). kr_status 커버리지는 2,719 → 2,765.
- **남는 것:** 펀드 3(088980·094800·415640)은 KR acc_inputs 스냅샷에도 없어서 공시 게이트(A11)가 여전히 "불명"이다. acc_inputs 대상 확장은 별도 항목으로 둔다.

## ③ SECTOR_RS.MAP — 결합할 생산자가 없다 (빠진 것 보고)

- **계산은 내부에만 있다:** capability 등록표는 "`sector_rs.rs:251`, built for the S04 grade by `stock-host` `composition/derive_grade.rs` (**not routed**)"라고 적는다(`stock-strategy/src/registry/capability.rs:334`). 등급 계산 안에서 업종 RS 지도를 만들지만 capability 상태로 게시하지 않는다.
- **deploy.toml 로는 결합할 수 없다:** 호스트 파생 목록은 `derive.rs:283` 5개와 `derive_acc.rs:160` 5개다. 거기에 없으면 `shadow_config` `derivations.facts` 가 거부한다("names a capability the host does not derive", `shadow_config.rs`).
- **빠진 것:** derive_grade 의 업종 RS 지도를 `SECTOR_RS.MAP` 경로(route)로 게시하는 생산자다. 그것이 생기면 derive 의 파생 목록에 올리고, deploy 계획이 결합하고, 부트 경로를 둔다 — 코드 작업이다.
- **지금 매매 영향 없음:**
  - 선택 capability 는 막지 않는다(`scan.rs:96-101`).
  - `DEGRADE_GRADE` 를 실제로 적용하는 코드가 저장소에 없다 — "scaling a grade down for it is capital's" 인데 capital 쪽에 구현이 없다.
  - S04 등급은 업종 RS 를 내부에서 이미 쓴다.
  - 보이는 것은 결정 표지와 완결성 리포트의 "선택 결손" 줄뿐이다.

## ④ trial.corporate_action_revision — 값 산출 방법

- **지금 값의 성격:** 비어 있지만 않으면 되는 자유 문자열이고 재생 해시의 축이다(`stock-runtime/src/replay.rs:249`). 원장을 고정하지 않는다.
- **이 라벨만이 원장 상태의 기록이다:** trial 의 lake 고정(`trial_lake_pin`)은 시장 데이터 세대(bars·tape)만 담고 원장 세대는 담지 않는다(`runner.rs` `identity`·`generation_address`).
- **제안 값:** `<PRICE_POLICY_RULE>|ledger-sha256:<16hex>`
  - `PRICE_POLICY_RULE` = 설치되는 빌드의 `stock_data::adjust::PRICE_POLICY_RULE`(B 뒤 `price-policy.2026-10-11.8`).
  - 해시 입력 = 가격 기준 뷰가 읽는 세 데이터셋(`corporate_actions`·`break_verdicts`·`symbol_master`)의 **모든 커밋 파티션**을 한 줄씩. 형식은 `<dataset>/<partition> gen=<CURRENT> manifest=<그 세대 manifest 파일 바이트의 sha256>` 이고 정렬해 sha256 한다. manifest 가 파일 해시를 담으므로 내용 주소다.
  - 모양은 유니버스 축 `instruments-sha256:` 과 같다(`deploy.rs:1679`).
- **산출 시점:** 설치의 `deploy init` 직전, 읽기 전용으로 deploy.toml `[runner] corporate_action_revision` 에 쓴다. 단계 o 가 패키지 줄을 고치는 방식과 같다.
  - 지금 값 예시: `price-policy.2026-10-11.7|ledger-sha256:4dea5a010f6f53dc`.
  - 계산 스크립트는 scratch 에 있다(`ca_revision.py`). 승인되면 `scripts/ops` 로 옮긴다.
- **한계:** 라벨은 "설치 시점 원장"을 뜻한다. 러너는 가동 중에 새로 커밋된 원장도 읽는다. 세션마다 정직하게 하려면 원장 세대도 trial 고정에 넣어야 한다 — 선택 개선, 별도.

## ⑤ 'KR evening' 낡은 작업 이름 — 리포트 쪽 수정

- **표시 전용이다:** `stockbot/market_data/data_requirements.py:173` 의 `scan.kr_d1_board` 축이 `task = "STOCK Ingest D1 KR evening"` 이고 note 는 "18:30 저녁 적재, 08:15 아침 재시도"다. 리포트 행과 `requirements.tasks` 에 복사될 뿐 예약 작업 조회에 쓰지 않는다. 그 문자열을 고정하는 테스트도 없다.
- **고칠 값:** task = `STOCK Ingest D1 KR morning`, note = "08:15 아침 적재·09:20 재시도". 근거는 대표님 2026-10-06 아침 연쇄(`deploy-20261006.ps1:1420-1422`)이고, 18:30 커밋은 10-06 이 마지막이다.
- **같은 문구의 docstring:** `stockbot/markets/kr/sources/kr_lake_daily.py:7` · `stockbot/markets/kr/market_context/kr_breadth_daily.py:12` · `scripts/run_core_screen.py:19` · `scripts/ops/data_jobs/core_screen.py:11`(동결 대상).
- **시점:** 설치 끝 뒤 한 커밋으로 한다. 설치 래퍼는 시작 순간의 HEAD 를 릴리스로 잡기 때문에, 설치 중에는 어떤 커밋도 하지 않는다(`oneoff-deploy-20261011c.ps1:34` → 단계 a `HEAD == release`).

## ⑥ 모의 venue 의 기업행위 — venue 별 정산 방식 선언 (LIVE-12)

### 사실

2a 런북 §9 ③:

- 모의 대회는 유·무상 권리와 배당을 **현금 보정**한다(무상 신주 미입고).
- 분할·병합·감자는 **매매개시일 전영업일**에 수량을 바꾼다.

LIVE-12 공통 층의 동작:

- 주식 수를 바꾸는 종류는 SPLIT·REVERSE_SPLIT·BONUS_ISSUE·CAPITAL_REDUCTION 이다(`stock-host/src/execution/share_actions.rs:74`).
- ex-date 에 lot 을 재기준하고, 브로커 수량이 맞을 때 CONFIRMED 한다(`stock-position` `confirm_rebases`).
- 그 전까지는 추가 매수가 막힌다(`CORPORATE_ACTION_UNRESOLVED`).
- RIGHTS·DIVIDEND 는 수량이 아니라 가격·현금 사건이다.

### 문제

- **BONUS_ISSUE:** 모의 venue 에서는 신주가 끝내 오지 않는다. 그래서 PROVISIONAL 이 영구히 남고 추가 매수도 영구 차단된다. 원장 수량 > 브로커 수량이라 대조가 계속 `CA_NOT_YET_REBASED` 다.
- **분할·병합·감자:** 모의 브로커 수량이 원장 ex 보다 하루 먼저 바뀐다. 그날 대조가 어긋나고, 비율 의심 트리거(3b)가 켜질 수 있다.
- **현금 보정:** 무상·유상·배당 보정 현금이 봇 현금 장부에 없는 입금으로 나타난다.

### 설계

정민님 2026-10-11 "어댑터는 거래처 차이만"을 따른다.

1. **venue 능력 선언:** venue 마다 `CaSettlementProfile` 을 선언한다(코드 안의 이름 있는 프로필, 버전·골든 고정. 설정 자유 표는 두지 않는다).

   | 프로필 | 분할·병합·감자 | BONUS_ISSUE | RIGHTS·DIVIDEND |
   |---|---|---|---|
   | `ShadowBook` | 수량 ex 에 | 신주 ex 에 | 현금 장부 없음 — 지금 그대로 |
   | `KisLive` | 브로커 확인 시점 — 지금 그대로 | 신주, 상장일 입고를 브로커가 확인 | 권리증서는 별도 종목 / 배당은 지급일 현금 |
   | `KisPaperContest2026` | 수량 ex 전 영업일에 | **현금 보정**(수량 변화 없음) | 현금 보정 |

   선언 위치는 `shadow_config` venue·`[[paper]]` 선언의 키 하나다(예: `ca_settlement = "KIS_PAPER_CONTEST_2026"`).
2. **공통 층이 읽는 방식** — 주식 수 사건을 두 부분으로 나눈다:
   - ⓐ **가격 기준 재기준**(손절·평단·레벨 ÷ 계수) — 시장 가격이 ex 에 모든 venue 에서 바뀌므로 venue 와 무관하게 ex 에 한다.
   - ⓑ **수량 정산** — venue 프로필을 따른다.
   - 현금 보정 BONUS_ISSUE 는 ⓑ 가 "수량 변화 없음"이다. 그래서 ex 에 정산 완료로 보고 `CORPORATE_ACTION_UNRESOLVED` 를 걸지 않는다.
   - 보정 현금은 대조의 현금 항목 `CA_CASH_IN_LIEU_PENDING` 으로 둔다(매매 차단 아님). 브로커 입금이 보이면 장부에 넣는다.
3. **execd 대조 `expected_holding`:** 프로필의 시점·방식으로 기대 수량을 만든다. 모의 분할은 ex 전 영업일부터 새 수량을 기대한다. 3b 비율 의심 트리거는, 비율이 정산 창에 들어온 알려진 사건과 맞으면 켜지지 않는다.
4. **회계(결정 필요):** 현금 보정 때 평단을 어떻게 다룰지 두 안이 있다. LIVE-12 4분리의 회계 층 결정이다.
   - (가) 평단도 ÷ 계수로 재기준하고, 보정 현금은 '받지 못한 신주의 매도 대금'으로 실현 처리한다. R 배수가 일관된다 — 권고.
   - (나) 평단을 유지하고 현금을 원가 회수로 처리한다.
5. **골든:**
   - 모의 프로필 BONUS_ISSUE: ex 뒤 차단 없음·수량 불변·손절 재기준·현금 대기 표지.
   - 모의 프로필 분할: ex 전 영업일 브로커 새 수량 → MATCHED, ex 에 CONFIRMED.
   - `KisLive`·`ShadowBook` 프로필: 지금 골든 그대로.
6. **미확인 `[U]`:** 현금 보정 금액의 산식·입금일, 유상 권리 보정일. 첫 사건을 실측해 고정한다.

### ⑥ 구현 지점 (af, 코드 읽기 결과 — 구현은 IDENTITY_CHANGE 뒤 cargo 슬롯에서)

- **프로필 선언:** 설정 키를 새로 두지 않는다. `[[paper]]` 선언은 이미 `venue = "KIS_PAPER"`·`contest = "hantoo_mtb_2026"` 를 갖는다(`shadow_config.rs` `PaperVenueDecl`). 코드 표로 정한다.
  - (KIS_PAPER, hantoo_mtb_2026) → `KisPaperContest2026`.
  - Shadow 장부 계좌 → `ShadowBook`.
  - (미래) 실계좌 → `KisLive`.
  - 대회 규칙이 정산 방식을 정하므로 대회 id 가 열쇠다.
- **6a — 수량·재기준 의미(먼저):**
  - execd 대조 `expected_holding`(`stock-host/src/service/durable/chain.rs`): 프로필이 `CashInLieu` 인 BONUS_ISSUE 는 기대 수량 계수에서 뺀다. `PriorSession` 인 분할·병합·감자는 ex 전 영업일부터 새 수량을 기대한다(venue 달력).
  - 러너 `ManageRuntime::on_corporate_actions`·`corporate_step`(`manage.rs`): `CashInLieu` 무상은 lot 의 손절·레벨·평단만 ÷ 계수 하고(평단 (가)), 수량은 그대로 둔다. ex 에 정산 완료로 보아 `CORPORATE_ACTION_UNRESOLVED` 추가 매수 차단을 걸지 않는다.
  - reducer(`stock-position` `rebase_prices` 재사용, `confirm_rebases` 는 수량 변화 없음으로 즉시 CONFIRMED).
  - `CorporateWatch` 의 브로커 비율 의심(3b)은, 비율이 정산 창(ex 전 영업일~ex)에 들어온 알려진 사건과 맞으면 켜지지 않는다.
- **6b — 보정 현금 회계(첫 사건 실측 뒤):**
  - 브로커 현금 입금을 '받지 못한 무상 신주 N주의 매도'로 실현 처리한다(대금 = 입금액, 실현 = 입금액 − N × 재기준 평단).
  - 입금 전에는 대조 현금 항목 `CA_CASH_IN_LIEU_PENDING`(매매 차단 아님)이다.
  - 금액 산식·입금일 `[U]` 이라 첫 사건을 실측한 뒤 고정한다.
- **골든:**
  - (6a) 모의 무상: ex 뒤 차단 없음·수량 불변·손절 재기준.
  - (6a) 모의 분할: ex 전 영업일 브로커 새 수량 → 대조 MATCHED, ex 에 CONFIRMED.
  - (6a) `ShadowBook`: 지금 골든 그대로.
  - (6b) 입금 → 실현 손익 한 줄.

### ⑥ 6a 분할 (리드 97 결정, 2026-10-11 밤)

- 현금 보정 무상은 `execution_lot_actions` 의 계수 한 쌍(gen 21)으로 "가격만 ÷ 계수, 수량 그대로"를 적을 수 없다. 그래서 나눈다.
- **6a-1 = execd 만, 스키마 변경 없음:**
  - 프로필 표 = `stock-execution` `corporate::CaSettlementProfile`(`ShadowBook`·`KisPaperContest2026`), 대회 → 프로필 = `kis_venue::contest_settlement`.
  - execd `ShareActionBook` 이 계좌별로 프로필과 그 시장 달력을 든다(`local.rs` 가 `[[paper]]` 선언으로 구성).
  - 모의 계좌의 분할·병합·감자는 "ex 앞 마지막 개장일 자정"부터 세고, 체결도 그 시각에서 나눈다(주말을 건너뜀).
  - 달력 범위 밖이면 추정하지 않는다. ex 가 지났고 오늘을 달력이 알면 ex 자정으로 둔다(그 앞에는 체결이 있을 수 없다). 오늘과 ex 사이에 개장일이 있으면 "아직"이다. 둘 다 아니면 `CA_SETTLEMENT_UNPLACED` 로 실패 닫힘이다.
  - 러너는 바꾸지 않는다. 근거 3가지: 정지 중이라 가격 의심 트리거가 켜지지 않는다 · 러너 진실 수량은 주문 체결에서 온다 · `BROKER_QTY` 는 미해결 사건에만 쓴다.
  - 모의 무상은 아직 ex 에 신주를 기대한다 → `CA_NOT_YET_REBASED`(실패 닫힘, 이름 붙음).
- **6a-2 = 세대 22, 다음 릴리스(게이트 컷 전 착지 시):** 현금 보정 무상(러너 lot 가격만 재기준·수량 불변·즉시 CONFIRMED), `PositionEvent` 정산 표지.
- **미확인 `[U]`:** 모의 venue 가 전영업일 하루 중 언제 수량을 바꾸는지 실측 전이다. 그 자정부터 바뀌는 순간까지 그 쌍은 `CA_NOT_YET_REBASED`(정산 프로필 이름 포함)로 실패 닫힘이다. 첫 사건 실측으로 고정한다.

**구현 순서(리드 확정, 같은 날 갱신):** 설치 → B → C0 → 탐침 → (2a·33 안전 슬롯) → ① `IDENTITY_CHANGE` → ⑥ → ②. ④·⑤ 는 설치 끝 뒤 바로 할 수 있는 작은 일이다.

- 탐침을 B·C0 뒤로 미룬 이유: 정민님 결정(f2d632d0)으로 카탈로그 22종 + D3 를 연결한 뒤에 Shadow·모의를 시작한다(1~2주 뒤).
- 셋업 프로그램(STR-31)과 파일을 겹치지 않는다. `stock-data/src/screen/setups.rs` 는 WP-A 소유라 이 설계의 어느 단계도 그 파일을 건드리지 않는다.
  - B·IDENTITY_CHANGE = `adjust/`·`price_basis`·`chart.rs`.
  - C0 = `bars_ingest/merge.rs`.
  - ⑥ = `stock-position`·`execution`.
  - ② = `scripts/ops/data_jobs`·`providers/kr`.
