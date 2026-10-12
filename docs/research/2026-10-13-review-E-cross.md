# 검수 E 교차 (데이터·사실·PIT) — 33, 1차 문서 전 (2026-10-13 03:xx)

> 1차는 af다. 1차 문서가 아직 없다.
> 방식:
> - 읽기 전용 검수 에이전트(safety-auditor)가 먼저 조사했다.
> - E-X1~E-X3은 33이 근거 줄을 코드에서 직접 열어 확인했다.
> - E-X4·E-X5는 에이전트 보고만 있고 미확인이다.
> 체크리스트 §2의 17(미래 정보), 18(unknown·stale 둔갑과 그 반대), 19(기준 섞임)를 봤다.

## 1. 결함

### E-X1 P1 — 결측(MISSING) 일봉 세션이 D1 창 안에 표시 없는 구멍이 된다 (체크 18)

**근거 (확인)**
- `composition/lake_daily.rs:126-127`: "A `MISSING` or uncovered session changes nothing: the capability ages from the last bar". 행이 없을 뿐 아무 표시도 남지 않는다.
- `composition/bars.rs:887-938` `bars(n)`: 세션 연속성은 보지 않는다. 끝에서 n개를 그대로 준다(`Ok(&readable[have - n..])`).
- 대조: 거부된(refused) 세션은 `bars.rs:1038-1056` `readable`이 그 세션 이전 이력을 통째로 읽지 않는다. 창이 구멍을 건너지 않게 하려는 설계다.
  - 같은 구멍이 MISSING에서는 아무 표시 없이 생긴다. 두 경로가 서로 맞지 않는다.

**무엇이 잘못되나**
- 20세션 창 안에 MISSING 하루가 있다고 하자. 그러면 `bars(20)`은 21세션에 걸친 20개 봉을 정상으로 준다.
- 그 결과 다음 값이 하루 어긋난 창으로 계산되어 scan으로 들어간다:
  - 20일 평균 거래량;
  - ATR;
  - 구조 레벨·스윙 저점.

**미확인**
- 실제 lake에서 MISSING이 얼마나 자주 남는지. 데이터 완전성 작업이 메우는지도 보지 않았다.
- bars.v1에서 옮겨 온 구간은 모든 비거래일이 UNCOVERED라 같은 기준을 그대로 쓸 수 없다(에이전트 보고).

**고침 제안**
- (a) 백필의 MISSING (종목, 세션)을 BarStore에 '구멍'으로 기록한다. 거부와 같은 길이고, 사유만 따로 둔다. 또는
- (b) `bars()`에서 D1 창 첫 봉~끝 봉 사이 달력 세션 수가 n과 같은지 본다.
- NO_TRADE(정지)는 `cover`가 처리하므로 구멍으로 세지 않는다.

**시험**: `d1_window_spanning_a_missing_session_is_not_ready`, `a_no_trade_session_is_not_a_gap`.

### E-X2 P1 — RVOL 기준선(20세션 평균 정규장 거래량)이 액면분할·병합을 넘어 주식 수 기준이 섞인다 (체크 19)

**근거 (확인)**
- `composition/regular_sessions.rs:250-294` `rvol_baseline`: 지난 20세션의 원 `volume`을 그대로 합해 평균한다.
- 이 파일에는 계수·기준 보정 코드가 없다. `factor|basis|split|corporate` 검색 결과는 모듈 문서의 'basis'(같은 정규장 기준) 뜻뿐이다.
- 이 값이 보정 없이 그대로 넘어간다:
  - `runner.rs:5237-5239`가 그대로 넘기고;
  - `derive.rs:519-533` `from_readings`가 그대로 `BaselineTerms::Ready`로 받는다.
- D1 레인은 수정주가 보정 뷰(`PriceBasisBook`)를 쓴다. 그래서 같은 종목 안에서 레인마다 기준이 다르다.

**무엇이 잘못되나**
- 1:10 분할 뒤 1~19세션 동안: 오늘 거래량(분할 뒤 주식 수)을 분할 전 주식 수가 섞인 기준선으로 나눈다. RVOL이 최대 약 10배 부풀어 거짓 확인이 된다.
- 5:1 병합 뒤: 약 0.2배가 되어 진입이 막힌다.
- KR X-1 하한은 금액 기준이라 대체로 영향이 없다(에이전트 보고, 미확인).

**고침 제안**
- 컷오프 시점에 알 수 있는 `PriceBasisBook` 계수로 행동일 이전 날의 거래량을 나눈다.
- 계수를 모르는 행동이 창 안에 있으면 `NotReady`로 둔다.
- 오늘 regvol(33)의 `kernel_volume`이 쓰는 방식(`basis.back_adjusted()`의 역수)과 같은 길로 맞춘다.

**시험**: `rvol_baseline_rebases_or_refuses_across_a_split_in_its_window`.

### E-X3 P2(SB-45) — 거부된 일봉 행 하나가 그 종목의 이전 이력 전체를 읽지 못하게 한다 (체크 18의 반대쪽)

**근거 (확인)**
- `bars.rs:1038-1056`: 가장 최근 거부 세션까지의 D1을 읽지 않는다.
- `lake_daily.rs:85-87`: 최신 revision이 거부되면 이전 revision이 변환되더라도 그 세션은 거부다.

**무엇이 잘못되나**
- 10세션 전 행 하나가 거부되면, 그 종목은 `warmup_bars`(예: 260)를 다시 채울 때까지 scan에서 MISSING이다.
- 의도된 보수적 설계다. 하지만 SB-45가 걱정한 '사소한 결손이 종목을 통째로 뺀다'에 해당한다.

**고침 제안**
- 최신 revision이 거부되고 그보다 이전 revision이 변환되면, 그것으로 물러서되 DEGRADED로 표시한다.
- 거부 사유는 운영 경보로 올린다.
- 판단은 SB-45 담당과 af.

**시험**: `a_refused_newer_revision_falls_back_to_the_older_converting_revision_degraded`.

**미확인**: 실제 빈도(`DAILY_BACKFILL_REFUSED` 로그).

### E-X4 P2 (미확인) — journal 재생 중 파생의 입력 가용 시각

- 재기동 때 일봉 이력은 `read_ns = now_ns.max(until_ns)`로 읽는다(`lake_daily.rs:1544-1549`, 에이전트 보고).
- 결정은 재생하지 않는다(runner 모듈 문서 Boot 3). 그래서 결정에 미래 정보는 없다.
- 남은 의문: 재생 시각 T의 뷰로 파생할 때 창 입력의 가용 시각이 T보다 늦을 수 있다. 이때 파생이 거부되는지, PIT 순서가 깨진 사실을 내는지 확인하지 못했다.
- 시험 후보: `journal_replay_after_a_restated_month_never_derives_with_inputs_after_the_view_instant`.

### E-X5 P2 (미확인) — 호가 소스가 섞일 때 신선도 기준

- `quotes.rs:7-12`, `32-35`(에이전트 보고): 가장 큰 `(ts_ns, revision)`을 고른다. 신선도 기준은 REST가 수신 시각, WS가 사건 시각이다.
- 소켓에서 REST로 넘어간 종목은 더 최근 REST 관측이 있어도 stale로 볼 수 있다.
- 실패해도 막는 쪽(진입 보류)이다. 선택 코드 본문은 읽지 않았다.

## 2. 맞다고 본 경로 (에이전트 보고, 33이 일부 확인)

- **거부 행 격리와 상위 revision 대체**: `lake_daily.rs:739-765` · `1133-1138` · `1717-1727`.
- **PIT 순서 위반은 거부하고 시각을 다시 찍지 않음**: `lake_daily.rs:915-941`.
- **장 마감 전에 커밋된 NO_TRADE 진술은 거부**: `lake_daily.rs:593-599`.
- **BarStore 입고 규칙**: HEALTHY/DEGRADED 외 품질 거부, revision 충돌 거부, PIT 검증(`bars.rs:767-842`).
- **부재를 0으로 바꾸지 않음**: `bars.rs:1105-1130`.
- **truth 판정**: 미래 수신은 Missing, 세션 시간 기준 stale, 시계 이상이면 Missing(`truth.rs:1971-2020`).
- **RVOL 부족은 NotReady**: `regular_sessions.rs:274-283`(33 확인), 기준선 0 이하는 None(`intraday.rs:551-557`).
- **정규장과 연장장 분리**: 연장장 분봉은 따로 저장(`tape.rs:67-86`). 15:30·16:00 동시호가는 정규 집계에서 제외(`volume_basis.rs:80-87`).
- **장중 시드**: 부팅일 이전이고 마감 뒤 커밋된 세션만, 문제 있는 종목-일은 통째 제외(`lake_intraday.rs:22-53`).
- **scan**: 워밍업·거부·입력 없음은 MISSING(UNFIT 아님)(`scan.rs:2433-2445`).

## 3. 읽지 않은 것

- `stock-stream` `hot.rs`, `collector.rs`의 재접속 구간.
- `python/stockbot_io`의 `pit_available_at_ns` 기록 지점.
- `lake_gc` 보존 규칙.
- `lake_intraday.rs` 시드의 수정주가 기준: KIS 분봉 백필 행이 수정가였던 이력(메모, 10-12 repair_minute_basis.py)이 시드로 들어올 수 있는지. 미확인.
