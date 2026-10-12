# 브리핑 개편 설계 메모 — 국장·미장 분리, 섹터 강도 → 시장 지도(장중) (2026-10-12)

- 요청: 정민님 14:4x 발언(원문은 리드 46 이 `docs/research/2026-10-05-owner-decisions.md` 에 적음) → 46(=97) → 5a(40).
- 상태: **설계 메모 — 승인 전. 코드 없음.** 코드는 메모 승인 뒤, 설치는 다음 릴리스.
- 근거 범위: 코드 읽기(파일:줄)와 운영 파일 읽기 전용 확인. 아래 '실측 필요'로 적은 것은 아직 재지 않았다.
- 2a(b6) 조사 두 건(환율 주기, 국장 섹터 블록)을 포함한다. 줄 번호는 5a 가 다시 열어 확인했다.

## 0. 결론

1. **통합 탭을 없앤다.** 국장·미장 두 탭만 둔다. 같은 칸 이름이라도 탭마다 그 시장 원천만 읽는다. 기본 탭은 백엔드 세션(ui.market_session.v1)으로 고른다.
   - 지금 기본값은 `'all'` 이다(`ui/desk/src/lib/router.svelte.ts:153`).
2. **'섹터 강도' 칸을 시장 지도로 바꾼다.** 섹터 → 분야 → 종목 계층, 관계선, 장중 등락을 보인다.
   - 장중 등락은 지금 **원천이 없다**. 백엔드 생산자와 계약을 먼저 만든다. UI 는 그리기만 한다(§3).
3. **국장 섹터 RS 묶음은 지운다.** 퇴역 생산자(STR-25)의 동결본이고, 서버는 이미 `sectors: null` 을 낸다(§1.4).
4. **atlas 첫 계산 비용은 브리핑 첫 화면 경로에 넣지 않는다.**
   - 브리핑 지도는 틱마다 미리 만든 토픽만 읽는다.
   - 회전(rotation)은 트리가 다시 만들어질 때 기본 몸체를 미리 계산해 둔다(§4).
5. **USD/KRW 를 야간 축에서 떼어 독립 축으로 만든다.** 국장 장중에도 갱신하고, 원천에 전일 종가가 있으면 등락을 싣는다(§1.3).
6. **KOSPI '값 없음' 문구를 읽기 쉽게 바꾼다.** 가드(0.5 %p)는 그대로 둔다(§5.3).

## 1. 실측 — 지금 장중에 들어오는 것

### 1.1 종목 단위 시세 — 전 종목 원천 없음

| 원천 | 근거 | 대상 | 한도 | 신선도 | 지금 가동 |
|---|---|---|---|---|---|
| KIS WS 체결·호가 (수집기 stock-stream) | `rust/stock-stream/src/collector.rs` 시장 창마다 세션 1개(`:1346`) | HOT 집합: 보유·주문·진입 대기·근접 후보·데스크가 연 종목 | 구독 40건(`rust/stock-feed/src/alloc.rs:83`) — 공식 계약에서 확인한 값이 아니라 KIS 샘플 클라이언트 값(`:76-82`). 종목당 2건(체결+호가) → **시장당 20종목** | 초 단위 | 가동. 아래 주의 참고 |
| REST 분봉 테이프 `--rest-tape` | `rust/stock-stream/src/tape.rs` | 수요 종목 전부. 전 유니버스 아님 | 종목당 분당 1콜, 프로세스 페이서 8/s(`rest.rs:53`) | 분 마감 + 3 s | **꺼짐**. 단독 수집기 스크립트가 플래그를 뺌(`scripts/ops/collector_standalone.py:78`) |
| 데스크 live watch `live_view.v2.sqlite` | `live/watch.rs`, `live/demand.rs:47` | 데스크에서 연 종목 | 최대 6 | 2 s / 호가 5 s | 가동 |
| 장 마감 뒤 M1 백필 | `minute-kr-daily.cmd`, `minute-us.cmd` | KR 거래대금 상위 4,000, US 500 | — | 마감 뒤 | 예약 |

**주의 (운영 사실, 설계 문제는 아님).**
- `C:\stock\state\hot_demand.v1.json` 은 10-04 이후 갱신되지 않았다. 러너가 내려가 있기 때문이다.
- 그래서 수집기는 `DEMAND_STALE` 상태이고, 동점 정렬 끝에 종목코드 순 첫 20종목을 구독하고 있다.
- Shadow 러너가 서면 수요 파일이 새로 써진다.
- 정책상 HOT 은 "후보 대기·보유·주문만, 전 유니버스 금지"다.

**전 종목 장중 스냅숏 API 는 프로브만 있다.**
- `intstock-multprice` `FHKST11300006`(1콜 30종목)은 `scripts/probe_kis_call_latency.py:32` 에만 있다. 실측 결과 기록은 확인하지 못했다.
- 등락률·거래량 순위 API 도 프로브 스크립트에만 있다.

### 1.2 섹터·지수 단위 — 있는 것

| 원천 | 근거 | 대상 | 신선도 | 가는 곳 |
|---|---|---|---|---|
| KIS 업종 일괄 `FHPUP02140000` | `stockbot/markets/kr/sources/kis_index_realtime.py:142-164, 375` | **코스피 업종 38행.** 응답 `output2` 는 ISCD 와 무관하게 코스피 업종만 싣는다(`:318-320`). 코스닥 업종 행은 없다 | 세션 중 60 s TTL | `data/observe/desk_sections.sqlite` → Rust `desk_projection` (lake 아님) |
| KIS 지수 `FHPUP02100000` | `python/stockbot_io/providers/kr/kis_market_context.py:9-12, 52` | KOSPI(0001)·KOSDAQ(1001) 현재 지수, 상승·하락·보합·상한·하한 종목 수, VKOSPI | 5분, 09:01–15:40 | lake `features market=KR/scope=MARKET` |
| KIS 해외 `HHDFS00000300` | `stockbot/markets/us/sources/kis_us_realtime.py:289` | SPY·QQQ·DIA + SPDR 섹터 ETF 11 | 지수 60 s, 섹터 300 s | `desk_sections.sqlite` |

### 1.3 환율 — 국장 장중 30분 주기 (2a 조사, 5a 재확인)

- USD/KRW·야간선물·perp·야간 심리는 모두 `kr_night_live` 한 축이다.
  - 이 축의 '열린 세션'은 국장이 닫혀 있을 때다: `stockbot/surface/desk_sections/build.py:110` `AxisRule(live_axes._KR_NIGHT_TTL_SEC, lambda now: not _kr_open(now))`.
  - 국장 정규장 동안은 `_live_ttl_sec` 가 `max(base, 1800)` = 30분이 된다(`live_axes.py:86, 105-107`).
- '등락 —'은 이 축이 환율 수준만 싣기 때문이다(`live_axes.py:682-716` 의 blank_reason).
- **설계:**
  - USD/KRW 를 독립 축 `fx_live` 로 뗀다. 국장·미장 어느 세션이든 base TTL 로 갱신한다.
  - 원천(night_market 의 Yahoo 차트)에 전일 종가 필드가 있으면 등락을 싣는다. **실측 필요:** 원천 필드를 아직 확인하지 않았다.
  - 없으면 '등락 —' 과 사유를 그대로 둔다.

### 1.4 국장 '섹터 강도' — 퇴역 생산자의 동결본 (2a 조사, 5a 재확인)

- 서버는 `sector_rs` 동결 섹션의 상태만 싣는다(`rust/stock-host/src/surface_http/briefing.rs:1070-1093`).
  - `sectors: null`, `blank_reason = KR_SECTOR_RS_RETIRED`.
  - 문구: "러너 등급의 섹터 축은 표면이 읽을 산출물로 내보내지 않음".
- 그런데 화면은 계속 칸을 잡는다.
  - `ui/desk/src/lib/pages/brief/board.ts:21` 은 C 칸 모델 `ui.sector_flow.v1 kr_rs · us_sectors` 를 그대로 둔다.
  - `board.ts:128-135` 는 국장이면 'RS 25섹터' 골격 25행을 늘 그린다.
  - `plan/UI.md:1146` 도 아직 25섹터를 적고 있다.

### 1.5 백엔드 섹터 집계 — 장중 값 없음

- atlas 트리·회전은 **완료 D1 종가만** 쓴다. PIT ≤ 빌드 시각, HEALTHY, 최신 리비전만 읽는다(`surface_http/atlas/lake.rs:1-34`).
- atlas 는 스스로 계약 공백을 적어 둔다(`surface_http/atlas.rs:101-112`):
  - `day_change`: "전 종목 등락을 내는 생산자가 없음"
  - `business_relations`
  - `market_transmission`
  - `theme_exposure`
  - `instrument_capability`
- 분류표 `config/atlas_taxonomy.v1.json` 의 상태와 크기:
  - `review.state = PROPOSED`(검토 전 초안). 섹터 12, KR 분야 26.
  - **KR 분야 = KIS 업종 코드 묶음**: 46코드, 코스피 24 + 코스닥 22. 예: `KR:ELEC` = 0013 + 1028.
  - 미장 분야 = NASDAQ screener `sector|industry`. 섹터 ↔ SPDR ETF 11 + TIGER 200 섹터 ETF 11 매핑(`fund_sectors`).

## 2. 통합 제거 — 국장·미장 전용 구성

**지금 '통합'이 쓰이는 곳**
- 머리줄 선택 `[통합 · 국장 · 미장]`(`BriefHeader.svelte:10-14`), 기본값 `'all'`(`router.svelte.ts:153`).
- 세션 요약 `session_briefs` 의 `ALL × PRE/INTRADAY/CLOSE`: `rust/stock-host/src/surface_http/session_briefs.rs`. 원본은 `scripts/ops/data_jobs/market_brief.py` → `stockbot/analysis/session_brief.py:246-258`.
- 섹터 칸이 두 시장 상위 10을 겹쳐 그리는 분기(`zones/SectorZone.svelte:29-31`).
- 토픽 모델은 한 응답에 두 시장을 `market` 태그로 함께 싣고 화면이 거른다(`plan/UI.md:1134`). 이 구조는 유지한다. 통합 화면만 없어진다.

**바꾸는 것**
- `BriefMarket = 'KR' | 'US'` 로 줄인다.
- 기본 탭은 ui.market_session.v1 로 고른다.
  - 국장 PRE_OPEN·OPEN_AUCTION·REGULAR·CLOSE_AUCTION·AFTER_HOURS → 국장.
  - 국장 CLOSED 이고 미장 PRE_OPEN·REGULAR·AFTER_HOURS → 미장.
  - 그 밖 → 마지막으로 고른 탭. 그런 탭이 없으면 국장.
  - `board.ts:boardBasis` 의 매핑 표를 그대로 쓴다. 시계로 추정하지 않는다.
- 주소 `?m=all` 은 위 규칙의 탭으로 바꿔 보낸다. 옛 링크가 깨지지 않게 하려는 것이다.
- `session_briefs` 의 ALL 생산을 멈춘다. 이미 있는 ALL 파일은 지우지 않는다(데이터 삭제는 승인 대상). 서버가 읽지 않기만 한다.
- 각 탭은 그 시장 전용 칸만 갖는다(§5 구성안).
  - 시장마다 칸 구성 자체가 다르다. 미장에는 수급 칸이 없고, 장전 야간·외부 칸은 국장에만 있다.

## 3. 시장 지도(장중) — 원천과 계약

### 3.1 원칙
- 섹터·분야·종목의 장중 등락, 상승·하락 수, 기여도는 **백엔드가 계산해 계약으로 낸다.**
- UI 는 점수·등급·추천을 만들지 않는다. 데스크는 봇과 같은 원천·같은 계산 함수를 쓴다(2026-09-21, 09-28 원칙).
- 없는 값은 칸에 backend contract gap 으로 적는다. 0 으로 그리지 않는다.

### 3.2 원천 안 — 시장별

**국장 A — 분야 단위 (싸고 바로 가능)**
- atlas KR 분야가 KIS 업종 코드 묶음이라, 업종지수 현재가가 곧 분야의 장중 등락이다.
  - 코스피 24코드는 이미 오는 `FHPUP02140000` 38행에 들어 있다.
  - 코스닥 22코드는 일괄 응답에 없다. 코드별 `FHPUP02100000` 이 필요하다.
- 22콜을 60 s 마다 돌리면 약 0.4 콜/s 다. 46코드 전부를 코드별로 돌려도 약 0.8 콜/s 다.
- 덤으로 업종별 상승·하락·상한·하한 종목 수가 붙는다.
- **실측 필요:** 업종 코드(예 1028)를 `FHPUP02100000` 에 넣었을 때 같은 필드가 오는지. 실측된 것은 0001·1001 뿐이다. 프로브 1회로 확인한다.
- 섹터 등락 = 분야 등락의 가중 평균이다.
  - 가중치는 전일 종가 시점 분야 시총이다. atlas 의 PIT 시총(`atlas/caps.rs`)과 같은 원천을 쓴다.
  - 규칙 이름과 버전을 계약에 싣는다.

**국장 B — 종목 단위 (지도의 종목 점까지)**
- `intstock-multprice` 30종목/콜로 KR 약 2,500종목을 훑으면 약 84콜이다. 1분 주기면 약 1.4 콜/s.
- KIS 앱 키 예산은 키당 20/s 다(`rest.rs:50-52` 주석, [U]). 수집기 8/s 에 Python 데이터 작업 약 14/s 가 겹치면 이미 한도를 넘는다.
- 그래서 B 는 둘 중 하나가 필요하다(정민님 결정 ①).
  - 주기를 분 단위보다 길게 잡는다.
  - 시세 전용 키(`KIS_QUOTE_*`, 계좌 필드 없는 `KisQuoteOnlyConfig`)를 하나 더 둬 예산을 나눈다.
- **실측 필요:** 프로브 결과 기록이 없다. 1콜 지연과 30종목 응답 필드를 확인한다.
- B 가 서면 atlas 의 `day_change` 공백이 메워진다. 분야·섹터 등락도 구성 종목에서 직접 계산할 수 있다.
  - A 와 B 의 차이는 '지수 산식 vs atlas 구성'이다. 하나만 정본으로 정하고(결정 ②), 다른 하나는 대조용으로 둔다.

**미장**
- 섹터 단위는 이미 있다. SPDR 섹터 ETF 11개, TTL 300 s → 60 s 로 줄일 수 있다.
- 분야(NASDAQ industry)·종목 단위 장중 원천은 없다.
  - KIS 해외 시세는 종목당 1콜이다. 2,473종목 × 1콜은 8/s 로 약 5분이 걸려 분 단위가 안 된다.
- 안:
  - (a) 분야마다 시총 상위 N(예: 300종목 = 8/s 로 약 40 s)만 훑고, 계약에 커버리지(시총 비중)를 싣는다.
  - (b) 분야·종목 장중 = 계약 공백으로 두고 섹터 ETF 만 장중으로 그린다.
  - 결정 ③.

### 3.3 저장과 생산자
- 수집: 장중 스냅숏은 Rust 쪽이다.
  - stock-stream 의 REST 경로(이미 페이서·토큰·재시도가 있다) 또는 새 데이터 작업으로 받는다.
  - **열 지향**으로 쌓는다: lake 분봉 또는 HOT 세대. 개별 JSON 금지.
  - 소스·as-of·available_at 을 붙인다.
- 계산: `ui.atlas_intraday.v1`(가칭)을 Rust surface 가 낸다. atlas 인덱스는 이미 메모리에 있다. 틱마다 입력이 바뀐 때만 다시 만든다(`ui.market_map.v1` 과 같은 방식, `atlas.rs:1254-1267`).

### 3.4 계약 초안 `ui.atlas_intraday.v1` (시장별)

| 필드 | 뜻 |
|---|---|
| `market`, `session_state` | 거래소 달력 상태. 정규장 밖이면 `status = NOT_READY` 와 사유 |
| `as_of`, `source{kind: SECTOR_INDEX\|CONSTITUENTS\|ETF, tr, cadence_s}`, `rule` | 원천과 집계 규칙 버전 |
| `nodes[]`: `level`(SECTOR/FIELD/STOCK), `id`, `change_pct`(전일 종가 대비), `advancers`/`decliners`/`limit_up`/`limit_down`, `coverage_bp`(값이 있는 구성 시총 비중), `contribution_bp`(상위 노드 등락에 대한 기여), `stale`(나이 초과) | 노드별 값. 없는 값은 `null` + `gap` 사유 |
| `movers[]` | 분야별 등락 상위·하위 종목. 종목 단위 원천이 있을 때만 |
| `gaps[]` | atlas 와 같은 형식의 계약 공백 |

- 관계선은 기존 `ui.sector_graph.v1` 과 `ui.relationship_graph.v1` 을 그대로 쓴다.
  - US 공급망은 SEC 10-K 추출본뿐이다. KR DART 관계 생산자는 atlas 에 아직 배선되지 않았다(kr-relations 브랜치 WIP).
- 분류표가 `PROPOSED` 인 동안 화면에는 '검토 전 초안' 표지를 둔다. 계약에 `taxonomy_review` 를 싣는다.

## 4. atlas 첫 방문 비용 — 브리핑 첫 화면에 넣으면

**현재 비용**
- SB-20 원장(`control/tasks/stockbot-v3.jsonl:20`, c2 진행 중): 데스크 perf-gate 1440 atlas 첫 방문 `switch_cold` 1,044 ms(한도 600). 390 화면은 cold 103 ms, warm 51 ms.
- 서버 회전 첫 계산 ≈ 0.5 s 는 46 이 전한 c2 측정이다. 문서 기록은 찾지 못했다. 원인은 원장에도 '추정(미확인)'이다.

**왜 차갑나 (코드)**
- `ui.rs_rotation.v1` 은 **첫 요청 때 계산**한다(`surface_http/server.rs:846-894`). 최근 16개 몸체를 캐시한다(`atlas/rotation.rs:882-981`).
- 캐시 키에 트리 등 인덱스 부품의 정체가 들어간다. 그래서 트리가 다시 만들어질 때마다 전부 식는다.
  - 트리를 다시 만드는 계기: 첫 틱, 마스터, lake, 선언 파일, 시총, `pending_pit_ns`(`atlas.rs:1188-1194`). 하루 한 번보다 자주 식을 수 있다.
- 미리 계산하는 경로(워머)는 없다.
- 화면 쪽: 흐름 지도의 기본 기준이 `'rotation'` 이다(`pages/atlas/flow/state.svelte.ts:23`). 그래서 첫 방문마다 `parent=MARKET&limit=40` 요청 1건이 나간다(`FlowMap.svelte:128-141`).

**브리핑에 그대로 넣으면**
- 브리핑은 데스크 첫 화면이다. 트리가 다시 만들어진 뒤 첫 진입마다 서버 계산(≈0.5 s)과 화면 cold 경로가 첫 화면에 얹힌다.
- 그러면 브리핑 perf-gate(전환 600 ms·long task)를 깰 공산이 크다. 추정이고, 측정은 리드 슬롯에서 한다.

**안**
1. **브리핑 지도는 회전을 부르지 않는다.**
   - 읽는 것: 틱마다 만든 `ui.market_map.v1`, `ui.sector_graph.v1` 과 새 `ui.atlas_intraday.v1`. 셋 다 WS 토픽이고 요청 경로 계산 0.
   - 회전 꼬리는 '지도 열기' 링크 뒤(atlas 페이지)에만 둔다.
2. **워머.** 트리를 새로 만든 직후 배경 작업이 기본 몸체를 계산해 캐시에 넣는다.
   - 기본 몸체 = KR·US × `parent=MARKET` × 화면 기본 `days`·`limit=40`.
   - 요청 경로 코드는 그대로다(캐시 적중). 몸체 4개 × 15–30 KB(`plan/UI.md` §21.3 예산)라 메모리는 무시할 수준이다.
   - 계산 시간이 틱을 막지 않게 별도 작업으로 돌린다.
3. **SB-20 원인 측정이 먼저다(c2).**
   - 서버 계산이 원인이면 2 가 처치다.
   - 화면 cold 경로(캔버스 장면 구성)가 원인이면 2 로는 안 풀린다. 1 이 브리핑을 지킨다.
4. 화면 cold 경로가 원인일 때 덧붙일 수 있는 것: 브리핑 지도는 첫 그림을 서버 좌표로 바로 그리고, 꼬리·재생은 지연 로드한다.

## 5. 화면 구성안

**공통 규칙 (기존 데스크 규칙)**
- 요약 맨 위. 무채색. 박스 금지. 영문 표지(eyebrow) 금지. 홍보·안내 문구 금지. 말줄임 금지.
- 결측은 값 옆 작은 표식. 사유는 툴팁에.
- 시장 × 시점(장전·장중·장마감) 특화 요약. 세션은 백엔드 값으로만 정한다.

### 5.1 국장 탭 (위 → 아래)
1. **세션 요약** (KR × 장전/장중/장마감) + 기준 한 줄(BriefBasis).
2. **시장 줄**: KOSPI·KOSDAQ 현재·등락, 상승·하락·상한·하한 수, VKOSPI, 국장 공탐, **USD/KRW(독립 축, 장중 갱신·등락)**.
   - 장전: K200 야간선물·perp 를 앞에. 장중: 지수·폭을 앞에.
   - 같은 줄 오른쪽에 **수급**(투자자별, 국장 원천만 — 2026-09-27 "국장은 시장과 수급을 한 줄에").
3. **시장 지도(국장)** — '섹터 강도' 자리.
   - 섹터 12 → 분야 26 → 종목. 장중 등락은 `ui.atlas_intraday.v1`, 관계선은 `ui.sector_graph.v1`.
   - 클릭하면 선택하고 정보만 보인다(재중심 금지).
   - '지도 열기'는 atlas 페이지로 간다.
   - 종목 단위 원천(§3.2 B)이 서기 전에는 분야 등락만 칠하고, 종목 점은 전일 기준(D1)임을 표지로 밝힌다.
4. **보유 · 후보** (국장 계좌·국장 후보만).
5. **일정·핵심 이벤트** (국장 달력) · **시가 갭 예보**(장전에만 펼침) · **야간·외부**(장전에만 펼침. 미장 마감·야간선물).

### 5.2 미장 탭
1. **세션 요약** (US × 프리/정규/애프터·마감) + 기준 한 줄.
2. **시장 줄**: SPY·QQQ·DIA, ES·NQ, VIX, 미장 공탐지수.
   - 미장 투자자 수급 칸은 두지 않는다(원천 없음, `briefing.rs` `us_flows: null`).
3. **시장 지도(미장)**: 섹터 11(SPDR ETF 장중) → 분야(NASDAQ industry) → 종목.
   - 분야·종목 장중은 §3.2 미장 안(a 커버리지 표기 / b 계약 공백)대로.
4. **보유 · 후보** (미장).
5. **일정·핵심 이벤트** (미장 달력: FOMC·지표·실적).

### 5.3 KOSPI '값 없음' 문구 (46 지시, 원인은 2a 가 가림)
- 등락률 타당성 가드(`kis_index_realtime.py:447~`, 0.5 %p)가 막은 경우다.
- 표식은 그대로 두고 툴팁 문구만 바꾼다. 예: "실시간 등락률 기준이 일봉과 다름 — 원값 −3.62 %".
- 가드는 무디게 하지 않는다. 원값은 원천이 준 값 그대로 싣는다(계약에 `raw_change_pct` 와 사유 코드).

## 6. 없애는 것 · 바꾸는 파일 (승인 뒤 작업 목록)
- 화면:
  - `BriefHeader.svelte`(통합 제거), `router.svelte.ts`(BriefMarket·기본 탭·`?m=all` 이동).
  - `board.ts`(C 칸 모델·`sectorGroups`·`SECTOR_SHAPE.KR` 제거, 지도 칸으로).
  - `zones/SectorZone.svelte` → 지도 칸. `sessionBrief.ts`(ALL 제거).
- 서버:
  - `briefing.rs` `sector_flow` 의 `kr_rs`: 계약에서 뺀다. 버전을 올리고 소비자를 확인한다.
  - `session_briefs.rs` 에서 ALL 을 읽지 않는다.
  - 새 `ui.atlas_intraday.v1`. 회전 워머(`server.rs`/`rotation.rs`).
- Python: `market_brief.py`·`session_brief.py` ALL 생산 중지. `build.py` 에 `fx_live` 축 분리.
- 명세: `plan/UI.md` §5.1(:252-291), §15(:1107-1160, 특히 :1146), §5.7.2(:576-578) 개정. 화면 명세 표를 먼저 쓰고 승인을 받는다.
- 검증:
  - 브리핑·atlas perf-gate(1440·390, cold/warm, long task).
  - 계약 골든. read-only 투영 점검(UI 에 새 숫자 계산이 없는지).

## 7. 정민님 결정이 필요한 것
1. 국장 종목 단위 장중(§3.2 B): 주기를 길게 잡을지, 시세 전용 키를 더해 REST 예산을 나눌지. 비밀·계좌 설정은 승인 대상이다.
2. 국장 분야·섹터 장중 등락의 정본: KIS 업종지수(A, 지수 산식)인가, atlas 구성 종목 집계(B)인가.
3. 미장 분야·종목 장중: 시총 상위 N + 커버리지 표기(a)인가, 섹터 ETF 만(b)인가.
4. 분류표 `atlas_taxonomy.v1` 검토(`PROPOSED` → `REVIEWED`): 지도가 브리핑 첫 화면에 오르면 초안 표지가 늘 보인다.

## 8. 실측 필요 목록 (코드 전에)
- `FHPUP02100000` 에 업종 코드(코스닥 22개)를 넣었을 때 응답 필드. 프로브 1회.
- `FHKST11300006` 30종목 1콜 지연·필드. 기존 프로브 스크립트를 재실행한다. 키가 필요하므로 예약 작업 방식으로 한다.
- night_market 환율 원천의 전일 종가 필드.
- SB-20 원인 분해(c2): 서버 회전 계산 vs 화면 cold 경로.

## 9. 결정(정민님 15:0x, 46 전달)과 KIS REST 예산

**결정**
- ① 국장 = 업종지수 46개 실시간 + 종목 1분 주기. 새 키 없음.
- ② 미장 = 섹터 ETF + 시총 상위 N 종목. 화면에 '상위 N 기준'을 표기한다.
- ④ 분류표 검토는 화면이 나온 뒤 46 이 묻는다. 그때까지 지도에 `PROPOSED` 표지.
- §7-2(국장 정본)는 따로 답이 없었다. ① 에 맞춰 기본값을 이렇게 둔다:
  - 분야 = KIS 업종지수(`source SECTOR_INDEX`).
  - 섹터 = 분야 등락의 전일 시총 가중 평균(규칙 이름·버전을 계약에 싣는다).
  - 종목 = 1분 스윕.
  - 구성 종목 집계는 같은 숫자에 두 원천을 섞지 않는다. 필요하면 별도 필드로 둔다.

**스윕이 쓰는 호출 (같은 시세 키, 국장·미장 세션은 겹치지 않음)**

| 계층 | 계산 | 초당 |
|---|---|---|
| 국장 종목 | `kis_sector_master` ST 2,719(코스피 914 · 코스닥 1,805) ÷ 30 = 91콜 / 60 s | 1.52 |
| 국장 업종 | 46코드 × 1콜 / 60 s (코드별 상승·하락 수 포함) | 0.77 |
| 국장 합 | | **≈ 2.3** |
| 미장 종목 | N = 240(분야마다 최소 3) + SPDR 섹터 ETF 11 = 251콜 / 60 s | **≈ 4.2** |

**같은 시간대의 다른 사용자**
- 상한과 실측을 따로 적는다. 20/s 와 14/s 는 `rest.rs:50-52` 주석의 [U] 값이다.
- 국장 정규장(09:00–15:30):
  - 수집기 REST: 상한 8/s. Shadow 에서 `--rest-tape` 가 켜지면 수요 종목마다 분당 1콜, 대략 1–2.5/s.
  - 데스크 live watch: 상한 3/s, 차트를 연 동안만.
  - `desk_sections`: 2분마다, 5–40 s 동안 몇 콜.
  - `market_context session`: 5분마다 약 2 s.
  - **investor_flow intraday**: 09:40·11:30·13:30·14:40, 798–802종목을 2.5–4분에 → 실측 약 3.3–5.5/s(10-12 로그).
  - company_analysis KR 12:10: 1–2.5분. kr_morning_chain 09:20–09:23.
- 미장 정규장(22:30–05:00 KST, 겨울 23:30–06:00): company_analysis US 21:40·01:30·05:40 회차가 약 9–45분 걸린다. 01:30 회차가 세션 안이다.

**판정**
- 실측 기준 최악 겹침 = 수집기 2.5 + live 3 + investor_flow 5.5 + 스윕 2.3 ≈ **13/s < 20.**
- 상한끼리 더하면 8 + 3 + 14 + 2.3 = 27 > 20. 그런데 스윕 전에도 이미 25 였다.
- 그래서 스윕은 자기 상한을 낮게 두고 큰 작업의 시간대를 피한다.
  - 스윕 페이서 상한 3/s(국장 2.3, 미장 4.2 → 미장은 cadence 를 90 s 로 늘려 2.8/s).
  - **조용한 창**: 수집기 `[collector]` 설정의 시간대 목록. 기본은 investor_flow 4회 −1 ~ +5분, company_analysis KR 12:09–12:14, kr_morning_chain 09:19–09:25, company_analysis US 01:29–02:15.
  - 조용한 창 안에서는 종목 계층을 3주기에 한 번만 돈다. 업종지수 계층은 그대로 돈다.
  - 안전망: 속도 거절(`EGW00201`)을 받으면 기존 `RATE_PENALTY` 로 30 s 동안 속도를 반으로 줄인다.
- [U] 수집기와 데이터 작업이 모두 `KIS_QUOTE_*` 를 먼저 쓴다(`stock-stream/src/config.rs:19-25`, producer view). 그래서 한 예산으로 본다.
  - env 를 읽지 않으므로 실제로 같은 키인지는 확인하지 않았다. 다르면 예산이 나뉘어 여유가 더 크다.
- **같은 키인지 env 를 읽지 않고 확인하는 법(46 요청)**
  - 토큰 캐시 파일 이름으로 본다. 이름은 `kis_token.<env>.<지문16>.json` 이고, 지문 = `sha256("<key>:<secret>")` 앞 16 hex(`stock-stream/src/rest.rs:110-118`). Python 클라이언트도 같은 규칙이다.
  - 수집기는 `--token-cache-dir data/state` 로 이 캐시를 쓴다. Python 시세 작업도 같은 폴더를 쓴다.
  - 그래서 `data/state/kis_token.prod.*.json` 의 파일 **이름과 mtime** 만 보면 된다. 내용은 열지 않는다.
  - 지금 갱신되는 지문이 하나뿐이면 같은 키다. 둘이면 각 프로세스의 토큰 발급 시각과 맞춰 본다.
  - 10-12 관측: 갱신 중인 prod 지문은 `2c9ef93e…` 하나다(09:10 갱신). 다른 하나 `7dab8713…` 는 09-25 이후 갱신이 없다. 따라서 **한 예산으로 보는 가정과 맞는다.**
  - 보고 항목: 스윕은 주기마다 `EGW00201`(속도 거절) 횟수를 `cycle.rate_limited` 에 싣는다. 수집기 health 의 sweep 계층과 `ui.atlas_intraday.v1` 의 source 에도 같은 수를 낸다.

## 10. 인터페이스 (구현 기준)

**흐름**: `stock-surface`(atlas) → `sweep_demand.v1.json` → `stock-stream` 스윕 → `live_sweep.v1.sqlite` → `stock-surface` → `ui.atlas_intraday.v1`.
- 데스크 live watch(`ui_demand.v1` → `live_view.v2`)와 같은 모양이다.
- 선정(어떤 종목·코드)은 atlas 를 가진 표면이 한다. 수집기는 시장 의미를 더하지 않는다(`stock-stream/src/lib.rs` 머리 원칙).
- 수집기의 "HOT 심볼만, 전 유니버스 금지"(ARCHITECTURE §STREAM)는 **WS 구독 슬롯**의 규칙이다. 스윕은 정민님 ① 로 새로 둔 **REST 표시 계층**이고, 러너 판단에 들어가지 않는다. 문서에 새 계층으로 적는다.

**`sweep_demand.v1.json`** (state dir, 원자 쓰기, 표면이 60 s 마다 갱신, 10분 리스)
- `schema`, `written_at_ns`, `expires_at_ns`.
- `markets[]`:
  - `market`, `cadence_s`.
  - `indices[]`: KR 업종 코드.
  - `instruments[]`: KR 종목코드 / US 심볼. US 거래소는 수집기의 `us_venues` 로 푼다.
  - `basis`: '시총 상위 240 · 분야마다 최소 3' 같은 표기 문장.
- 리스가 지나면 수집기는 스윕을 멈춘다. 데스크가 죽으면 호출도 멈춘다.

**`live_sweep.v1.sqlite`** (state dir, WAL, 쓰는 쪽은 수집기 하나)
- `cycle`: `id`, `market`, `tier`(INDEX/STOCK), `started_ns`, `finished_ns`, `asked`, `answered`, `failed`, `rate_limited`, `quiet`.
- `stock_latest`: PK `(market, code)`.
  - 컬럼: `cycle_id`, `received_ns`, `price_raw`, `change_pct_raw`, `prev_close_raw`, `volume`, `turnover`, `missing`.
  - KIS 값을 받은 그대로 문자열로 싣는다. 계산하지 않는다.
- `index_minute`: PK `(market, code, minute_ns)`.
  - 컬럼: `received_ns`, `value_raw`, `change_pct_raw`, `adv`, `dec`, `unch`, `limit_up`, `limit_down`.
  - 그날의 꼬리를 그릴 재료다. 보존은 2 거래일.
- **기록이 아니라 화면용 캐시다.** PIT 주장이 없고, lake 가 아니다. 과거 분봉 정본은 장 마감 뒤 M1 백필이다.

**필드 확정**: 프로브(§8) JSONL 이 오기 전에는 응답 필드를 관대하게 읽는다. 없는 필드는 행의 `missing` 에 이름으로 남긴다. 프로브 결과로 확정한다.
