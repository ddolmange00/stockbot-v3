# 모의 한 종목 매수·매도 시험 — 실행 절차 (2026-10-13)

정민님 지시(02:1x·02:4x, 리드 46 전달): "오늘은 간단하게 모의투자 매매 중간에 매수·매도 되는지 한 종목 시험 정도만". 도구 = `stock-host` bin `kis-paper-one-name`(feature `kis-paper-order` 전용, 릴리스 제외). 코드 = `rust/stock-host/src/execution/paper_one_name.rs` 모듈 문서.

## 1. 무엇을 하나

- 005930 1주. 매수 = 매도1호가(ask)에 지정가, 매도 = 매수1호가(bid)에 지정가. 각 주문은 **한 번만** 보낸다.
- 60초 안에 체결되지 않으면 남은 수량을 취소한다. 취소가 `EGW00201`(초당 한도, 확정 거부)로 막힌 경우만 2초 간격으로 최대 3번 다시 보낸다.
- 응답이 모호하면(`AmbiguousSubmit`) 다시 보내지 않는다. 잔고와 일별주문으로 20초 동안 확인하고, 그래도 확인되지 않으면 `UNKNOWN`으로 끝내 사람에게 넘긴다.
- 매도가 끝나지 않아 보유가 남으면 `HOLDING_LEFT`로 끝낸다. 리드(46)에게 알리고 자동 재시도는 하지 않는다.
- 주문 전에 확인하는 것:
  - KST 10:05–10:30 창 안인지
  - 정규장이고 15분 뒤에도 정규장인지
  - 킬이 `CLEAR`인지(읽기만 한다)
  - 대회 종목 목록에 있는지
  - 그 종목에 걸린 미체결 주문이 없는지
  - **VI가 `CLEAR`인지**(`FHKST01010100`의 `vi_cls_code`; 46 요청)
  - 호가가 읽히는지
  - 매수가능금액이 충분한지
  - `preflight_with_paper` 13개 검사를 통과하는지
- 쓰는 곳은 `--report` 파일 하나뿐이다. `runtime.sqlite`는 킬을 읽을 때만 열고 `query_only`로 연다. `execution.sqlite`·lake·토큰 캐시에는 쓰지 않는다(토큰은 메모리에만 둔다 → 알림톡 1건). 러너의 장부에는 행이 생기지 않는다.

## 2. execd와 같은 것 / 다른 것

| 항목 | execd와 같음 | 다름 (이유) |
|---|---|---|
| 주문 전송 | `KisPaperOrderSender::submit_cash_order`·`submit_rvsecncl`(PaperService의 worker가 부르는 함수), 재전송 0 | — |
| 사전 검사 | `preflight_with_paper`. 권한(`KIS_PAPER`·계정·승인자), lot·화폐 단위·stale 기준은 같은 `shadow_config.v1`(`ShadowConfig::paper_frame`)에서 가져온다 | — |
| 킬 | `RuntimeKillReader`(읽기 전용) | `CLEAR`가 아니면 매수 전에 거부한다(fail-closed) |
| 시세 | 파서는 같다: `stock_stream::tape::parse_kr_book` → `composition::quotes::preflight` | **원천이 다르다.** execd는 lake 테이프를 쓰는데, 10-12 기준 005930이 테이프에 없었다(quotes 39종목, bars 20종목). 그래서 도구는 모의 호스트에 `FHKST01010200`을 직접 묻는다 |
| 계좌 진실 | — | execd는 체결통보 채널이 끊기면 `DEGRADED`로 본다(현재 HTS ID가 거부되어 끊김). 도구는 통보 소켓을 열지 않고, 잔고 변화와 일별주문으로 자기 주문의 체결을 직접 확인한다. 계좌 진실은 매수가능 응답이 신선한지로 판정한다 |
| 전송 권한 | — | env의 `KIS_PAPER_SUBMIT=0`은 execd용으로 그대로 둔다. 도구는 `--confirm-paper-one-name-test`가 있을 때만 `PaperCredentials::with_cli_submit`(feature `order` 전용)으로 보낸다. 이 플래그가 없으면 리허설이다: 모든 조회와 preflight는 돌지만(confirmed로 가정해 판정만 본다) 주문은 보내지 않는다 |

## 3. 시험 수칙 (33 검수 F §3, 46 전달 — F-1~5가 고쳐지기 전까지)

1. 시험 중에는 restart·배포를 하지 않는다.
2. 모의 보유가 있는 동안 정지하지 않는다. 정지가 필요하면 먼저 kill을 건다.
3. 시험 동안 데스크에서 사람이 ESCALATION·UNKNOWN을 지켜본다.
4. 마감 전에 청산되었는지, 미체결이 0인지 확인한다(도구 결과의 `holding_after`와 일별주문).
5. **시험 뒤 정지가 필요하면 관리자 `stockctl stop`을 쓴다.** 설치된 운영 버튼의 모의 보유 검사가 닫힌 lot(0주 행)과 종결된 주문까지 보유·미체결로 센다. 그래서 1왕복 뒤에는 버튼의 'shadow stop'이 계속 거부된다. 고침은 4d67eaf1이고 다음 설치에 들어간다.
6. **모의 매도 상태가 UNKNOWN이면 기다리지 말고 KIS 화면(모의투자 HTS·앱)에서 바로 확인한다.** 대상은 도구의 종료 코드 6, 또는 러너 경로의 UNKNOWN 매도다. 러너 경로는 lot이 `unknown_escalate_after_ms`(10분) 동안 묶이고, 그동안 손절 판단도 사람 보호 명령도 막힌다(검수 D 교차 D-X1, 원장 SB-50; 46 2026-10-13).
7. 열린 문제: execd도 같은 앱 키로 5초마다 잔고와 매수가능을 조회한다. 시험이 진행되는 1~2분 동안 execd의 잔고 응답에 005930 1주가 보이는데, 이것이 execd 대조에서 외부 보유로 기록되는지 확인해야 한다. SUBMIT=0이라 모의 장부가 열리지 않은 상태로 보이지만 실측하지 않았다. 시험 뒤 execd 상태와 경고를 확인한다.

## 4. 실행 (46이 1회성 예약 작업으로 실행)

```text
cargo build --release --locked -p stock-host --bin kis-paper-one-name --features kis-paper-order
```

빌드는 자기 target에서 한다. 산출물은 `C:\stock\bin`에 넣지 않는다.

리허설(아무것도 보내지 않음, 10:05 이전 창으로 확인 가능):

```text
kis-paper-one-name --shadow-config C:/stock/deploy/shadow_config.json --shadow-config-sha256 <stockctl.toml의 값>
  --runtime-db C:/stock/state/runtime.sqlite --account KR-PAPER-1 --code 005930 --qty 1
  --report C:/stock/logs/ops/paper-one-name-rehearsal-<stamp>.json --window 09:30-10:30
```

**리허설 직후 판정 (46 2026-10-13):** 도구는 토큰 캐시를 쓰지 않으므로 같은 앱 키로 토큰을 새로 발급한다. KIS는 6시간 안에 재발급하면 기존 토큰을 돌려준다고 알려져 있으나, 모의 서버에서 실측하지는 않았다. 그래서 리허설 직후 execd 로그를 본다.
- `AuthFailed`·토큰 오류(`EGW00121`·`EGW00123`)가 없으면 본 시험으로 간다.
- 있으면 본 시험을 미룬다.

리허설 보고 파일에서 함께 확인할 것:
- `vi`·`book_before_buy` 단계가 읽혔는지. 시계가 어긋나 있으면 '호가 없음'으로 거부된다.
- `preflight_buy`가 permit인지.

본 시험(10:05–10:30):

```text
kis-paper-one-name ...(같은 인자)... --report C:/stock/logs/ops/paper-one-name-<stamp>.json --confirm-paper-one-name-test
```

종료 코드:

| 코드 | 뜻 |
|---|---|
| 0 | 왕복 완료 |
| 2 | 인자·설정 오류 |
| 3 | 보내기 전에 거부, 보유 없음 |
| 4 | 매수가 체결되지 않아 취소함, 보유 없음 |
| 5 | 보유가 남음 → 46에게 알림 |
| 6 | 주문 상태를 알 수 없음 → 사람이 계좌 확인 |
| 7 | 리허설 통과 |

표준출력에는 요약 1줄을 쓰고, 보고 파일에 단계별 기록을 남긴다. 보고 파일이 이미 있으면 덮어쓰지 않는다. 쓰기에 실패하면 보고 전문을 표준출력으로 낸다.

## 5. 확인 안 됨 [U]

- 모의 호스트가 `FHKST01010200`·`FHKST01010100`에 응답하는지: 옛 Python 탐침이 모의에서 응답을 받은 기록은 있다. 이 도구로는 처음 묻는 것이고, 응답이 없으면 주문 없이 끝난다.
- 모의 일별주문(`VTTC0081R`)이 행을 주는지: 옛 탐침에서는 체결 뒤에도 비어 있었다. 그래서 체결은 잔고로 판정한다.
- 잔고에 체결이 반영되는 지연 시간: 반영이 늦으면 60초 판정이 늦어진다.
