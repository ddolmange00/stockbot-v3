# STR-32 — 프로 플레이북: 타임프레임 계층·플레이북별 시나리오·판단 지연 제거 (v0, 리드 46 = 97, 2026-10-12 23:xx)

> 정민님 지시 원문은 `docs/research/2026-10-05-owner-decisions.md` 2026-10-12 23:1x 절(b96b68dd)에 있다. 요지: 기관급 데이터와 기반을 다 갖췄으니 매매도 프로답게 한다. 타임프레임과 전략별 발화를 구분한다. 검색식마다 그 논리에 맞는 현실적 시나리오를 만든다. 지지선에 닿았는데 판단이 늦는 일이 없게 한다. 24시간 밀착 감시한다. crypto 방식은 따라 하지 않는다.
> 이 문서는 STR-31(셋업 31쌍 발굴·사다리) **위에** 판단 경로를 다시 세운다. 발굴 규칙·사실 키·lake 는 STR-31 그대로 둔다. 새 패키지 버전 = 새 trial(§11). 활성화는 STR-31 v1.14 c 의 step o 인계 경로를 따른다.
> 바꾸지 않는 것: 사이징 결정(사다리 NAV 4 %·종목 30 %·손절폭 상한, 정민님 10-12), 킬·리스크·UNKNOWN 계약, 데이터 정직성(없으면 NOT_READY), LLM 무권한, UI 무점수, 보유 시간·고정 익절 없음(10-06). 새 입력은 **기록 먼저**: 전방 측정(W1 사전등록, Shadow·모의) 전에는 게이트나 가중으로 쓰지 않는다. 단, §2 의 플레이북 고유 확인 조건은 그 플레이북의 정의라서 처음부터 쓴다.

## 0. 지금의 사실 (코드 근거, 2026-10-12 본선)

| # | 사실 | 근거 |
|---|---|---|
| F1 | 31쌍 전부 발굴이 D1 완료봉 하루 한 번이다. 장중 발굴 경로가 없다. | STR-31 §1, `stock-strategy/src/registry/policy.rs:71-92`(D1_SETUPS_* 규칙 표), `derive.rs` 24·66행(`STRUCTURE.SETUPS` = 완료 D1 봉마다) |
| F2 | 시나리오는 공장 하나(`SETUP_SCENARIO_FACTORY_V1`)가 만든다. 공장은 셋업의 E·X 를 받아 H = X − ⌈cushion·ATR⌉ 을 계산한다. 셋업 선 자체는 존·핵심 가격대에서 나온다. 존형 쌍 B2·C4·D2·D3 는 E = 지지 존 상단, X = zone_x(`screen/setups.rs` 60–63·341–353행, D2 는 `d2_key_levels` 2278–2310행)다. 겹침 커널 `screen::confluence::level_confluence`(0.5 ATR 군집, MIN_COUNT 2)도 이미 있다(engines·derive_grade 소비). 다만 다중 TF(W1·H1) 겹침과 하위 TF 확인은 없다. (c2 정정 10-12 23:5x) | STR-31 §3, `discovery.rs`, `screen/setups.rs` |
| F3 | 트리거 표 하나(T1–T6)를 31쌍이 같이 쓴다. 가격 조건은 트리거 TF 완료봉이다. S08(T1) 만 M1 이고 나머지는 전부 **M15** 다. 진입 상태는 매분 다시 계산되지만, 가격 조건은 마지막 M15 종가라서 존 도달 → 판단이 최대 15분 늦다. | STR-31 v1.2, `hot_set.rs` "Pending entries" |
| F4 | 하위 TF 확인(반전·되찾기·흡수)이 없다. C3 의 '강한 하방 압력 보류'(v1.15) 하나뿐이다. | STR-31 §4 |
| F5 | 호가는 **수량 산정에만** 쓰인다(PENDING_ENTRY 의 30 초 호가). 진입 신호로는 쓰지 않는다. `stock_data::order_book` 의 러너 소비처는 0이다. | `hot_set.rs`, rg `order_book` stock-host = 0 |
| F6 | 관리 규칙은 8개 패키지가 공유한다(`SWING_PM_V4`·`STRUCTURE_LADDER_V1`). 단타형과 스윙형이 같은 관리를 받는다. | STR-31 §2 "Shared by all 8" |
| F7 | 상대강도 순위·FVG·추세선은 데스크 전용이다. 섹터 강도는 등급(grade)의 sector 성분(`derive_grade` build_sector_rs_provider)으로 들어간다. 국면·변동성은 §5-3 사이징 곱수 `final_mult = clamp(rr × grade × vol × regime × overheat, 0.25, 2.0)`(plan.rs 152–194행, regime 돌파형 bear 0.6·sideways 0.8, 그 밖 bear 0.8·sideways 0.9)로 **진입 수량**에 들어간다. 무장·트리거 조건에는 쓰이지 않는다. C3 프로필만 축 없이 사이징한다. (c2 정정) | rg 소비처, plan.rs |
| F8 | 장 마감 뒤 부팅에서 시나리오가 붙은 후보는 1,691건 중 1건이다(사실 묶음 경계 의존). 고칠 코드는 c2-hot 에 있고 빌드 대기다. | `docs/research/2026-10-12-system-audit-strategy-path.md` §2 #7 |
| F9 | US 는 WS 20종목만 판단할 수 있다(REST M1 DEGRADED). | 같은 감사 #9, 결정 e 대기 |
| F10 | KR D1 이 다음 날 08:15 에 들어오는 것은 다음 장 시작(09:00) 전이라서, 스윙 발굴에는 큰 손실이 아니다. 손실이 큰 곳은 F3(장중 판단 지연)과 F1(장중 발굴 없음)이다. | lake D1 세대 시각 |

## 1. 계층

- **L0 상위 방향(종목·시장)**: W1·D1 시장 구조(`structure::market_structure` HH/HL·LL/LH), 시장 국면(`regime.rs`), 섹터 상대강도 순위(`sector_rs.rs`), 시장 폭(`market_breadth.rs`). 출력은 **플레이북 자격 태그**다(곱수가 아니다). v0 에서는 태그로 기록만 하고 게이트로 쓰지 않는다. 전방 측정 뒤 게이트로 바꾼다. 이미 사이징에 들어가 있는 regime·vol 곱수(F7)와는 별개다. L0 태그는 수량을 바꾸지 않는다. 기존 곱수의 감액분(bear 0.6 등)이 §2-1 '측정 근거 없는 겹겹 감액 금지'에 맞는지는 정민님 결정 h(MacroDial·RR 감액)와 함께 따로 다룬다. 이 명세에서는 바꾸지 않는다.
- **L1 다중 TF 존 겹침**: 새 사실 `STRUCTURE.CONFLUENCE` 를 둔다. 새로 짜지 않고, 기존 `screen::confluence::level_confluence`·`screen/setups.rs` 의 존 규칙을 W1·D1·H1 로 넓힌다. `level_map`·`key_levels`·`zones`·`fvg`·`swings`·이동평균을 합친 가격 띠다. 띠마다 겹친 근거 수, TF 별 근거, 마지막 시험 시각, 깨짐 여부를 담는다. 순수 커널은 stock-data 에, 사실 생산자는 derive.rs 에 둔다. 플레이북 공장이 E 띠와 X 를 여기서 읽는다.
- **L2 플레이북**: 검색식 계열마다 공장·트리거·확인·관리를 따로 둔다(§2).
- **L3 판단 지연 제거**: HOT 후보는 M1 완료봉마다 가격 조건을 판단한다. 확인 TF 는 M5(M1 롤업)다. 발굴 틱에 시나리오를 붙인다. ARMED 가 되면 WS 로 올린다(PENDING_ENTRY 경로 재사용). 결정마다 지연(사실 시각 → 결정 → 주문)을 기록한다.
- **L4 밀착 감시**: 후보는 세션을 넘어 계속 추적한다(TTL 안). 단독 수집기는 러너와 무관하게 돈다. 각 후보가 다음 판단을 못 받는 이유(NOT_READY·unfed·STALE)를 후보마다 사실로 남긴다.

## 2. 플레이북

| 플레이북 | 쌍(STR-31) | 무장(ARM) | 트리거·확인(TF) | 진입 주문 | 무효(X)·손절(H) | 관리 |
|---|---|---|---|---|---|---|
| **PB-PULL** 스윙 눌림 | C1, C2 ×2, C3, C4, C5, C6, D1, D2, D3, E3 T3·T6, E4 | 가격이 E 띠(셋업 E ∪ 아래쪽 첫 CONFLUENCE 띠) 위 1.0 D1-ATR 안에 들어옴 | 띠 도달(M1 저가 ≤ 띠 상단) 뒤 **M5 반전 확인**: M5 저점 높임 + 직전 M5 고가 위 종가(되찾기). 띠 하단 아래 M5 종가면 무효. 하방 압력 보류(C3 v1.15)는 모든 PB-PULL 에 적용한다 | 사다리(C3 프로필) 또는 E 지정가. 확인 즉시 ⌊확인 종가 × (1+50bp)⌋ 상한 지정가 | X = 띠 하단 − 버퍼(CONFLUENCE 가 있으면 셋업 X 보다 그것을 우선, 폭 상한 안에서). H 규칙은 STR-31 §3 그대로 | PM-PULL: +1R 뒤 M15 저점 높임에서 본절. 트레일 = M15 스윙 저점. 불타기 = 눌림 고점 돌파 + 거래량 시 1회(계획 위험 안) |
| **PB-BRK** 스윙 돌파 | A1, A2, A3 ×4, A5 T2·T3, A6, A7, A8, A9 | 가격이 피벗(E) 아래 0.5 D1-ATR 안 | **M1 종가 > 피벗** + tick RVOL 밴드(기존) + 스프레드 상한. 호가 확인(피벗 매도 잔량 소진)은 §4 사실이 생긴 뒤 기록만 | ⌊피벗 × (1+chase)⌋ 지정가. 놓치면 **재시험 진입**: M5 가 피벗 위에서 저점을 지키고 양봉으로 닫힐 때 | 실패 돌파: M5 종가 < 피벗 − 버퍼 → 손절. H = 베이스 저점 규칙(STR-31) | PM-BRK: +1R 뒤 본절. 트레일 M15. 첫 재시험 유지 시 불타기 1회 |
| **PB-RET** 재시험 | B1, B2 | 돌파 레벨 위 1.0 ATR 안 | 레벨 시험 뒤 M5 되찾기(PB-PULL 과 같은 확인 커널) | 레벨 지정가 | 레벨 아래 M15 종가 | PM-BRK |
| **PB-REV** 반전 | E1 스프링(S10), D3 | 스프링 저점 아래로 내려갔다가 다시 위 | **M5 되찾기 + 거래량 절정**(그 세션 M5 거래량 상위 분위) | 되찾기 종가 상한 지정가 | 스프링 저점 − 버퍼 | PM-PULL |
| **PB-EVT** 이벤트 | F1 T1, F2 T4, F3 T6 | 공시·갭 사실 | T1 M1(기존 ORH) | 기존 | 기존 | PM-BRK |
| **PB-MOM** 장중 모멘텀 (**신규**, 급등주) | 신규 장중 발굴(§3) | 장중 스캐너 승격 | ORB(첫 5분 고가 돌파, M1), VWAP 되찾기(M1 종가가 VWAP 위로 + 직전 저점 지킴), 섹터 대장 상대강도(종목 수익률 − 섹터 지수 수익률 상위), VI 해제 뒤 첫 고가 돌파(`vi.rs`) | 시장성 지정가 ⌊가격 × (1+chase)⌋ | 장중 구조 저점(M3 스윙 저점) 또는 VWAP 아래 M3 종가 | PM-MOM: 트레일 M3 스윙 저점. 새 고가 + 거래량 시 불타기. 장 마감 때 시간 청산은 없다. 마감 뒤에는 그날 구조 저점을 H 로 하는 스윙 관리(M15 트레일)로 넘어간다 |

- 플레이북마다 공장 변형(`SETUP_SCENARIO_FACTORY_V2::{Pull, Brk, Ret, Rev}`)과 확인 커널(stock-data 순수 함수·골든)을 둔다. 트리거 표는 STR-31 T1–T6 을 대체하지 않고 **플레이북 트리거 표**로 감싼다. T 코드는 발굴 쪽 기록에 남긴다.
- PB-MOM 의 확인 조건 수치(ORB 창 5분, 섹터 상위 분위, VWAP 버퍼)는 [U] 다. 처음 값은 이 표대로 두고, 바꾸려면 Shadow 전방 측정 뒤 새 패키지 버전을 낸다.

## 3. 장중 발굴 (PB-MOM, 신규)

- 원천: 전 유니버스 실시간 M1 은 금지다(STRATEGY §9). 대신 **분 단위 순위 스냅샷**을 쓴다. 등락률·거래량 급증·체결강도 상위, KR 은 VI 발동 목록이다.
  - 02 정정(10-12 23:3x): 기존 KIS 순위 수집은 **US 만** 있다(`kis_symbol_observe.py` 의 `us_rank_*` 4종). KR 국내 순위 TR 은 저장소 어디에도 없다. KR VI 는 있다(`kis_events.py` FHPST01390000).
  - 그래서 KR 순위 읽기를 새로 만든다. 등락률·거래량·체결강도 순위(KOSPI·KOSDAQ) + VI 를 매분 읽는다. 약 7콜/분 ≈ 0.12/s 로, 공유 REST 페이서 8/s 안에 든다.
  - 상주 수집기(`stock-stream`, 공유 페이서, 시세 전용 키 `KIS_QUOTE_*`/`KisQuoteOnlyConfig`) 안에 둔다. TR id 는 KIS 문서와 응답 1회로 확인한 뒤 쓴다.
  - 새 lake 집합은 `kr_rank_snap` 이다(ts = 분, available_at = 수신 시각, PIT).
- 승격 규칙: 하한(KR 시총 500억·대금 10억, 10-12 결정) 통과 + 등락률 ≥ [U] + 세션 RVOL ≥ [U] + 섹터 지수 대비 초과 수익이면 `INTRADAY_MOMENTUM` 후보로 발굴한다. 발굴되면 HOT(ENTRY_NEAR_CANDIDATE)로 올라가 M1 을 받는다.
- 새 패키지 `S11_INTRADAY_MOMENTUM@1.0.0`, 새 발굴 규칙 `INTRADAY_MOMENTUM_V1`(horizon INTRADAY → 마감 뒤 스윙 전환), PM-MOM.
- 10-12 급등 13종목(owner-decisions 12:0x 절)을 재생 픽스처로 써서, 몇 종목이 몇 시에 발굴·무장·트리거됐을지 기록한다. 이것은 **측정이지 합격선이 아니다**.
  - 10-12 에는 순위 스냅샷이 없다. 그래서 그날 전 유니버스 KR M1(lake, 2,649종목)으로 분 단위 대리 순위(등락률·RVOL)를 만들어 재생한다. 실가동 원천(순위)과 대리 원천이 다르다는 약점을 결과에 적는다.

## 4. 호가·체결 사실 (신규, 기록 먼저)

- `BOOK.IMBALANCE`(상위 5호가 매수/매도 잔량비), `BOOK.ASK_AT_LEVEL`(피벗 ±1틱 매도 잔량 변화), `EXEC.STRENGTH`(KR 체결강도), `EXEC.AGGRESSOR`(M1 매수·매도 주도 체결량)를 둔다. WS 를 받는 HOT 종목만 대상이다. 커널은 `stock_data::order_book` 을 재사용한다.
- OPTIONAL capability 다. 없으면 Kleene unknown 으로 둔다(정상으로 둔갑시키지 않는다). v0 에서는 모든 트리거 결정 행에 값을 기록만 한다. 게이트 승격은 전방 측정 뒤다.
- af 정정(10-12 23:5x)과 결정:
  - a. `EXEC.STRENGTH`(거래소가 낸 CTTR 을 그대로 기록)와 `EXEC.AGGRESSOR`(계산값)는 order_book 재사용으로 만들 수 없다. CTTR 은 fields.rs 에 있지만 디코드되지 않는다. TradeSide 는 디코드되지만 M1 집계에서 버려진다.
    - provider 디코드 → stock-stream 집계 → lake 스키마로 잇는 배관이 필요하다.
    - AGGRESSOR 는 KRX 한정이다(NXT side 값 표 없음, US side [U]).
  - b. `BOOK.ASK_AT_LEVEL` 은 지금 lake 로는 만들 수 없다. quotes.v2 는 최우선 호가와 5호가 합만 커밋한다.
    - **결정(리드)**: 단계 전용 데이터셋 `kr_book_levels` 를 새로 둔다. HOT KR 종목, 10단계, 변경 시 또는 1초 표본, PIT.
    - quotes.v2 스키마는 올리지 않는다.
  - c. US 는 1단계 호가다(HDFSASP0, depth NULL). IMBALANCE·ASK_AT_LEVEL 은 KR 한정이고, US 는 Kleene unknown 이다.
  - d. '기록 먼저'는 수집기 코드와 lake 스키마 변경이다. 그래서 수집기 재설치·재기동이 필요하고, 러너 릴리스와 별개인 리드 작업이다.
  - 묶음: 4a CONFLUENCE(커널 `structure/confluence_mtf.rs` + derive 생산자, golden-first) → 4b IMBALANCE(quotes.v2 5호가 합 + `obi_from_depth`) + CTTR·AGGRESSOR 배관 → 4c `kr_book_levels`.

## 5. 판단 지연 목표

| 단계 | 지금 | 목표 |
|---|---|---|
| 발굴 → 시나리오 | 사실 묶음 경계 의존(마감 뒤 1/1,691) | 발굴 틱 안 |
| 가격 도달 → 트리거 판단(HOT KR, REST M1) | 최대 15분(M15 종가) | M1 종가 + 60 초 이하 |
| 가격 도달 → 트리거 판단(WS) | 최대 15분 | 체결 이벤트 기준 5 초 이하 |
| 트리거 → 주문 | 계획·호가 30 초 | 그대로 |
| 장중 급등 → 후보 | 없음 | 스냅샷 주기(1분) + 1 틱 |

지연 `fact_at_ns`·`decided_at_ns`·`order_at_ns` 는 **결정 링크 numbers**(CAPITAL_DECISION·ENTRY·no-trade tape 링크)에만 남긴다. no_trade 행 wire 는 바꾸지 않는다(롤백 안전, c2 안 B). 링크가 생기지 않는 no-trade 행에는 지연이 없다. 데스크는 링크에서 읽어 보인다(투영만).

## 6. 작업 묶음 (슬롯 하나 = cargo 하나, 순서대로)

| WP | 담당 | 내용 | 의존 |
|---|---|---|---|
| WP1 | c2 | c2-hot 빌드·시험: 발굴 틱 시나리오 부착·HOT 순위·문구·run 봉인(SB-33) | 없음(코드 준비됨) |
| WP2 | c2 | **배관만**. 새 패키지 버전의 entry 에 키 둘을 둔다: `entry.price_tf = "M1"`(가격 조건) · `entry.confirm_tf = "M5"`(확인 커널 입력, M1 롤업). `entry.trigger_tf` 는 관리 격자 TF 로 의미를 좁힌다(스윙 M15). `anticipatory_observation_tf = trigger_tf` 는 그대로다. 컴파일 규칙: price_tf ≤ trigger_tf, confirm_tf 는 price_tf 의 배수이면서 ≤ trigger_tf. M1·M5 lane 은 HOT 후보에만 둔다(bar_lanes 에 M5 추가, OHLCV.M5 바인딩·신선도, deploy init·shadow_config 골든). 지연 필드 `fact_at_ns`·`decided_at_ns`·`order_at_ns` 는 CAPITAL_DECISION·no-trade(record_json 옵션 필드)·Armed/EntryIntent 링크에 넣는다. 조건 의미 변경은 WP3 에서 패키지 새 버전과 함께 한다. 옛 버전은 M15 의미 그대로 | WP1 |
| WP3 | 02 = 커널, c2 = 러너 쪽 | 02: `stock_data::confirm` 순수 커널(M5 롤업은 `resample` 재사용, reclaim·higher_low·failed_breakout·retest_hold·volume_climax)과 골든(합성 + 10-12 KR M1 실표본), 서명과 문서를 먼저 낸다. c2: 공장 V2 4변형 + 플레이북 트리거 표 + 패키지 새 버전(S03S·S04·S04R·S06·S09·S10) | 커널은 의존 없음, 러너 쪽은 WP2 |
| WP4 | af | 4a `STRUCTURE.CONFLUENCE`(confluence_mtf.rs, 기존 근거 수집 함수 + level_confluence 규칙 0.5 ATR·MIN_COUNT 2 를 W1·D1·H1 로, derive 생산자, abi IDS·골든·schema 같은 커밋) → 4b IMBALANCE·CTTR·AGGRESSOR 배관 → 4c kr_book_levels (§4) | 병렬 가능(슬롯은 단독) |
| WP5 | 02 | 장중 발굴 원천 확인(KIS 순위 API·수집기) → 스냅샷 lake 적재 → `INTRADAY_MOMENTUM_V1` + S11 패키지 + PM-MOM. 10-12 급등 13종목 재생 측정 | WP2 |
| WP6 | c2 | PM-PULL·PM-BRK·PM-MOM 관리 변형(본절·트레일 TF·불타기 1회, 사다리 불변식 유지) | WP3 |
| WP7 | 02 | L0 태그(W1·D1 구조·국면·섹터 순위·폭) = candidate_tags 새 계열 `l0_context`. 게이트가 아니고, 자기 FDR 계열, 규칙 버전을 올린다. 트리거·no_trade 행은 태그를 복제하지 않고 후보 키로 조인한다(WP2 결정 필드) | 없음(CONFLUENCE 를 읽지 않음) |
| WP8 | 2a | 플레이북별 진입 주문 형태를 execd·모의 경로에 연결한다(설계 메모 2a 10-12 23:4x). 새 주문 종류는 없다. 재시험 지정가와 시장성 지정가 모두 `OrderKind::Limit` 이다.<br>· 모든 ⌊…⌋ 는 그 가격대 **호가단위 내림**(`floor_to_tick`)이다.<br>· 매수 지정가 상한은 전일 종가 기준 가격제한(KR ±30 %)으로 클램프한다.<br>· 사이징은 그 최악 지정가로 한다(1R 초과 금지, 공장 계약).<br>· 시장성 지정가 미체결 잔량은 v0 에서 **N초 뒤 기존 취소 경로**로 정리한다(N = 10 s [U]). KIS IOC 지정가 코드는 문서와 모의 첫 주문으로 확인한 뒤 바꿀지 정한다.<br>· 재시험 지정가는 DAY + X 이탈 시 취소다.<br>· 같은 시나리오의 재시험 intent 는 앞 주문이 종결되기 전에는 만들지 않는다(rung 당 주문 하나).<br>· UNKNOWN 이면 재시험·불타기를 보류하고 기존 대조로만 푼다(재전송 0).<br>· 킬은 걸린 매수를 취소한다(KillRestingBuy). 시험 6건 | WP3 |
| WP9 | 5a | 데스크 투영: 후보별 플레이북·무장·확인 조건 상태·지연·다음 판단을 못 받는 이유 | WP2 이후 차례로 |

- WP 마다 사양 확인 → 코드 → 대상 시험 → 리드 슬롯 → 통합 순서로 간다. 컴파일과 시험 통과만으로 전략 의미가 맞다고 말하지 않는다. 명세 표와 대조한다.
- 활성화는 다음 릴리스(SB-40 (a) 포함) 설치 때 step o 로 한다. 열린 lot 이 있으면 drain 한다(STR-31 v1.14 c).

## 7. 미확인 [U]

- PB-MOM 장중 스냅샷 원천과 호출 예산(KIS 초당 한도·REST 페이서 8콜/초와의 공유).
- US: WS 20종목 제한(결정 e). **결정됨 10-12 23:5x**: 실계좌 KIS 키 2개를 모두 시세·데이터 전용으로 쓴다(`KisQuoteOnlyConfig`·`KIS_QUOTE_*` 계열, 주문 능력 없음). 33 이 두 번째 키 WS 세션으로 구독 칸을 늘린다(SB-42).
- CONFLUENCE 의 띠 병합 규칙(겹침 허용 폭 = ATR 배수)과 TF 근거 표기.
- 확인 커널 수치(되찾기 버퍼·거래량 절정 분위).
