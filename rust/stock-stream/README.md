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
  session::KisWsSession  ── connect → 구독 diff(50ms 간격) → recv(5s idle) → PINGPONG=pong
     │  bounded mpsc (drop 없음, 가득 차면 대기 + 카운터)
     ▼
  pipeline::Pipeline
     ├ stock_provider::kis::frame::parse_frame   프레임 해독(46/59 컬럼)
     ├ stock_feed::dedup::DedupStore             재전송 판정(content fingerprint)
     ├ stock_feed::sequence::SeqTracker          시퀀스 상태(KIS = DegradedNoSequence)
     ├ stock_provider::aggregate::TickAggregator 1초봉 확정/정정
     ├ stock_provider::quote::normalize          호가 정규화 → 최신 호가 테이블(메모리)
     └ stock_lake::commit_partition              Parquet 세대 원자 커밋
```

| 이 crate 모듈 | 파일 | 하는 일 |
|---|---|---|
| `config` | `src/config.rs` | `SecretString`·`KisEnv`(paper/prod URL 정합)·env 파일 파서·부트 가드·`SessionSpec`(거래일 → 거래소 자정 ns) |
| `auth` | `src/auth.rs` | `POST /oauth2/Approval` → `ApprovalKey` |
| `session` | `src/session.rs` | 소켓·구독 diff·PINGPONG·재접속 사다리·backpressure 카운터 |
| `pipeline` | `src/pipeline.rs` | 프레임 → 1초봉 커밋 + 최신 호가, `LakeWriter`(세대 CAS) |
| `hot` | `src/hot.rs` | Demand → 배분 → KIS TR id/key 집합 diff |
| bin | `src/bin/stock-stream.rs` | 진입점(아래 §4) |

## 2. 비밀 취급 (불변)

- 앱키·앱시크릿·approval key 는 `config::SecretString` 안에만 있다. `Debug` = `SecretString(<redacted>)`,
  `Display`·`Serialize`·`PartialEq` 없음. 노출 경로는 `expose()` 두 곳뿐 — approval POST 바디와
  구독 페이로드 빌더.
- `reqwest`·`tungstenite` 오류는 **원문을 쓰지 않는다**. 둘 다 URL·응답 바디·핸드셰이크 헤더를
  `Display` 에 찍기 때문에, 전송 실패는 이 crate 가 쓴 카테고리 문자열
  (`StreamError::ApprovalTransport` / `ApprovalStatus{status}` / `WebSocket{category}`)로만 보고된다.
- 구독 ACK(JSON)은 `rt_cd` 만 읽고 본문을 로그에 남기지 않는다.
- 주문 능력 0: `StreamCredentials` 에 **계좌 필드가 없고**, env 파일에 `*ACCOUNT*` 키나
  `ENABLE_TRADING`·`CONFIRM_LIVE_TRADING` 이 있으면 부팅을 거부한다(`KisQuoteOnlyConfig` 와 같은 원칙).

## 3. 계약상 중요한 선택 (기본값이 아니라 판단)

- **쓰는 봉은 `TRADED` 뿐.** `bars.v1` 의 OHLC 는 non-nullable이고 `NO_TRADE`/`MISSING` 초는 가격이
  없다. 0 을 쓰는 것은 `quality` 어휘가 막으려는 바로 그 강등이라, 두 상태는 카운터
  (`bars_no_trade`·`bars_missing`)로만 남는다.
- **조용한 초는 `MISSING`이지 `NO_TRADE`가 아니다.** `NO_TRADE` 는 그 초 전체에 대한 *이벤트 시각*
  liveness 확인을 요구하는데, KIS 스트림은 체결 사이에 아무것도 보내지 않는다(PINGPONG 은 시장
  시각이 없는 전송 프레임).
- **NXT(`H0NXCNT0`)는 관측만 하고 KRX 봉에 합치지 않는다.** `bars` 스키마에 venue 열이 없어
  합치면 아무도 정의한 적 없는 통합 시세를 주장하게 되고, 따로 쓰면 커밋 키
  `(instrument_id, ts_ns, revision)` 가 충돌한다. 통합 규칙은 열린 계약 질문이다.
- **해외(`HDFSCNT0`)는 이 슬라이스에서 봉을 만들지 않는다.** `TickAggregator` 의 turnover 는
  `price x size` 이고 스케일 불일치를 거부하는데, 해외 가격은 `ZDIV` 소수자리를 갖고 수량은 정수
  개수다. `--market US` 는 조용히 빈 결과를 내는 대신 명시적으로 부팅을 거부한다(소유 = S8 E-3).
- **구독 한도는 wire 단위.** KR 1종목 = 3구독(`H0STCNT0`+`H0NXCNT0`+`H0STASP0`), US = 2구독.
  `Allocator::new(limit)` 의 단위가 구독 수이고, `HotSet::apply` 가 `Demand.weight` 를 자기 config 의
  피드 수로 다시 채운 뒤 모든 성공 배분에서 `targets.len() <= limit` 을 런타임 검사한다
  (위반 = 오류; KIS 거부로 발견하지 않는다). 기본 40 → KR 13종목(39) + 1 잔여.
- **bounded 채널만.** 가득 차면 대기하고 `SessionMetrics::backpressure_waits` 를 올린다. 프레임을
  버리지 않는다(`IMP-CODE-RULES` §8).
- **재접속** `1,2,4,8,16,30s` 뒤 30s 고정. 카운터는 *연결 성공* 이 아니라 `stable_after`(기본 60s)
  이상 유지된 세션 뒤에만 리셋한다 — accept 후 즉시 끊는 서버에서 hot loop 가 되지 않도록.
- **시계는 인자.** 벽시계를 읽는 함수는 `stock_stream::wall_clock_ns()` 하나뿐이고, 커널 경로는
  전부 `now_ns` 를 받는다. 되돌아간 시계는 마지막 값으로 고정하고 `clock_regressions` 로 센다.

## 4. 실행

```bash
cargo run -p stock-stream -- \
  --env-file env/trade.env --market KR \
  --symbols 005930,000660 --lake-root data/lake/canonical --dry-run
```

| 플래그 | 뜻 |
|---|---|
| `--env-file` | `KIS_ENV`·`KIS_APP_KEY`·`KIS_APP_SECRET`(+ 선택 `KIS_BASE_URL`). 계좌 변수 있으면 부팅 거부 |
| `--market` | `KR` 만 지원(§3 해외 항목) |
| `--symbols` | 초기 HOT 목록. S8 D 라이프사이클 배선 전까지의 임시 입력이며 `ON_DEMAND_UI` 등급으로 들어간다 |
| `--lake-root` | `data/lake/canonical`. `--dry-run` 이면 생략 가능 |
| `--session-date` | `YYYY-MM-DD`, 기본 = 거래소 현지 오늘 |
| `--dry-run` | 접속·구독·파싱·집계까지 하고 **커밋 0** |

> **실계정 스모크(paper 포함)는 대표님 승인 뒤에만 한다.** 이 crate 의 자동 테스트는 전부
> 오프라인이며(로컬 mock WS/HTTP 서버) 실제 KIS 엔드포인트에 접속하는 테스트 경로는 없다.
> 승인 전에는 `--dry-run` 도 실행하지 않는다 — approval 교환 자체가 실계정 API 호출이다.

## 5. 검증

```bash
cd rust
cargo test -p stock-stream          # golden 4파일 50
cargo clippy -p stock-stream --all-targets -- -D warnings
cargo fmt -p stock-stream --check
```

골든: `tests/golden_session.rs`(14 — approval 3·구독 페이로드/간격·targets diff·PINGPONG·사다리
1,2,4,8,16,30(가상 시계)·안정 리셋·드롭 서버 재접속·shutdown·backpressure) ·
`tests/golden_pipeline.rs`(9 — fixture → 1초봉 → 커밋 → reader 대조·dedup·호가 3상태·ACK·malformed·
시퀀스 상태·세대 CAS·mock 서버 종단) · `tests/golden_hot.rs`(13 — 피드 매핑·diff·wire 단위 한도
경계·capacity breach) · `tests/golden_env.rs`(14 — 부트 가드·URL 정합·마스킹·env 파서·세션 자정).

프레임 fixture 는 `stock-provider/tests/fixtures/feed/` 를 **읽기만** 한다(복사본 금지).
