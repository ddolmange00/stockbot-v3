# QUALITY-LIST-1020 — 근거 있는 상위 종목 리스트 · 섹터 종합 · 시장지도 개편

2026-10-20 정민님 결정을 구현 단위로 쪼갠 기획서. 진행 순서는 RUNNER-LOOP-1020(B·C·D) 뒤.

## 0. 원칙 (정민님 결정)

1. **리스트 = 회사 판정만.** 근거가 탄탄한 종목은 차트 자리와 무관하게 리스트에 올린다(넓게 확보).
2. **자리 판정 = 열 하나.** "지금 자리 / 곧 자리 / 아직"과 진입선까지 거리. 리스트에서 빼는 기준이 아니다.
3. **진입 = 기존 셋업.** 좋은 자리가 오면 셋업 탐지가 잡아 시나리오·진입으로 간다. 리스트가 진입을 결정하지 않는다.
4. **근거를 문장으로.** 점수 하나가 아니라 "왜 좋은 회사인지"를 수치와 출처가 달린 문장으로 남긴다(템플릿 문구 금지 — 실제 값으로).
5. **섹터별로 종합.** 섹터 강도 → 섹터 안 종목 순위 → 근거 → 자리 순으로 본다.
6. **측정 전 가중 0.** 새 근거 항목은 과거 시점 측정(한 달 전 시점에서 한 달 추적)으로 선별력이 확인된 것만 판정에 반영하고, 나머지는 표시만 한다.
7. **LLM 은 해석·설명만.** 공시·뉴스 요약과 근거 문장 다듬기에만 쓰고, 판정·선정·진입·수량에는 권한이 없다(AGENTS.md §3).
8. **기록.** 셋업이 발화하면 그 종목의 리스트 판정(A·B·C)을 함께 기록 → "근거 있는 종목의 셋업" 과 "그냥 셋업" 의 성과를 나눠 회고.

## 1. 이미 있는 재료 (재사용)

| 재료 | 위치 |
|---|---|
| 핵심 스크린(KR ~2,400 · US 순위) | `scripts/ops/data_jobs/core_screen.py`, `scripts/run_core_screen.py`, `rust/stock-analysis/src/us_core_screen.rs`, 분석 lake `core_screen`·`core_screen_rows`, forward 원장 `learning/core_screen_forward.json` |
| 업종·섹터 분류 | `state/kis_sector_master.json`, `config/atlas_taxonomy.v1.json`, `config/us_sic_sector.v1.json`, `surface_http/atlas/taxonomy.rs` |
| 업종·테마 ETF | `config/kr_sector_etfs.json`(TIGER 섹터 11), `config/theme_etfs.v1.json`(테마 17, 보유 바스켓), `scripts/ops/data_jobs/sector_etf_holdings.py`, `reference_etfs.py` |
| 공시 | DART 목록 폴(`dart_list_poll`), `semantic_disclosures.py`, `kr_events.py`, SEC(`rust/stock-filings`) |
| 컨센서스·투자의견 | `company_analysis.py`(KIS 투자의견·추정), `finnhub.py`(US) |
| 수급 | `investor_flow.py`(외국인·기관), `symbol_features`(프로그램), 신용·대차(`open_data.py` `ksd_slb`, `kofia`) |
| 공공데이터 키 | `DATA_GO_KR_*`/`CUSTOMS_*` 이름(`python/stockbot_io/providers/kr/datagokr.py`) — 키 값은 읽지 않음 |
| 관계망·섹터 회전 | `surface_http/atlas/graph.rs`, `rotation.rs`, `sector_rotation.rs` |
| 기업분석 리포트 | 분석 탭(`company_report.v1.json`) |
| 셋업·시나리오·지지저항 | 러너 `derive.rs`(SETUPS·ZONES·CONFLUENCE), `discovery.rs` |
| 후보 태그(기록용 표지) | `composition/candidate_tags.rs`(셋업 발화 때 표지 기록 경로) |

## 2. 새로 붙일 최근 데이터 (분기 재무보다 빠른 "지금 실적")

| 항목 | 원천 | 주기 | 저장(새 dataset) | 비고 |
|---|---|---|---|---|
| 품목·국가별 수출입 잠정치 | 관세청 수출입무역통계(공공데이터포털) | 매월 1·11·21일 | canonical `trade_flows.v1` (월·순 단위, HS 코드) | 기존 공공데이터 키 이름 사용. 섹터↔HS 코드 매핑 `config/sector_hs_map.v1.json` 신설 |
| 수주·공급계약 공시 정량화 | DART 단일판매·공급계약 공시 본문 | 공시 즉시(기존 폴) | analysis `order_wins.v1` (계약금액, 최근 매출 대비 %, 기간, 상대방) | 공시 본문 표에서 숫자 추출(코드), 요약 문장만 LLM |
| 컨센서스 변화 | KIS 투자의견·추정(기존 수집) | 매일 | analysis `consensus_revisions.v1` (4주 영업이익 추정 상향·하향 비율, 목표가 변화) | 매일 스냅샷 → 변화율(PIT 유지) |
| 업황 대리지표 | D램·낸드 현물가, SCFI·BDI 운임, 원자재 | 매일/매주 | features `industry_proxies.v1` | 무료·약관 허용 원천만(약관 확인 후 착수, data-source-terms 규칙) |
| 섹터 ETF 실시간 강도 | KIS 시세(D 작업) | 장중 1분 | `sector_index_snap` 확장 | RUNNER-LOOP-1020 D1·D2 결과를 그대로 씀 |

## 3. 판정 엔진 (장전 일괄, 매일 08:00 KR · 21:30 US)

새 모듈 `rust/stock-analysis/src/quality_list.rs` + 작업 `scripts/ops/data_jobs/quality_list.py`(실행 래퍼). 결과 = 분석 lake `quality_list.v1`(market, date 파티션).

### 3-1. 섹터 판단 (섹터 행)
- 입력: 섹터 ETF 상대강도(5·20일), 업황 대리지표 방향, 해당 섹터 HS 품목 수출 증가율, 섹터 자금 흐름(외국인·기관 섹터 합).
- 출력: `strength` = STRONG / NEUTRAL / WEAK, `evidence[]` = 수치 달린 문장(예: "D램 현물가 3주 연속 상승(+7.2%) · 10월 1~10일 반도체 수출 +18% · ETF 20일 강도 상위 10%").
- 규칙 버전 `QL_SECTOR_RULE` — 바꾸면 버전 올림.

### 3-2. 회사 판정 (종목 행)
- 대상: 핵심 스크린 상위(KR 상위 300·US 상위 500) ∪ STRONG 섹터 소속 종목.
- 근거 항목(각 ○ / △ / × / 자료없음, 자료없음은 사유 코드):
  1. 실적 모멘텀 — 컨센서스 4주 상향 비율, 잠정실적 서프라이즈
  2. 수주 — 최근 90일 수주 합계 / 최근 매출
  3. 수출 — 주력 품목 수출 증가율(섹터 매핑)
  4. 수급 — 외국인·기관 20일 순매수, 공매도·대차 감소
  5. 섹터 안 위치 — 섹터 안 시총·실적 순위(대장 / 2·3등 / 그 외)
  6. 위험(감점) — 유상증자·CB·BW, 최대주주 매도, 관리·투자주의, 감사의견
- `grade` = A / B / C: 측정 전에는 "○ 개수 + 위험 없음"의 단순 규칙으로 두고 **표시용**, 측정으로 선별력 확인된 항목만 가중 규칙에 넣는다(§6).
- `evidence[]` 3줄: 수치·출처·날짜가 달린 문장. LLM 은 공시 본문 요약에만.

### 3-3. 자리 열 (리스트에서 빼지 않음)
- 러너가 이미 아는 값 재사용: 그 종목의 셋업·시나리오가 있으면 진입선까지 거리, 없으면 지지·저항대 기준 거리.
- `spot` = NOW(진입선 ±1 ATR 안) / SOON(±3 ATR) / NOT_YET, `spot_distance_atr`.
- 장중에는 리스트 종목만 실시간 갱신(데스크 요청 시) — 전 종목 갱신 없음.

## 4. 봇 연결 (판단 권한 없음, 기록만)
1. 러너 장전 단계가 `quality_list.v1` 을 읽어 종목별 `QUALITY.GRADE` 사실로 둔다(가중 0, `candidate_tags.rs` 와 같은 기록 경로).
2. 셋업 발화·시나리오 생성 시 그 종목 판정·근거 id 를 후보 기록에 태그.
3. 매매 회고에 "회사 판정 / 자리 판정" 두 축으로 결과를 나눠 집계.
4. 측정(§6)으로 판정이 선별력을 보이면, 그때 점수(등급 단계 사이징 등)에 넣는 안을 따로 올린다(정민님 승인 사항).

## 5. 화면 (시장지도 · 브리핑 · 탐색)

| 화면 | 바뀌는 것 | 파일 |
|---|---|---|
| 시장지도 1단 | 섹터 타일: 크기 = 시총, 색 = ETF 변동성 감안 강도(D2), 타일 누르면 섹터 근거 문장 | `ui/desk/src/lib/pages/atlas/MapTab.svelte`, `atlas/treemap/*`, 서버 `surface_http/atlas/intraday.rs`·`tree.rs` |
| 시장지도 2단 | 섹터 펼침: 종목 판정 A·B·C, 근거 아이콘(실적·수주·수출·수급·위험), 자리 열. 이때만 그 섹터 종목 실시간 요청 | 같은 파일 + 새 응답 `ui.quality_list.v1`(서버 `surface_http/atlas/quality.rs` 신설) |
| 시장지도 3단 | 종목: 근거 상세(공시 원문 링크·수출 수치·컨센서스 변화), 시나리오 가격선 차트, 봇 현재 상태 | `AtlasItemDrawer.svelte`, `InfoCard.svelte` |
| 브리핑 | 맨 위: 강한 섹터 3개 + 섹터별 상위 후보 2~3개 + 자리 | `pages/brief/zones/MapZone.svelte`, `CandidateZone.svelte`, 서버 `briefing.rs` |
| 탐색 | "근거 리스트" 탭: 섹터별 그룹, 정렬 = 판정 → 자리, 필터 = 섹터·판정·자리 | `pages/discover/DiscoverPage.svelte`(+ 새 탭), 서버 `surface_http/discover.rs` |

화면은 서버 계약의 표시만 한다(UI 가 점수·판정을 만들지 않음). 없는 값은 사유 코드로 표기.

## 6. 측정 (판정 반영 전 필수)
- 과거 각 날짜에 그 날 알 수 있던 데이터만으로 리스트를 재구성(PIT) → 그 뒤 20거래일 성과를 섹터·항목별로 집계.
- 기존 `core_screen_forward` 원장 방식 재사용, 새 원장 `learning/quality_list_forward.v1`.
- 기준: 항목 ○ 군 vs × 군의 20일 초과수익·승률 차이, 표본 수. 효과 없는 항목은 표시만.
- 결과는 정민님께 숫자로 보고 후 가중 반영.

## 7. 작업 순서 · 예상

| # | 작업 | 산출 | 예상 |
|---|---|---|---|
| 0 | RUNNER-LOOP-1020 B·C 설치, D(업종 ETF·변동성 강도·시장지도 전 종목 스윕 제거) | 섹터 강도 토대 | (RUNNER-LOOP 일정) |
| 1 | 섹터↔HS 매핑 + 관세청 수출입 수집기 | `trade_flows.v1` | 3 h |
| 2 | 수주 공시 정량화 | `order_wins.v1` | 3 h |
| 3 | 컨센서스 변화 스냅샷 | `consensus_revisions.v1` | 2 h |
| 4 | 업황 대리지표(약관 확인 후) | `industry_proxies.v1` | 2–3 h |
| 5 | 판정 엔진 `quality_list.rs` + 작업 등록(장전) | `quality_list.v1` | 5 h |
| 6 | 서버 응답 `ui.quality_list.v1` + 시장지도 3단·브리핑·탐색 탭 | 화면 | 6 h |
| 7 | 러너 기록 연결(가중 0) + 회고 두 축 | 태그·회고 | 2 h |
| 8 | 과거 시점 측정 + 보고 | 측정 원장·보고 | 3 h |

합계 약 26–27 h(0 제외). 각 단계 끝에 그 단계 시험만, 화면은 마지막에 실제 데스크로 확인.

## 8. 결정 대기
- 업황 대리지표 원천(무료·약관 허용 목록) 확정 — 조사 후 목록으로 올림.
- 대상 범위(KR 상위 300 · US 상위 500)가 맞는지.
- 판정 가중 반영은 §6 측정 보고 뒤 정민님 승인.
