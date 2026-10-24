# stock-stream — KIS 실시간 웹소켓 런타임 (S8 E-4a, 현재 구현 사실만)

워크스페이스의 **첫 async·네트워크 crate**. 소켓·비밀·벽시계가 존재하는 유일한 자리이고, 매매
의미(semantics)는 하나도 새로 만들지 않는다 — 전부 아래 순수 커널 호출이다.

## 1. 조립도 — 어느 crate 가 무엇을 결정하는가

```text
  Demand[]
     │  hot::HotSet ── stock_feed::alloc::Allocator (우선순위·eviction·cooldown·capacity_breach)
     ▼
  watch<Vec<Subscription>>            ┌ tokio-tungstenite
     │                                │
     ▼                                ▼
  session::KisWsSession  ── approval(매 연결) → connect(10s) → 구독 diff(50ms) → recv(5s idle)
     │                       → PINGPONG=pong → 60s 무수신 = 끊고 재접속
     │  bounded mpsc (drop 없음, 가득 차면 대기 + 카운터)
     ▼
  pipeline::Pipeline
     ├ stock_provider::kis::frame::parse_frame   프레임 해독(46/59/25 컬럼)
     ├ stock_feed::dedup::DedupStore             재전송 판정(content fingerprint, 1초마다 TTL 소거)
     ├ stock_feed::sequence::SeqTracker          시퀀스 상태(KIS = DegradedNoSequence)
     ├ stock_provider::aggregate::TickAggregator 1초봉 확정/정정
     ├ stock_provider::quote::normalize          호가 정규화 → 최신 호가 테이블(메모리)
     ├ quotes::QuoteSeconds → quotes::QuoteWriter  (--quotes) 초 끝 호가 → quotes 데이터셋
     └ pipeline::LakeWriter → stock_lake::commit_partition   Parquet 세대 원자 커밋
```

| 이 crate 모듈 | 파일 | 하는 일 |
|---|---|---|
| `config` | `src/config.rs` | `SecretString`·`KisEnv`(paper/prod URL 정합)·env 파서·부트 가드(`KIS_QUOTE_*` 우선)·`SessionSpec`(거래일 → 거래소 자정 ns) |
| `auth` | `src/auth.rs` | `POST /oauth2/Approval` → `ApprovalKey` |
| `session` | `src/session.rs` | 소켓·구독 diff·PINGPONG·재접속 사다리·liveness·backpressure 카운터 |
| `pipeline` | `src/pipeline.rs` | 프레임 → 1초봉 커밋 + 최신 호가, `LakeWriter`(세션 누적 스냅샷 + 세대 CAS) |
| `quotes` | `src/quotes.rs` | 종목·초당 초 끝 호가 1행(`quotes.v2` — 최우선 호가 + 상위 5단 잔량 합 `bid_depth`/`ask_depth`, 2026-10-03), `QuoteWriter`(같은 스냅샷·닫힌 revision 규칙), `read_committed_quotes`(v1·v2 판독) |
| `hot` | `src/hot.rs` | Demand → 배분 → KIS TR id/key 집합 diff, wire 단위 한도 |
| `rest` | `src/rest.rs` | REST 시세 TR 클라이언트: GET·`/quotations/`·`FH`/`HH` 만, Python 시세 클라이언트와 같은 토큰 캐시·잠금, 페이서(기본 8콜/초, `EGW00201` 시 절반) |
| `tape` | `src/tape.rs` | 계층 테이프(§3-1): HOT 전 종목 완료 `M1` 봉 → `bars_rest`, WS 밖 종목의 M15 경계 REST 호가 → `quotes` |
| `live` | `src/live/` | 데스크 실시간 보기(§3-2): `ui_demand.v1`(데스크 요청·임대) → REST 조회·추종 → `live_view.v1.sqlite`(단기 캐시), 세션 구분(DAY/PRE/REGULAR/AFTER) |
| bin | `src/bin/stock-stream.rs` | 진입점(§4) |

## 2. 비밀 취급 (불변)

- 앱키·앱시크릿·approval key 는 `config::SecretString` 안에만 있다. `Debug` = `SecretString(<redacted>)`,
  `Display`·`Serialize`·`PartialEq` 없음. `EnvFile` 의 `Debug` 도 **키 이름만** 찍는다.
- `reqwest`·`tungstenite` 오류는 **원문을 쓰지 않는다**. 둘 다 URL·응답 바디·핸드셰이크 헤더를
  `Display` 에 찍기 때문에, 전송 실패는 이 crate 가 쓴 카테고리 문자열
  (`ApprovalTransport` / `ApprovalStatus{status}` / `WebSocket{category}`)로만 보고된다.
- 구독 ACK(JSON)에서 로그에 남기는 것은 `rt_cd`·`tr_id`·`tr_key`·`msg_cd`(전부 우리가 보냈거나
  고정 코드) 뿐이다. `msg1` 은 **provider 텍스트**라 길이와 sha256 앞 8자만 남기고, 나머지 본문
  (`output.key`/`iv` = 계좌 통보 채널 AES 자료)은 읽지도 않는다.
- 프레임 페이로드는 `session::RedactedFrame` 로 옮겨 다닌다. `Debug`/`Display` =
  `frame(tr=…, len=…, sha=…)` 이고 `as_str()` 가 유일한 판독 경로다. 파생 `Debug` 였다면 누군가의
  첫 `{:?}` 한 번으로 ACK 본문이 로그에 찍힌다.
- 주문 능력 0: `StreamCredentials` 에 **계좌 필드가 없다**.

### env 네임스페이스 (`.claude/rules/security.md` P2-6)

1. **`KIS_QUOTE_*` 우선** — `KIS_QUOTE_APP_KEY` 가 있으면 `KIS_QUOTE_APP_SECRET`·`KIS_QUOTE_ENV`·
   `KIS_QUOTE_BASE_URL` 이 전부 필수(절반 설정 = 부팅 거부)이고, 그 네임스페이스 안의 계좌·거래
   변수(`KIS_QUOTE_ACCOUNT_NO`·`CANO`·`ACNT_PRDT_CD`·`ENABLE_TRADING`)는 거부한다. 규칙은
   `stockbot/shared/kis/config.py::KisQuoteOnlyConfig` 와 동일하다. 이 모드에서는 파일의 주(main)
   자격증명·계좌를 **읽지 않는다** — 러너의 env 파일을 그대로 공유하기 위한 설계다.
2. `KIS_QUOTE_*` 가 없을 때만 `KIS_*` 를 읽고, 이때는 파일 어디에든 계좌 변수가 있거나
   `ENABLE_TRADING` 이 참이거나 `CONFIRM_LIVE_TRADING` 이 설정돼 있으면 부팅을 거부한다
   (대소문자·접두 변형 포함).

> 실행 예의 `--env-file` 은 러너 env 파일을 그대로 가리키는 것을 전제로 한다. 그 파일에
> `KIS_QUOTE_*` 네임스페이스가 실제로 설정돼 있는지는 **미확인**(비밀 파일 열람 금지 규칙상 이
> 세션에서 확인하지 않았다). 없으면 부팅이 계좌 변수 때문에 거부되므로, 그때는 대표님이
> `KIS_QUOTE_*` 를 채우거나 시세 전용 env 파일을 따로 지정해야 한다.

## 3. 계약상 중요한 선택 (기본값이 아니라 판단)

- **세대는 스냅샷이다.** `stock_lake` 리더는 커밋된 manifest 가 지정한 파일만 본다. 새 봉만 커밋하면
  세대 n+1 이 세대 n 의 봉을 지운다. `LakeWriter` 는 파티션별로 세션 행 전체를 들고 있고(첫 접촉 시
  커밋된 세대에서 적재) 매번 누적 전체를 쓴다. 행은 `(instrument, ts, revision)` 키의 `BTreeMap` 에
  있어 정렬이 정규형이고, **재기동이 연속 실행과 바이트 동일**하다(골든).
- **쓰는 봉은 `TRADED` 뿐.** bars 스키마의 OHLC 는 non-nullable 이고 `NO_TRADE`/`MISSING` 초는 가격이
  없다. 0 을 쓰는 것은 `quality` 어휘가 막으려는 강등이라, 두 상태는 카운터로만 남는다.
- **새 파티션은 `bars.v2`.** 행마다 `ingested_at_ns` = 그 봉의 close 를 파이프라인이 관측한 순간(호출자가
  넘긴 instant)을 그대로 적는다. 우리가 직접 집계한 봉은 "알게 된 순간 = 받은 순간"이라 `pit_available_at_ns`
  와 같은 값이고, 이 열이 있어야 세대 병합 뒤에도 행별 배달 지연이 남는다(manifest 의 `committed_at_ns` 는
  세대 전체에 하나뿐이다 → replay `IngestClock::Row` vs `GenerationCommit`). 이미 `bars.v1` 인 파티션은
  계속 v1 로 병합한다(`LakeWriter::without_row_ingest_clock` = 새 파티션도 v1 로 두는 롤백용).
- **조용한 초는 feed 가 살아 있었을 때만 `NO_TRADE`다.** `NO_TRADE` 는 그 초 전체의 *이벤트 시각*
  liveness 확인을 요구하고, liveness 는 종목이 아니라 feed 의 것이다: 같은 체결 TR 의 **어느 종목**이든
  체결 한 건은 시장 시각을 싣고 그 순간 그 TR 이 나르는 모든 종목의 feed 가 살아 있음을 증명한다
  (`TickAggregator::heartbeat`, 종목 귀속 전에 호출). 그래서 살아 있는 feed 위의 조용한 종목은 체결이
  없었을 뿐이고(`NO_TRADE`, 마지막 체결의 품질 유지), TR 전체가 `PipelineConfig::feed_sla_ns` 보다 오래
  조용하면 장애다(겹친 초 = `MISSING`, 그 구간에 걸친 체결 초 = `DEGRADED`). 그 밖의 것은 증거가 아니다 —
  KIS 스트림은 체결 사이에 아무것도 보내지 않고 PINGPONG 은 시장 시각이 없는 전송 프레임이며, 호가·NXT
  체결은 다른 구독이라 체결 TR 이 죽어도 흐를 수 있다.
- **id 표기는 옵션이고, 세대가 그걸 말한다(S8 E-5b).** `PipelineConfig.resolver` 가 `None`(기본)이면
  provider 심볼이 그대로 `instrument_id` 다 — 오늘 디스크의 모든 세대가 그 표기다. `Some` 이면 체결마다
  `stock_symbol::Resolver` 로 불투명 영구 id 를 찾고, `UNKNOWN`/`AMBIGUOUS` 는 **봉을 만들지 않고**
  `unresolved`/`ambiguous` 카운터로만 남는다(파서가 id 를 지어내면 한 종목이 영구 id 두 개를 갖는다,
  GPT-PROPOSAL-0003 §1). 해외 피드는 venue 태그가 `OVERSEAS`(채널이지 거래소가 아님)라 venue 없이
  묻고, 두 거래소가 한 티커를 다른 종목에 쓰면 그게 `AMBIGUOUS` 다. 어느 표기인지는
  `CommitUnit::source_revisions` 의 `id-scheme:raw|canonical` 항목이 말하고, dedup 스냅샷도 같은
  `IdScheme` 을 들고 있어 다른 표기로 복원되지 않는다. `LakeWriter` 는 세대가 스냅샷이라 커밋된
  행과 이번 세션 행을 **합치므로**, read-back 한 세대의 표기가 지금 표기와 다르면 합치기 전에
  `IdSchemeMismatch` 로 거부한다 — 한 세대가 두 표기를 담으면 아무도 구분할 수 없다. 표기는
  `Pipeline` 수명 동안 고정이다(`PipelineConfig` 는 `Pipeline::new` 가 값으로 가져가고 되돌려
  주지 않는다).
- **canonical id 는 tr_key 가 아니다.** KIS 는 티커로 구독한다. `HotConfig.resolver` 가 있으면 HOT 는
  역방향(`venue_symbol`)으로 "그 시각 그 종목이 찍힌 티커"를 찾아 구독하고, 마스터가 이름을 대지
  못하면 `unsupported` 로 격리한다 — 틀린 tr_key 는 다른 종목을 구독하면서 지켜야 할 포지션을
  조용히 방치한다.
- **NXT(`H0NXCNT0`)는 관측만 하고 KRX 봉에 합치지 않는다.** `bars` 스키마에 venue 열이 없어
  합치면 정의된 적 없는 통합 시세를 주장하게 되고, 따로 쓰면 커밋 키가 충돌한다. 통합 규칙은
  열린 계약 질문이다.
- **해외(`HDFSCNT0`)는 1초봉으로 집계한다.** 가격 스케일은 프레임의 `ZDIV` 를 그대로 쓴다
  (provider `cdc5a374` 가 turnover 를 가격 scale 로 정규화한 뒤 가능해졌다).
- **다른 시장의 레코드는 거부한다.** KR 세션에 US 프레임이 오면 KST 달력으로 버킷될 것이므로
  `market_mismatch` 로 세고 버린다.
- **구독 한도는 wire 단위.** KR 1종목 = 2구독(`H0STCNT0`+`H0NXCNT0`, `--quotes` 시 +`H0STASP0` = 3),
  US = 2구독. `Allocator::new(limit)` 의 단위가 구독 수이고, `HotSet::apply` 가 `Demand.weight` 를
  자기 config 의 피드 수로 다시 채운 뒤 모든 성공 배분에서 `targets.len() <= limit` 을 런타임 검사한다
  (위반 = 오류; KIS 거부로 발견하지 않는다). 기본 40 → KR 20종목(책 없이) / 13종목(+1 잔여, 책 포함).
- **호가는 opt-in.** `H0STASP0` 는 종목당 wire 1/3 을 쓰므로 `--quotes` 로만 켠다. 켜면 구독과 함께
  **초 끝 호가를 lake 에 남긴다**(아래) — 런타임 러너는 이 프로세스의 메모리가 아니라 lake 를 읽으므로,
  남기지 않은 호가는 러너에게 없는 호가다(planner = 모든 Shadow 진입 `DATA_NOT_READY` "quote absent").
- **호가 lake = 종목·초당 1행, 그 초의 마지막 호가(`quotes` 데이터셋, `quotes.v2`, `src/quotes.rs`).** v2(STR-25 (C), 2026-10-03)는 v1 열에 그 호가의 상위 5단 잔량 합(`bid_depth`·`ask_depth`, 패딩 슬롯 0, 5단 미공시 = 둘 다 NULL)을 더한다 — 호가 불균형(OBI)은 `stock_data::order_book::obi_from_depth` 로 읽는다(관측 전용·가중 0). v1 세대는 NULL 깊이로 읽히고 다음 커밋이 그 파티션을 v2 로 다시 쓴다.
  행 = 사건 시각(`BSOP_HOUR`)이 그 초에 속하는 호가 중 **마지막으로 받은 것**의 최우선 매수·매도
  (가격 raw + `price_scale`, 잔량 정수). 호가 갱신이 없는 초는 **아무것도 쓰지 않는다**(바뀌지 않은 호가를
  매초 다시 쓰면 아무도 하지 않은 관측을 주장한다) — 조용한 호가는 리더에서 나이만 먹는다. 초는 ① 그 종목의
  다음 초 호가가 오면 ② 파이프라인 시계가 그 초 끝 + `quote_sla_ns`(2s)를 지나면(그 뒤 도착분은 어차피
  `STALE`) ③ 종료 flush 로 닫힌다. 이미 닫힌 초의 호가는 **늦은 호가** — `quotes_late` 로 세고 쓰지 않는다.
  커밋 주기는 봉과 같은 `batch_rows`/`batch_interval_ns`. 시계: `ts_ns` = 그 초(사건 시각), `occurred_at_ns`
  = 호가 자신의 사건 시각, `pit_available_at_ns` = `ingested_at_ns` = 그 호가를 받은 순간(초를 닫은 순간이
  아니다 — 그 호가는 받은 순간부터 알 수 있었다). 파티션 = 봉의 S1 파티션과 같은
  `market=KR/tf=S1/date=…/bucket=NN`(같은 버킷 규칙, `quotes_partition`).
- **호가 상태는 전부 행이다.** LOCKED·CROSSED·ONE_SIDED·EMPTY 도 그 상태를 `quality` 에 적은 행으로 쓴다
  (없는 쪽 = 두 열 모두 NULL, 가격이 하나도 없으면 `price_scale` 도 NULL — 0 호가는 없다). 읽는 쪽은
  CROSSED·ONE_SIDED·EMPTY 를 "호가 없음"으로 접는다. 행으로 남기지 않으면 리더는 그 직전 호가를 최신으로
  답한다 — `stock_provider::quote` 가 금지한 "직전 호가가 유효" 폴백이다. 세 상태는 `quotes_crossed`·
  `quotes_one_sided`·`quotes_empty` 로도 센다.
- **호가 세대도 스냅샷, 게시된 revision 은 닫혀 있다.** `QuoteWriter` 는 `LakeWriter` 와 같은 규칙:
  첫 접촉 때 커밋된 세대에서 적재해 누적 전체를 쓰고(초 사이 재기동 = 연속 실행과 바이트 동일, 골든),
  같은 `(instrument, ts, revision)` 에 같은 호가 = 무연산(첫 수신이 남는다), 다른 호가(초 안에서 재기동) =
  다음 revision 으로 append. id 표기 혼합 거부도 같은 검사(`check_id_scheme`)를 쓴다.
- **호가도 세션 정책으로 거르지 않는다.** 호가는 체결이 아니라 상태라 장전·장후 호가도 그 상태 그대로
  남고, 진입 여부는 소비자의 세션 게이트가 판정한다.
- **부분 실패 격리.** 매핑 불가 데맨드는 `HotUpdate.unsupported` 로 격리되고 나머지 배분은 진행한다.
  배분은 allocator **clone** 위에서 시행하고 불변식 통과 후에만 채택하므로 실패 사이클이 상태를
  반쯤 바꾸지 않는다. KIS 가 구독을 거부하면(`rt_cd != 0`) `control_rejected` + `tracing::error` +
  해당 타깃을 HotSet 에서 제거한다.
- **bounded 채널만.** 가득 차면 대기하고 `backpressure_waits` 를 올린다. 프레임을 버리지 않는다
  (`IMP-CODE-RULES` §8).
- **재접속** `1,2,4,8,16,30s` 뒤 30s 고정. 카운터는 `stable_after`(기본 60s) 이상 유지된 세션 뒤에만
  리셋한다. 연결마다 approval 을 **재발급**하고, approval 거부(`401`·키 없음·전송 실패)는 자격증명
  문제이므로 사다리를 타지 않고 런을 중단한다.
- **죽은 소켓.** 마지막 수신 후 `liveness_timeout`(기본 60s) 무수신이면 끊고 재접속한다.
  `connect_async` 는 10s 상한.
- **커밋된 revision 은 닫힌 것이다.** 재기동 뒤 같은 초를 부분 재집계하면 완전한 봉을 불완전한
  봉으로 덮어쓰게 되므로, 동일 내용 재도출은 무연산이고 내용이 다르면 **다음 revision 으로 append**
  한다(`IMP-50-DATA.md` §9 늦은 틱 규칙과 동일, `LakeWriter::promotions()` 로 계수). 리더는
  compaction 이 최대 revision 으로 해소한다.
- **PINGPONG 은 전송 생존이지 데이터 신선도가 아니다.** 시장 데이터 staleness 는
  `Pipeline::on_frame` 만 리셋하고, keepalive 는 `on_transport_keepalive` 로 **staleness 를 진행**
  시킨다. 호가·체결을 하나도 안 내면서 PINGPONG 만 응답하는 피드는 소켓이 살아 있어도
  `SeqState::Stale` 이 된다.
- **봉 1건 오류는 치명이 아니다.** 행으로 만들 수 없는 봉은 `bar_errors` 로 세고 건너뛴다. lake
  실패와 approval 실패만 런을 멈춘다(1초 결손 vs writer 상실).
- **시계는 인자.** 벽시계를 읽는 함수는 `stock_stream::wall_clock_ns()` 하나뿐이다(세션의 tokio
  타이머는 경과시간만 재고 어떤 instant 도 명명하지 않는다). 되돌아간 시계는 마지막 값으로 고정하고
  `clock_regressions` 로 센다.

### 3-1. 계층 테이프 (`--rest-tape`, 2026-09-28)

웹소켓 한도(40 wire, KR `--quotes` = 20종목)를 넘는 HOT 수요를 REST 로 전부 공급한다(`plan/impl/IMP-50-DATA.md` §11-1).

- **모든 공급 가능 HOT 수요**(WS 보유 여부와 무관)를 분마다(분 경계 + 2초) 분봉 조회한다: KR `FHKST03010200`(당일, 30행/콜,
  최신순) · US `HHDFS76950200`(120행/콜, `NEXT`/`KEYB`). 러너 lane 이 종목당 테이프 하나만 읽게 하기 위해서다 — S1/M1 을
  섞으면 전환 구간의 봉이 두 원천에서 파생돼 충돌로 잠긴다. 순서 = allocator 순서(rank → urgency → FIFO). 러너가 lane 을
  M1 에서 만드는 시장은 KR 뿐이다(US 분봉은 DEGRADED 라 필수 게이트를 못 넘는다 — US lane 은 S1 유지).
- **완료 분만, 장 시작부터.** 응답 수신 1초 전까지 끝나지 않은 분(형성 중인 분)은 보관조차 하지 않는다. 첫 접촉은 장 시작까지
  역페이징한 뒤에야 쓴다(주기당 KR 14쪽·US 6쪽 상한, 50초 예산을 넘기면 다음 주기에 이어 감). 체결 0 분 = 봉 없음.
  이미 쓴 최근 5분이 다른 값으로 다시 오면 다음 revision.
- **KR 거래대금** = `acml_tr_pbmn`(당일 누적) 차분 — 앞 분 행이 없거나 평균가가 저가~고가 밖이면 없음 + `DEGRADED`.
  **US** = 정규장(09:30–16:00)만, scale 4(더 잘게 오면 거부), 분 거래량이 통합 체결이 아니므로 전 봉 `DEGRADED`.
- **lake** = `bars_rest/market=<M>/tf=M1/date=<D>/bucket=<NN>`(bars.v2, `source_id=kis-rest`, stock-lake 레지스트리 등록).
  분봉 백필의 `bars/…/tf=M1/date=<D>` 와 다른 데이터셋 — 쓰는 자가 하나라 `LakeWriter` 스냅샷 규칙(재시작 = 연속)이 그대로다.
- **REST 호가**: M15 경계 주기(분 시작이 15분 격자)에 WS 에 없는 종목만, 그 종목의 분봉 조회 **직전**에 KR
  `FHKST01010200` / US `HHDFS76200100` 최우선 1행을 `quotes` 데이터셋(같은 `QuoteWriter`)에 쓴다. `occurred_at_ns` =
  호가 접수 시각(`aspr_acpt_hour` / `dymd`+`dhms`), 없거나 수신보다 뒤면 행을 만들지 않는다(`books_without_time`).
  상태 = NORMAL/LOCKED/CROSSED/ONE_SIDED/EMPTY(STALE 은 웹소켓 지연 판정이라 쓰지 않는다 — 나이는 리더가 occurred 로 잰다).
- **체결 피드의 최우선 호가**(FIX-1021 §2-5, 2026-10-21): 10단 호가 `H0STASP0`/`HDFSASP0` 는 보유 종목만 구독하고,
  나머지 종목은 체결 피드 한 칸만 쓴다(40칸 × 키 2개 = 최대 80종목). 그 종목의 호가는 체결마다 실린 최우선 매수·매도와 잔량
  (`BIDP1`/`BIDP_RSQN1`·`ASKP1`/`ASKP_RSQN1`, US `PBID`/`VBID`·`PASK`/`VASK`)을 1단 호가로 같은 `quotes` 경로에 쓴다
  (`pipeline` "Top of book from the trade feed"). 한 종목의 호가 출처는 하나 — 10단 호가를 받는 종목은 체결에서 만들지 않는다.
  옛 진입 결정 중 REST 호가 폴(`pending_book`)은 `PENDING_ENTRY` 와 함께 삭제했다.
- **순위 목록**(`src/ranks.rs`, STR-32 PB-MOM WP5, 2026-10-13): US 도 같은 방식이다(`US_UP` `HHDFS76290000` · `US_AMOUNT` `HHDFS76320010`, 거래소 NAS·NYS·AMS, 답의 줄 = `output2`, `BRK/B` → `BRK.B`, 2026-10-13 정민님 "국장 미장 둘 다"). `--ranks VOLUME,FLUCT`(기본 꺼짐, `--rest-tape` 필요)면
  KR 정규장 동안 60초마다 거래량 순위 `FHPST01710000`·등락률 순위 `FHPST01700000`(`POWER` = 체결강도 `FHPST01680000`,
  프로브 전 미검증)을 보드 `0001`(코스피)·`1001`(코스닥)별로 같은 `SharedRest` 페이서에서 부른다. 답 한 줄 = `rank_snap.v1`
  한 행(`rank` = 보드 목록 안 위치, 값은 원문 텍스트 그대로, 없으면 NULL — 0 으로 바꾸지 않음; 종목 코드가 없는 줄은 `UNREADABLE` 행).
  실패한 호출은 행이 없다(리더가 최신 스냅샷 나이로 판단). 파티션 = `market=KR/tf=S1/date=<D>/bucket=00` 하루 하나, `ViWriter`
  규칙의 스냅샷 세대. health = 스냅샷 `ranks`(sweeps·calls·failed·empty·unreadable·last_lines·last_calls·call_budget·last_sweep_ms·depth·errors) · `rank_rows_committed`.
- **순위 깊이**(리드 46 2026-10-13, C1-4): 한 답 = 한 쪽이고 다음 쪽이 없다 — KR 30줄(2026-10-13 프로브 27답 전부 정확히 30,
  `data/state/logs/probe_kr_rank/20261013T003007Z.jsonl`), US 100줄(features lake `us_rank_updown`·`us_rank_amount` 위치 최대 100).
  `tr_cont` 는 응답 헤더라 `QuoteApi` 로 보이지 않고 원시 답도 남은 게 없어 쪽 넘김은 시도하지 않는다. 대신 **가격대**로 나눈다:
  기본 호출(가격 공란, 종전과 같음)이 쪽을 채운 보드만 가격대마다 한 번 더(`KR_PRICE_BANDS` 6개 원, `US_PRICE_BANDS` 4개 달러, `[U]`;
  `US_UP` 은 가격 파라미터가 없어 한 쪽 — `PAGE_CAP_NO_SLICE`). 순위 1–30 = 기본 답 그대로, 그 뒤 = 가격대 답의 새 종목을 목록의
  정렬 키(KR 거래량 `acml_vol`, KR 등락률 **`lwpr_vrss_prpr_rate`** = 저가대비 — `prdy_ctrt` 아님, US `rate`·`tamt`) 순으로.
  보드별 `depth`(calls·lines·exact_depth·page_lines·truncated·causes: `COMPLETE`·`SLICES_COMPLETE`·`BAND_AT_CAP:n`·`BUDGET:n`·
  `BAND_FAILED:n`·`OUTSIDE_BAND:n`·`KEY_UNORDERED`·`BASE_FAILED`…). 호출: 스윕당 최대 `RANK_CALLS_PER_SWEEP` 36 `[U]`, 기본 먼저, 스윕 시작 30초(`RANK_BAND_DEADLINE`) 뒤엔 가격대를 묻지 않음(`DEADLINE:n`) —
  KR `VOLUME,FLUCT` 4 → 28콜/분, US `US_UP,US_AMOUNT` 6 → 18콜/분(페이서 480/분 중). 경계 가격의 포함 여부·가격대 필터 실동작은
  첫 실가동에서 확인(`OUTSIDE_BAND`·`failed`).
- **호출 예산**: 기본 8콜/초(`--rest-rate`, 1..=20). KIS 한도는 app key 합산 20/초, Python 작업은 각자 ≈14/초로 달린다.
  프로세스 간 공유 버킷은 없고 `EGW00201` 을 받으면 30초간 절반으로 달린다. 토큰은 `--token-cache-dir`(Python
  `KisQuoteClient` 의 `<data>/state`)의 `kis_token.<env>.<fp16>.json` 을 읽고, 없거나 만료면 같은 `.lock` 아래에서 발급·기록한다.
- **health**: 스냅샷 `tiers {ws, rest, unfed}` · `tape`(targets·live·backfilling·failing·ws·rest·unfed·bars·books·
  cycles·last_cycle_calls·last_cycle_ms·rest_stats·errors) · `tape_rows_committed` · `tape_quote_rows_committed`.
- **`--rest-probe`**: 웹소켓 없이 테이프만 N 주기 돌리고 주기마다 JSON 한 줄. `--lake-root` 를 주지 않으면 아무것도 쓰지 않는다.
  운영 수집기의 소켓을 겹쳐 열지 않고 REST 호출 수·지연만 잰다.

### 3-1a. KR VI 상태 폴링 (`src/vi.rs`, 2026-10-04)

`STRATEGY.md` §5-1 X-3(VI 발동 중·해제 후 60초 신규 위험 보류)의 실시간 원천. 리드 결정(2026-10-04) = REST
`inquire-price`(`FHKST01010100`) `output.vi_cls_code`/`ovtm_vi_cls_code` 폴링 — 구 Python 이 읽던 칸 그대로
(`stockbot/markets/kr/feed/kis_feed.py` `_vi_active`, 커밋 `78fb8d84`; 2026-06-01 paper probe 에서 정상 종목 전부 `N` 실측,
`N` 아닌 값은 실관측 없음 — 해석은 구 규칙 그대로).

- **판정**: 세는 코드 중 공백 아닌 것만 센다. 없음 = `UNREADABLE`(정상으로 읽지 않음), `N` 아닌 것이 하나라도 = `ACTIVE`,
  전부 `N`(대소문자 무시) = `CLEAR`. **세는 코드는 응답 수신 시각의 구간(`session_phase`)으로 정한다**(2026-10-04 `wk/vi-honesty`):
  정규장 `[regular_open, session_complete)`(세션 시각표, 기본 09:00~15:30) = `vi_cls_code` 만 — 시간외/애프터마켓 VI 코드
  (`ovtm_vi_cls_code`)가 정규장 진입을 붙잡지 않는다. 그 밖 = 두 코드 모두(구 `_vi_active`). `[U]` — 20시까지의 애프터마켓 VI 가
  어느 칸에 실리는지·다음 개장 전에 지워지는지 저장소에 근거가 없고 `N` 아닌 값의 실관측도 없다. 그래서 행에는 구간과 무관하게
  두 코드를 원문(trim)으로, 응답의 `stck_prpr`(현재가 원문)와 함께 남긴다 — 첫 실 VI 가 규칙을 검증하고, VI 방향(직전 CLEAR 행
  가격 대비)은 재조회 없이 행에서 읽는다(대표님 결정 대기 P). **호출 실패 = 행 없음** — 마지막 행이 늙는다.
- **대상**: 러너 `hot_demand.v1` 의 KR 수요 중 `OPEN_POSITION`·`PENDING_ORDER`·`ENTRY_NEAR_CANDIDATE`(시나리오 준비
  `priority = 1`)만. 관찰 중 후보·데스크·운영자 수요·US 는 폴링하지 않는다. 순서 = allocator 순서 — 보유·주문, 그다음 E 까지
  거리(ATR) 가까운 순(1 ATR 밖도 소켓은 없지만 같은 순서로 폴링).
- **주기·예산**: 10초마다 대상 전부 1회(`VI_POLL_PERIOD`), 대상이 40개를 넘으면 `ceil(대상/4)`초로 늘려 VI 몫을 평균 4콜/초
  이하로 묶는다(`VI_CALLS_PER_SEC`). 호출은 테이프와 **같은 `KisRest`**(`SharedRest`, 공정 잠금)로 나가므로 테이프 + VI 합계가
  하나의 페이서(배포 기본 8/초, `EGW00201` 시 30초 절반) 안에 든다 — 새 예산을 열지 않는다. 시세 앱키 1개 기준
  20/초 = 이 프로세스 ≤ 8 + 데스크 라이브 ≤ 3 + Python 작업(실행 시 각 ≈14) — 마지막 항은 기존부터의 초과(백오프로 흡수),
  2번째 시세 키는 대표님 결정 대기 G.
- **lake** = `vi_state/market=KR/tf=S1/date=<D>/bucket=<NN>`(`vi_state.v1`, stock-lake 레지스트리 등록, 시각 3종 = 응답 수신,
  `source_id=kis-rest`; 열 = instrument_id·market·ts_ns·session_phase·vi_cls_code·ovtm_vi_cls_code·stck_prpr·state·시각 2·
  source_id·revision — `session_phase`·`stck_prpr` 는 첫 커밋 전인 10-04 에 v1 계약에 넣었다; `vi_state.v2`(10-13 D-5-BAND-VI) =
  v1 + 같은 응답의 `stck_sdpr`(기준가)·`stck_mxpr`(상한가)·`stck_llam`(하한가) 선택 열 — 러너가 계산한 가격띠의 증거 대조용, v1
  세대는 세 값 없이 읽고 다음 커밋이 v2 로 이어 쓴다). `ViWriter` = 스냅샷 규칙(재시작 = 연속, 같은 행 재기록 무변화, 같은 키 다른 행 = 다음 revision).
- **러너 판독**(`stock-host` `composition/vi.rs` `LakeVi`, `LakeQuotes` 와 같은 루트·버킷): 최신 행이 30초(`VI_MAX_AGE_NS`)보다
  오래됨·`UNREADABLE`·행 없음·파티션 판독 실패 = `VI_UNKNOWN`(보류). `ACTIVE` = 보류. `CLEAR` = 끊김 없는(간격 ≤ 30초) CLEAR 연속의
  첫 행부터 60초 보류 — VI 직후든 첫 관측·공백 직후든(그 앞에서 끝난 VI 를 못 봤을 수 있으므로) 같다.
- **health**: 스냅샷 `vi`(targets·period_ms·sweeps·polls·failed·unreadable·active·last_sweep_ms·errors) · `vi_rows_committed`.

### 3-1b. KR 장전 예상체결가 (`src/open_auction.rs`, FIX-1025 D4, 2026-10-25)

갭다운 시가 체결 보호(FIX-1025 §2 D9)의 원천. 개장 전 걸린 KR 진입 지정가는 시가 단일가 매매에서 체결되는데, 그 전에는 KRX 체결이
없어 가격 취소 규칙(체결 기반)이 돌지 못한다. KRX 가 장전에 내는 자기 호가의 가격은 동시호가 예상체결가뿐이다.

- **호출**: `FHKST01010200`(주식현재가 호가/예상체결, 구분 `J`, 시세 키 — 테이프의 `KisRest`·페이서 그대로, 새 예산 없음)
  `output2.antc_cnpr`(예상 체결가)·`antc_vol`·`antc_cntg_vrss`·`antc_cntg_vrss_sign`·`antc_mkop_cls_code`·`stck_sdpr`,
  `output1.aspr_acpt_hour`(호가 접수 시간). `output2` 는 객체(배열 하나면 그 원소). 필드 목록 = KIS 공식 예제
  `examples_llm/domestic_stock/inquire_asking_price_exp_ccn`(시험 fixture `tests/fixtures/kis_fhkst01010200_open_auction.json`, 값은 예시).
- **창·대상**: 정규장 개장 5분 30초 전 ~ 30초 전(평일 08:54:30–08:59:30, 늦은 개장이면 같이 이동), KR 거래일만. 테이프 주기(매분
  +2초)마다 `held_due` 대상(보유·미체결 — 걸린 진입의 수량 0 lot 포함) 1콜씩, NXT 패스 전에. 평일 아침 = 08:55:02 ~ 08:59:02 5회.
  보유 종목도 함께 읽힌다(대상 구분이 없음, 행은 증거만).
- **판정**: `antc_cnpr` 양의 정수 = `ESTIMATE`(원 단위 가격), `0` = `ZERO`(가격 미형성 — 0원이 아님), 없음 = `ABSENT`, 그 밖 =
  `NOT_NUMERIC`. 호출 실패 = 행 없음. **08:55 에 실 시세 호스트가 무엇을 주는지(값·0·임의 종료로 움직이는지)는 미검증** — 행에
  원문을 남겨 첫 실가동 아침에 확인한다.
- **lake** = `open_auction/market=KR/tf=S1/date=<D>/bucket=<NN>`(`open_auction.v1`, stock-lake 레지스트리 등록, 시각 = 응답 수신,
  스냅샷 writer — 재시작 = 연속, 같은 키 다른 행 = 다음 revision). 커밋 = 테이프 레인(`commit_lane::TapeWriter`).
- **러너 판독**(`stock-host` `composition/extended_tape.rs` `ExtendedTapeBook::open_estimate`): 그 시각에 알 수 있던 최신 응답.
  US 는 `US_PRE` 마지막 체결 분봉 종가(같은 깊이). 신선도 한도는 D6 규칙이 정한다.
- **health**: 테이프 view 의 `open_auction`(targets·cycles·polls·failed·estimates·no_estimate·left·errors).

### 3-2. 데스크 실시간 보기 (`src/live/`, 2026-09-28)

데스크가 종목을 열면 그 종목을 **조회해 단기 캐시에 두고, 보는 동안만 덧붙인다**(트레이딩 앱 방식). lake 영구 적재가 아니고 러너 판단에 들어가지 않는다.

- **요청 = `<state-dir>/ui_demand.v1.json`**(쓰는 쪽 = 데스크 서버 `stock-surface serve`, 임시 파일+rename). 항목마다 **임대**
  (`expires_at_ns`, 데스크가 15초마다 60초로 갱신, 마지막 보는 사람이 나가면 즉시 삭제). 리더는 문서 시각에서 5분을 넘는 임대를
  5분으로 자르고, 최신 요청부터 최대 6종목만 따른다. `days`(1..=5, 기본 2) = 캐시할 거래일 수.
- **웹소켓**: 창 안에서는 `ON_DEMAND_UI` 청구로 HOT 배분에 들어간다. 규칙은 IN-0065 그대로 — 거래 청구(보유·미체결·진입 근접)가
  원한 슬롯은 절대 가져가지 않고, 그 주기에 거래 청구가 하나라도 거절되면 UI 는 한 슬롯도 못 받는다. 근거: 보유·미체결은 자본
  보호(`CapacityBreach`), 진입 근접 후보는 살아 있는 호가로 진입 수량을 정한다(`quote_max_age_ns`) — 차트를 보는 사람이 그 호가를
  REST 15분 경계로 떨어뜨리면 안 된다. 2026-09-28 KR 수요 = 진입 근접 114 → 실제로는 REST 로 받는다. 데스크 청구는 러너의 REST
  테이프(`bars_rest`)에 절대 들어가지 않는다(`collector::runner_tape_targets`).
- **REST 추종(`live::watch`)**: 자기 페이서(기본 3콜/초, `--live-rate`, 토큰 캐시 공유). 처음 열면 **호가 1콜 먼저**(첫 가격), 이어
  각 장소의 최신 분봉 쪽, 그 뒤 캐시 거래일을 거슬러 받는다(틱마다 1쪽). 보는 동안은 현재 세션 장소의 최신 분봉 2초·호가 5초
  (웹소켓 슬롯이 있으면 분봉 10초·호가 생략, 세션 밖이면 60초). 세션이 바뀌면 이전 장소를 3분 더 15초마다 본다(마감 분 보존).
- **세션과 장소**(`live::session`, 경계 = `stock_data::calendar::session` 상수): KR `PRE` 08:00–08:49 · `REGULAR` 09:00–15:30 ·
  `AFTER` 15:31–19:59 — 정규 = `J`(KRX, 러너·일봉과 같은 원천), 장외 = `UN`(통합 = NXT + KRX 시간외; 2026-09-28 실측 `UN` 분 거래량 =
  `J` + `NX`). US `DAY` 20:00–03:59 ET(`BAQ`/`BAY`/`BAA`, 거래일 = 다음 세션) · `PRE` 04:00–09:29 · `REGULAR` 09:30–15:59(조기 폐장
  13:00) · `AFTER` ~19:59 — 상장 거래소(`NAS`/`NYS`/`AMS`). 거래소를 모르는 US 종목은 호가 TR 로 **물어서** 찾는다(`rsym` 이 빈 응답 =
  그 거래소에 없음, 추측 금지).
- **분봉 규칙**: 거래량 0 = 봉 없음. KR 당일분봉의 맨 위(형성 중) 행은 첫 체결 전에 직전 분을 되풀이하므로(공식 예제 주석, 20:00
  행 = 19:59 실측) 누적 거래대금이 직전 분과 같으면 봉이 아니다. 끝난 분 + 1초 뒤 받은 행 = `complete`.
- **캐시 = `<state-dir>/live_view.v1.sqlite`**(WAL): `watch`(상태·계층·세션·장소·첫 가격 시각·캐시 거래일) · `quote`(가격·전일
  종가·당일 시고저·최우선 호가·호가 시각) · `bar`(M1, 세션·장소·완료 여부). 쓰기마다 `seq` 하나 → 리더는 `seq` 만 보고 바뀐
  행만 읽는다. 보관: 분봉 6일, 6시간 아무도 안 본 종목은 통째 삭제.
- **실패**: 종목의 것 — `FAILING` + 사유, 2^n 초(최대 30) 뒤 재시도. 캐시·요청 오류는 스냅샷 `live.fault` 로만, 수집기는 멈추지 않는다.
- **health**: 스냅샷 `live {watching[{market,symbol,state,tier}], fault}`(느리게 바뀌는 값만 — 스냅샷이 매 폴링 다시 찍히지 않게).
- **측정(2026-09-28 22:32 KST, 격리 `--live-probe`, KR 장 마감 뒤 · US 정규장)**: 첫 가격 KR 178 ms · AAPL 399 ms · NVDA 735 ms
  (요청 문서 기록 → 수집기 수신), 3종목·2거래일 캐시 완료 ≈ 36 초(KR 1,382봉 · US 각 ≈ 1,760봉), 이후 1.33 콜/초(3종목), 2분에
  `EGW00201` 1회(운영 수집기·Python 작업과 앱키 합산).
- **`--live-probe`**: 웹소켓·lake 없이 이것만 — `--state-dir`(격리, 운영 상태 폴더면 거부)에 요청 문서를 쓰고 `--seconds` 동안
  초마다 JSON 한 줄(콜 수·첫 가격 지연·세션별 캐시 봉 수).

### 알려진 비용 (수정 대상 아님)

구독 버스트 구간(`apply_targets`) 동안에는 수신 루프가 돌지 않는다. 종목 20개 × 2피드 × 50ms ≈ 2초
동안 들어온 프레임은 OS/tungstenite 수신 버퍼에 쌓였다가 그 뒤에 처리된다. 프레임은 유실되지 않고
`occurred_at_ns` 는 프레임 자신의 `HHMMSS` 라 봉 값도 바뀌지 않는다. 바뀌는 것은
`pit_available_at_ns` 뿐이다. 구독을 비동기로 흘리면 50ms 간격 보장이 깨져 KIS 가 연결을 끊는다.

## 4. 실행

```bash
cargo run -p stock-stream -- \
  --env-file <러너 env 파일> --market KR \
  --symbols 005930,000660 --lake-root data/lake/canonical --dry-run
```

| 플래그 | 뜻 |
|---|---|
| `--env-file` | `KIS_QUOTE_*` 우선, 없으면 `KIS_*`(§2) |
| `--market` | `KR` 또는 `US` |
| `--symbols` | 초기 HOT 목록. KR = 6자리 코드, US = `NAS:AAPL` 형식. S8 D 배선 전 임시 입력이며 `ON_DEMAND_UI` 등급 |
| `--lake-root` | `data/lake/canonical`. `--dry-run` 이면 생략 가능 |
| `--session-date` | `YYYY-MM-DD`, 기본 = 거래소 현지 오늘 |
| `--quotes` | KRX 호가 피드도 구독(종목당 wire 1 추가)하고 초 끝 호가를 `quotes` 데이터셋에 커밋 |
| `--dry-run` | 접속·구독·파싱·집계까지 하고 **커밋 0** |
| `--rest-tape` | (supervised) 계층 테이프(§3-1) |
| `--rest-rate <n>` | REST 콜/초 상한, 기본 8 |
| `--token-cache-dir <p>` | 공유 KIS 토큰 캐시 디렉터리 |
| `--rest-probe` | 웹소켓 없이 테이프만: `--symbols`·`--ws`(소켓 보유 취급)·`--cycles` |
| `--live-rate <n>` | (supervised) 데스크 실시간 보기의 REST 콜/초 상한, 기본 3 |
| `--no-live` | (supervised) 데스크 실시간 보기 끔(`ui_demand.v1` 을 읽지 않고 캐시도 없음) |
| `--live-probe` | 웹소켓·lake 없이 데스크 실시간 보기만: `--state-dir`(격리)·`--watch KR:005930,US:AAPL[:NAS]`·`--days`·`--seconds`·`--calendar` |

`Ctrl-C` = 정상 종료: 소켓을 닫고 열린 초를 닫은 뒤 보류 봉(과 `--quotes` 면 열린 호가 초)을 커밋하고
끝난다. 10초마다 카운터를 `tracing::info` 로 낸다.

> **실계정 스모크(paper 포함)는 대표님 승인 뒤에만 한다.** 이 crate 의 자동 테스트는 전부
> 오프라인이며(로컬 mock WS/HTTP 서버) 실제 KIS 엔드포인트에 접속하는 테스트 경로는 없다.
> 승인 전에는 `--dry-run` 도 실행하지 않는다 — approval 교환 자체가 실계정 API 호출이다.

## 5. 검증

```bash
cd rust
cargo test -p stock-stream -p stock-feed
cargo clippy -p stock-stream -p stock-feed --all-targets -- -D warnings
cargo fmt -p stock-stream -p stock-feed --check
```

골든: `tests/golden_session.rs`(20) · `tests/golden_pipeline.rs`(26) · `tests/golden_hot.rs`(20) ·
`tests/golden_env.rs`(20) · `tests/golden_facts.rs`(7) · `tests/golden_s1_minute_parity.rs`(3) ·
`tests/golden_quotes.rs`(7) · `tests/golden_tape.rs`(5) · `tests/golden_live.rs`(3) = 111(+ lib 단위). 마스킹 골든은 `tracing` 출력을 실제로 캡처해 대조한다
(`tests/common::capture_logs`). 프레임 fixture 는 `stock-provider/tests/fixtures/feed/` 를 **읽기만** 한다
(복사본 금지). 해외 프레임은 fixture 팩에 없어 골든이 25컬럼 라인을 직접 조립하고, 호가 골든은 팩의
`H0STASP0` 3줄(LOCKED·CROSSED·ONE_SIDED)에 더해 같은 배치로 호가 칸만 바꾼 줄을 조립한다.
