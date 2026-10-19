# 모의투자(KIS 모의 · 한투모투배틀 AI리그) 키 받는 날 런북 — 2026-10-11 (2a)

> 요청: PM 97(2026-10-11 "모의투자 레인 + 브로커 조회 완성"). 근거 = 코드(본선 `2ac1fc8f` 시점), 설치본(`C:\stock`, 10-11 09:02
> 설치 20261011b), 대회 1차 규정(한국투자증권 모의투자 대회 페이지 `vts3.koreainvestment.com/vts/#/univ/info/1` 의 '대회규정'·
> '수상규정' 탭과 가이드북 PDF `static2.einfomax.co.kr/html/investment/hantoo/univ_guidebook.pdf`, 2026-10-11 14:4x KST 열람).
> 이 문서를 쓰며 한 일 = 읽기 전용 확인뿐: 주문 0 · 재기동 0 · env 파일 열람 0(템플릿 `env/kis-paper.env.example` 만) · 운영 DB
> 쓰기 0. 데스크 GET(127.0.0.1:9120)과 토스 저장소 읽기 전용(`mode=ro`) 조회 1회, 전후 운영 DB 크기·수정 시각 불변 확인.
> 계획 원문은 `plan/LIVE.md` LIVE-13(가동 절차·꺼둔 채 선언 절차)이다. 이 문서는 그 절차를 **이 PC 의 실제 배치**에 맞춰
> 실행 순서로 옮기고, 거기서 어긋난 곳(§8)과 새로 찾은 위험(§9)을 적는다.

## 0. 10-14 전송 켜기 순서 (리드 46 2026-10-13 15:5x 결정 — 아래 S5~S7·되돌리기의 `SUBMIT` 줄을 대신한다)

- **전송 권한은 `deploy.toml` 의 `[[paper]] submit` 이 정한다**(SB-38, `rust/stock-broker-kis/src/config.rs`
  `with_deployment_submit`). 키 파일의 `KIS_PAPER_SUBMIT` 값은 읽지 않는다(있으면 '배포가 정한다'는 경고만).
  아래 표의 'env `KIS_PAPER_SUBMIT=1`/`0` + 재기동' 은 모두 '`[[paper]] submit = true`/`false` + 재기동' 으로 읽는다.
- 정민님 조건 둘('1종목 시험 통과'·'통합 설치 통과') 중 첫째는 10-13 14:22 직접 왕복으로 충족(005930 매수 233,500 →
  매도 233,000, 보유 0).
- 순서:
  1. 10-14 07:00 설치 — `[[paper]]` 는 `submit` 없이(= false).
  2. 첫 1시간 점검에서 `C:\stock\state\paper_venue_status.json` `order_capability` OK 와 `notices_connected` true 확인.
  3. 리드가 `C:\stock\etc\deploy.toml` `[[paper]]` 에 `submit = true` 를 넣고 'STOCK Ops shadow restart' 로 재기동 —
     09:00 전. 메모리 사전 점검에 걸리면 08:50 까지 기다리고, 안 되면 보고하고 꺼 둔다.
  4. 장 첫 주문의 체결과 일별 주문(`VTTC0081R`) 행은 리드가 확인한다(S7).
- 10-14 10:05 `kis-paper-one-name` 시험은 필수가 아니다. 도구는 리허설에서 빌드해 둔다(설치 release 커밋과 같은 커밋 —
  아니면 session revision pin mismatch).

## 1. 정민님이 할 일 (최소 단계)

| # | 할 일 | 언제 | 막히면 보이는 것 |
|---|---|---|---|
| ① | **AI리그 참가 신청 확인.** 한투 앱/홈페이지 → 모의투자 → 대학생 모의투자대회 → 참가신청, 리그 = 'AI리그(OpenAPI 활용)'. 아직이면 **오늘(10-11) 신청** — 가이드북 FAQ "대회 참가 신청일 기준 다음 영업일에 적용"이라 오늘 신청 = 10-12(월)부터 집계, 내일 신청 = 10-13부터. 참가기간 09-21~10-31. AI리그는 개인·팀 리그와 중복 참여 불가 | 오늘 | — |
| ② | **대회 계좌용 모의투자 앱키·시크릿 발급**(KIS Developers) + HTS ID 확인. 로그인 때 '참여하실 모의투자'(상시 모의투자·대학생 모의투자대회 등)를 고르는 구조라(가이드북 4장) 대회 계좌가 상시 모의투자 계좌와 따로일 가능성이 높다 — 앱키를 **대회 계좌로** 받아야 한다. 대회 계좌↔앱키 연결 방식은 공식 문서에서 찾지 못함 `[U]` → 한투 문의 권장 | 키 받는 날 | 다른 계좌의 키면 ⑦의 1억 대조가 어긋날 수 있음 |
| ③ | **키 파일 만들기**: `C:\Users\ddolm\orca\stockbot-v3\env\kis-paper.env.example` 을 같은 폴더에 `kis-paper.env` 로 복사해 아래 7줄을 채운다. `KIS_PAPER_SUBMIT=0` 그대로 둔다. 다른 키(`KIS_APP_*`·`KIS_QUOTE_*`·`ENABLE_TRADING`·`CONFIRM_LIVE_TRADING`)는 넣지 않는다. **값을 채팅·문서에 쓰지 않는다**(Claude 세션은 env 파일을 읽지 못하게 막혀 있다). 빈 값으로 미리 만들어 두지 않는다(빈 키 = 형식 오류로 보인다) | 키 받는 날 | 데스크 모의투자 탭 venue `DISABLED` + `PAPER_ENV_MISSING`(파일 없음·경로 틀림) · `PAPER_ENV_FORBIDDEN_KEY`(금지 키 섞임) · `PAPER_ENV_INVALID`(빈 값·형식) |
| ④ | **승인 4건**(각각 따로): (a) 다음 설치에 `[[paper]]` 선언 포함 (b) 읽기 전용 프로브 1회 (c) Shadow 기동(전송 꺼짐 `SUBMIT=0`) (d) `SUBMIT=1` 로 바꿔 재기동 | 단계마다 | — |
| ⑤ | **대회 계좌에서 손으로 매매하지 않기.** 보유가 있으면 봇 장부가 열리지 않는다(무보유 시작 규칙). 규정의 불공정 매매 조항과도 엮이지 않게 | 대회 내내 | 계좌 `EXCLUDED` `PAPER_ACCOUNT_HOLDINGS_PRESENT` |
| ⑥ | 프로브·첫 기동 때 카카오 **알림톡(토큰 발급 알림)** 이 오면 정상 | — | — |
| ⑦ | **첫 개설 기록의 예수금 = 1억** 확인(리드가 대조해 보고). 다르면 키가 대회 계좌가 아닐 가능성 | `SUBMIT=1` 뒤 | — |

키 파일 7줄(이름만 — 템플릿 `env/kis-paper.env.example` 과 같다):

| 키 | 채울 것 |
|---|---|
| `KIS_PAPER_APP_KEY` | 모의투자 앱키 |
| `KIS_PAPER_APP_SECRET` | 모의투자 앱시크릿 |
| `KIS_PAPER_ACCOUNT_NO` | 대회 계좌 종합계좌번호 **앞 8자리** |
| `KIS_PAPER_ACCOUNT_PRODUCT_CODE` | 계좌번호 **뒤 2자리** |
| `KIS_PAPER_HTS_ID` | HTS ID — 체결통보(웹소켓) 구독 키. 비우면 체결통보가 없어 venue 가 'execution notices not connected' 로 신규 위험 준비 안 됨(`shadow_config.rs:1036-1037`, `kis_venue.rs:2425-2435`) → 사실상 필수 |
| `KIS_PAPER_ENV` | `paper` |
| `KIS_PAPER_SUBMIT` | `0` (§2 S6 에서 `1`) |

## 2. 전체 순서 — 누가 · 무엇 · 확인 · 실패 증상

### 지금 상태 (2026-10-11 15:00 실측)

| 항목 | 상태 | 근거 |
|---|---|---|
| 코드 | 완성(LIVE-13 U1–U6, 꺼둔 채 선언 = `2cb16017`) | `plan/LIVE.md:24` |
| `[[paper]]` 선언 | **없음** — `[deployment] paper_identity_exemption = { approved_by = "대표님", decided_on = "2026-10-05" }` 와 두 플래그 false 는 이미 있음 | `C:\stock\etc\deploy.toml:237-240` |
| `kis-paper-probe.exe` | **미설치** | `C:\stock\bin` 에 없음 |
| `stock-execd.exe` | 기본 빌드(`kis-paper-order` 없음) | 미선언이면 기본 빌드 유지 `scripts/ops/deploy/deploy-20261006.ps1:1160` |
| 키 파일 `env/kis-paper.env` | **없음**(예시만) | 파일 이름만 확인 |
| 러너 | **정지** — 작업 'STOCK Rust runner' 10-04 22:16 이후 미실행, `/api/v1/stack/health` 503(전 서비스 EXITED). 모의 venue 는 Shadow 스택의 execd 안에서만 열린다 → **키 날 = Shadow 기동 승인과 묶인다** | 작업 스케줄러·`/api/v1/stack/health` |
| 데스크 모의투자 탭 | "모의 계좌 미선언 — 배포 설정에 paper 선언이 없고 러너 상태 파일(paper_account_status.json)도 없음"(정상) | `/api/v1/runtime/paper-accounts` |
| 대회 목록(lake) | 351 = KOSPI200 201 + KOSDAQ150 150, generation 1, 지수별 응답 sha 1개, 0220W0 포함 · 배포 KR 유니버스 2,854 안에 351 전부 | §5 |

### 실행 순서

**순서 제약**: 프로브와 모의 execd 는 설치 스크립트가 **시작할 때** `deploy.toml` 에 `[[paper]]` 가 있어야만 단계 a 에서
빌드된다(`deploy-20261006.ps1:247-253` `$PaperDeclared`, 빌드 `:1138-1160`). 그래서 '프로브 → 선언' 순서는 불가하고
**선언 → 설치 → 프로브** 다. 키가 다음 설치보다 먼저 오면 cargo 슬롯에서 프로브만 따로 빌드해 1회 실측한다
(`cargo build --release --locked -p stock-broker-kis --bin kis-paper-probe --features net` — `net` 만, 주문 코드 없음
`rust/stock-broker-kis/Cargo.toml` `[[bin]]`·`[features]`). (PM 97 결정 2026-10-11: 이번 자동 설치에는 넣지 않고 다음 설치에 포함.)

| 단계 | 누가 | 무엇 | 확인 | 실패 시 증상(사유 코드) |
|---|---|---|---|---|
| S1 | 리드 | `C:\stock\etc\deploy.toml` 에 §3 블록 추가 — **다음 설치 스크립트 시작 전** | 설치 로그에 `cargo build … kis-paper-probe … net`·`cargo build … stock-execd … kis-paper-order` 두 줄 · deploy init WARNING 2줄(모의 예외로 실행 `deploy.rs:2412-2417`, kis-paper-order 빌드 필요 `deploy.rs:2428-2433` — 예상된 경고) | deploy init 거부(§4) → 단계 f 중단 · `[[paper]]` 줄이 `^\s*\[\[paper\]\]\s*$` 에 안 맞으면(같은 줄 주석 등) 빌드 안 함 |
| S2 | 설치(자동) | 단계 a 가 probe·모의 execd 빌드, f 가 설치·`stockctl deploy init` → `shadow_config.json` 에 `paper` 목록 | `C:\stock\bin\kis-paper-probe.exe` 있음 · `C:\stock\deploy\shadow_config.json` 에 `"paper"` 키 · `host_deployment.json` `credentials.paper_identity_exemption` · 설치 뒤에도 `deploy.toml` 에 `[[paper]]` 블록 그대로(단계 f 는 정해진 줄만 고쳐 쓰므로 남아야 하지만 미확인 — 한 번 볼 것) | execd 가 기본 빌드로 남으면 기동 뒤 venue `DISABLED` `PAPER_ORDER_FEATURE_ABSENT` |
| S3 | 정민님 | 키 파일(§1 ③) — S2 전후 언제든 | 세션은 파일 존재만 확인(`Test-Path`), 값 안 읽음 | §1 ③ 의 `PAPER_ENV_*` |
| S4 | 리드(1회성 예약 작업) | 읽기 전용 프로브 1회, **주문 0**: `C:\stock\bin\kis-paper-probe.exe --env-file C:/Users/ddolm/orca/stockbot-v3/env/kis-paper.env --token-cache C:/stock/state/kis-paper --ws-seconds 30` (`--token-cache` = `[[paper]].token_cache_dir` 과 같게 — execd 가 같은 토큰을 이어 씀, 토큰 파일 이름 = 앱키·시크릿 지문 `rust/stock-broker-kis/src/net/mod.rs:194,204`) | 출력 JSON(비밀 없음 `kis-paper-probe.rs:11-13`): `orders_sent` 0 · `submit_mode` `would_submit_only` · `token.ok` · `balance.ok`(`VTTC8434R`) · `buying_power.ok`(`VTTC8908R`, 시장가 구분 `ORD_DVSN=01`) · `daily_ccld.ok`(`VTTC0081R`, 오늘 행 0 정상) · `notice.ok`(`H0STCNI9`, 30초) · 잔고 보유 0 | 종료 코드 `2` = 인자·자격증명 거부(env 형식·금지 키) · `1` = 토큰 못 받음(키·시크릿 틀림·모의 키 아님·발급 한도) · `0` = 실행됨, 단계별 `ok:false` 를 본다(`kis-paper-probe.rs:18-19`). 잔고에 보유가 보이면 무보유 시작이 깨짐 → 정민님 결정 |
| S5 | 정민님 승인 → 리드 | Shadow 기동(`SUBMIT=0` 그대로). 기동 절차 자체는 Shadow 준비표 소관(33, `docs/research/2026-10-11-shadow-readiness.md`). 모의 쪽은 execd 가 기동 때 env 파일을 한 번 읽는다 | `C:\stock\state\paper_venue_status.json`(`paper_venue_status.v1`): `state` `ENABLED` · `order_capability` false · `degraded` 에 "order submission is off (KIS_PAPER_SUBMIT=0): would-submit only"(`rust/stock-broker-kis/src/error.rs:145`) · `C:\stock\state\paper_account_status.json`: `KR-PAPER-1` `EXCLUDED` `PAPER_ACCOUNT_NOT_OPENED` ("the broker cash is DEGRADED: …") · stack 로그 `PAPER_VENUE_STATUS`·`PAPER_ACCOUNT_STATUS` 줄 · 데스크 모의투자 탭 같은 내용. 모의 intent 0 · 전송 0 · Shadow READY 그대로 | venue `DISABLED` + `PAPER_ENV_MISSING` · `PAPER_ENV_FORBIDDEN_KEY` · `PAPER_ENV_INVALID` · `PAPER_ISOLATION_REQUIRED`(예외 줄이 사라짐) · `PAPER_ORDER_FEATURE_ABSENT`(기본 빌드) · `PAPER_SERVICE_START_FAILED`(토큰·네트워크) · `PAPER_VENUE_REFUSED` · `PAPER_DUPLICATE_ACCOUNT`(`shadow_config.rs:907-927`). `ENABLED` 인데 `degraded` 에 "contest list NOT_READY: …"(→ `contest_lake_root` 확인) · "execution notices not connected"(→ HTS ID·웹소켓) · "cash STALE/MISSING …" (`kis_venue.rs:2411-2445`) |
| S6 | 정민님 승인 → 리드 | **(10-13 대체: §0 — `deploy.toml` `[[paper]] submit = true` + 'STOCK Ops shadow restart'. 아래 env 줄은 옛 절차)** env 파일의 `KIS_PAPER_SUBMIT=1` 만 바꿔 재기동: `stockctl stop C:/stock/state --namespace stockbot-shadow --runtime-sid <deploy.toml [identities].runtime_sid> --account KR-SHADOW-1 --config C:/stock/deploy/stockctl.toml`(설치 스크립트 `Stop-Stack` 과 같은 명령 `deploy-20261006.ps1:573-600`) → `schtasks /run /tn "STOCK Rust runner"`. 순서 = 감시기('STOCK Stack watchdog') 끄기 → 데스크 내리기 → 러너 기동 → SERVING·테이프 적체 0 → 데스크 올리기 → 감시기 켜기(execd 부팅 중 데스크 부하 = lease 실패 전례 2026-09-29; 감시기는 9120 이 내려가면 데스크를 되살린다). 설치 스크립트의 Shadow 단계(`-Step b,c,h,j,k`)가 같은 순서를 정본으로 갖고 있다(`deploy-20261006.ps1` 머리말) | venue `order_capability` true · `new_risk_ready` true(현금 HEALTHY·체결통보 연결·목록 OK) · 첫 HEALTHY 현금 + 신선한 잔고 보유 0 → 계좌 `OPEN` · `C:\stock\state\paper_account_openings.jsonl` 첫 줄(`paper_account_opening.v1`: `opening_cash` = 잔고 `VTTC8434R` 의 예수금총금액 `dnca_tot_amt` `kis_venue.rs:1860-1878`·`inquiry.rs:272-273`, TR·as_of·config sha) → **`opening_cash` raw 100000000 · scale 0 (1억 원)과 대조**(정민님 결정 10-10) · 다음 틱부터 모의 intent·`execution_broker_submits` 행 | `EXCLUDED` `PAPER_ACCOUNT_HOLDINGS_PRESENT`(보유 있음) · `PAPER_ACCOUNT_NOT_OPENED` 문장(`shadow_config.rs:3926-3991`): "execd has sent no broker cash …" / "the broker cash is STALE·MISSING·DEGRADED: …" / "holdings unconfirmed: no fresh balance answer" / "… quantity is unreadable" / "the broker states no deposit" / "the deposit is zero: the account is not funded"(대회 미신청 계좌·잘못된 계좌) · venue `degraded` "the paper account cannot take orders (40910000)"(계좌 해지·대회 종료 `kis_venue.rs:1761-1762`) · "the broker refused the access token" |
| S7 | 리드 | 첫 주문들로 `[U]` 확인: 체결통보 매수/매도 코드(`SELN_BYOV_CLS`)·거부 코드(`RFUS_YN`)·취소 확인(`ACPT_YN`)·`ODNO` 0 채움과 일별 재시작·`KRX_FWDG_ORD_ORGNO` 고정 여부(`kis_venue.rs:49-60`, 프로브로는 주문이 없어 못 본다) | 첫 체결 뒤 `execution_broker_submits`·체결·잔고 대조가 맞음 · 데스크 모의투자 탭 수상 조건 추적 | 대조 불일치 = 그 종목 신규 위험 보류(기존 경로). 이상하면 `SUBMIT=0` |

### 되돌리기

- **전송만 멈춤**: `deploy.toml` `[[paper]] submit = false`(10-13 전: env `SUBMIT=0`) + 재기동 → 열린 장부는 러너에 남고 신규 위험 `NOT_READY`, 전송 0(`plan/LIVE.md:34`).
  **주의**: 전송이 꺼지면 **보호 청산 주문도 브로커로 나가지 않는다** — `order_capable()` 이 `SUBMIT=0` 이면 모든 전송을 거절한다
  (`rust/stock-broker-kis/src/net/service.rs:338-346`). 보유가 있는 상태에서 `SUBMIT=0` 으로 내리면 그 보유는 봇이 지키지 못한다 —
  §6·§9 ⑤.
- **venue 끄기**: env 파일을 치우고(이름 바꾸기) 재기동 → `DISABLED` `PAPER_ENV_MISSING`. 같은 주의(열린 lot 은 러너에 남지만 보낼 길이 없다).
- **선언 제거**: `[[paper]]` 를 지우고 재설치 → 선언 전 상태. 열린 장부가 있었다면 그 계좌 기록은 `runtime.sqlite` 에 남는다.
- 어느 쪽도 Shadow READY 에 영향이 없다(U5b, `shadow_config` `a_paper_account_declared_before_its_key_is_off_and_shadow_is_ready`).
- **대회 리셋(1회, 10-12~10-16)** 은 브로커 계좌를 1억 현금으로 되돌리지만 봇 장부는 그대로다 → 쓰지 않는 것이 기본(§9 ①).
- **`SUBMIT=0` 은 첫 부팅에만, 멈춤은 kill 로**(리드 결정 ⓑ). 보유(execd 장부의 비종결 주문 또는 순보유 주식)가 있는데 `SUBMIT=0` 으로
  열면 모의 계좌 전체가 `DISABLED` `PAPER_SUBMIT_OFF_WITH_HOLDINGS`(Shadow 는 정상) — 보호 청산을 보낼 수 없는 venue 를 열지 않기 위해서다.
  **크래시로 남은 미전송 BUY** 도 비종결 주문이라 같은 상태가 되고, `SUBMIT=0` 인 동안은 재시작해도 계속 `DISABLED` 다.
  - 확인(읽기 전용): `stockctl health` 의 모의 계좌 행(`reason_code`), `execution.sqlite` `orders` 의 그 계좌 비종결 주문,
    `execution_broker_submits` 의 시도 행 유무(행 없음 = 보내기 전 크래시, 행 있음·응답 없음 = 브로커에 갔을 수 있음).
  - 빠져나가는 길(리드·정민님 승인 사항): **`SUBMIT=1` 로 한 번 기동**해 execd 가 남은 주문을 처리하게 한다 — 시도 행이 없는 주문은
    지금 시점의 preflight 로 다시 판단돼 전송되거나 거절되고, 시도 행이 있는 주문은 UNKNOWN → 브로커 대조로 해소된다. 보유가 남아 있으면
    그 뒤로 보호 청산이 정상 동작한다. 그 주문을 보내고 싶지 않다면: 지금은 '보내지 않은 의도를 감사 경로로 포기'하는 명령이 없다 —
    후속 과제(시도 행이 없는 INTENT/PREFLIGHT 를 감사 명령으로 종결) 제안, 그 전까지는 위 한 가지뿐이다.
  - 장부 대조로 자동 해소하지 않는 이유: 보내기 전 크래시(시도 행 없음)와 보낸 뒤 응답 전 크래시(시도 행 있음)는 가를 수 있지만, 후자를
    `SUBMIT=0` 에서 닫으면 브로커에 남은 주문을 장부가 잃는다 — fail-closed 를 유지한다.
- **pause 와 kill 의 차이(현재 동작)**: execd 는 전송 직전 **kill 만** 다시 읽는다(`execution/kill_source.rs`). pause 는 러너의 신규 위험
  계획(admission)에서만 막고, 이미 admission 을 지나 execd 에 넘어간 주문은 멈추지 않는다. 지금 나가려는 BUY 까지 멈춰야 하면 kill 을 쓴다.
  execd 도 pause 를 다시 보게 할지는 리드 결정(작은 변경 — 판독기가 pause 를 함께 읽으면 된다).
- **kill 판독기가 런타임 DB 를 못 읽을 때**(잠금 250 ms 초과·파일 없음·행 모순): 진짜 kill 이 아니라 `KILL_SOURCE_UNREADABLE` 로 따로
  표시되고(execd 틱 보고 `faults`), 신규 BUY 는 거절되지 않고 **보류**(큐에 남아 다음 틱 재시도), 보호 청산은 kill 아래처럼 나간다.

## 3. `[[paper]]` 선언 블록 — 이 PC 의 실제 경로

```toml
[[paper]]
account_id = "KR-PAPER-1"
venue = "KIS_PAPER"
market = "KR"
env_file = 'C:/Users/ddolm/orca/stockbot-v3/env/kis-paper.env'
token_cache_dir = 'C:/stock/state/kis-paper'
approved_by = "대표님"
contest = "hantoo_mtb_2026"
contest_lake_root = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical'
cost_schedule = "KR-KIS-PAPER-CONTEST-2026"
cost_effective_from = "2026-10-12"
submit_wait_ms = 5_000
refresh_every_ms = 5_000
cash_max_age_ms = 30_000
cash_validity_ms = 60_000
unknown_escalate_after_ms = 600_000
notice_backoff_ms = 5_000
buying_power_probe = ["005930", 262_000]
```

| 키 | 값의 근거 |
|---|---|
| `env_file` | 이 PC 의 env 파일은 전부 저장소 `env/` 에 있다(`deploy.toml` `collector_env_file`·`[broker_view] env_file`), 템플릿도 "env/kis-paper.env 로 복사". `env/*.env` 는 git 제외(`.gitignore:19`). `C:/stock/env/` 는 **없다** |
| `token_cache_dir` | 서비스 상태 폴더 `C:/stock/state`(`[paths] state_dir`) 아래. 없으면 토큰을 처음 쓸 때 만든다(`rust/stock-broker-kis/src/token.rs:252-253`). `C:/stock/data/` 는 **없다** |
| `contest_lake_root` | `deploy.toml [paths] lake_root` 와 같은 값 — 대회 목록 파티션 `relations/source=krx_index/period=2026` 이 여기 있다(§5) — 2026-10-18 KRX 지수 홈페이지 수집기 삭제(약관, 1fb6f5c9e): 이 파티션은 저장분만 읽고 새로 쓰지 않음(KR 지수 편입 일반 = `source=kis_master_index`). 예시 값 `C:/stock/data/lake/canonical` 은 **없는 폴더** → 그대로 쓰면 execd·러너가 목록을 못 읽어 모의 신규 위험이 영구 `NOT_READY`(`kis_venue.rs:2549-2555`) |
| `approved_by` | 모의 예외 줄과 같은 승인자 |
| `cost_schedule`·`cost_effective_from` | 대회 비용표 버전 문자열이 코드와 같아야 한다(`kis_venue.rs:252`). 대회 시작 10-12(§5 규정 원문) |
| 주기 6개 | `operator.example.toml:269-274` 값 그대로(전부 `[U]` 선언값). 모의 REST 초당 1건 — 갱신 한 번 = 2호출 |
| `buying_power_probe` | 매수가능 조회의 종목·가격. 조회는 시장가 구분(`ORD_DVSN=01`, `inquiry.rs:142-147`)이라 가격은 수량 계산에만 쓰이고 주문가능현금에는 영향이 없지만, 예시 70,000 원은 005930 의 10월 종가(262,000~276,000, lake D1)와 동떨어져 현재가 근처로 고침(호가 단위 500 원 맞음) |

## 4. `stockctl deploy init` 이 `[[paper]]` 를 거부하는 조건 (리드 dry 검증용)

A. **파싱**(operator 파일): 모르는 키·빠진 키·타입 오류는 거부(`PaperVenueDecl` `#[serde(deny_unknown_fields)]` `shadow_config.rs:744-791`).
17개 키 전부 필수 — TOML 에는 null 이 없으므로 `token_cache_dir`·`buying_power_probe` 도 값을 적는다.

B. **실행 계정**(`deploy.rs:2372-2418` `paper_identity`):

| 조건 | 문장 |
|---|---|
| 예외 없음 + 두 플래그가 둘 다 true 가 아님 | "[[paper]] needs deployment.execd_has_broker_credentials = true and deployment.isolated_service_identity = true …" |
| 예외의 `approved_by` 공백·`decided_on` 날짜 아님 | "deployment.paper_identity_exemption needs a non-blank approved_by and a decided_on date (YYYY-MM-DD)" |
| 예외 + `isolated_service_identity = true` | "… beside isolated_service_identity = true: an isolated execd needs no exemption …" |
| 예외 + `execd_has_broker_credentials = true` | "… covers the [[paper]] venues' credentials alone: … must be false" |

C. **설정 검증**(`deploy init` 이 만든 `shadow_config.json` 을 `ShadowConfig::load` 로 다시 읽음 `deploy.rs:2819` →
`validated_paper` `shadow_config.rs:804-894`; 문장 앞머리는 모두 "shadow config: "):

| 조건 | 문장 |
|---|---|
| `account_id` 공백·앞뒤 공백 | "a paper account_id is blank or padded" |
| `account_id` 가 Shadow 계좌(`KR-SHADOW-1`·`US-SHADOW-1`)와 같거나 두 번 | "a paper account_id is another account's or declared twice" |
| `venue` ≠ `KIS_PAPER` | "a paper venue is not KIS_PAPER" |
| `market` ≠ `KR` | "a paper account trades KR (KIS 모의투자 cash equity)" |
| 그 시장에 Shadow venue 없음 | "a paper account's market has no Shadow venue to price its preflight" |
| `env_file`·`token_cache_dir`·`contest_lake_root` 중 상대 경로 | "… must be absolute" |
| 두 계좌가 한 env 파일 | "two paper accounts name one env file" |
| `approved_by` 공백 | "a paper account names no approver" |
| `contest` ≠ `hantoo_mtb_2026` | "a paper account names a contest this build does not define" |
| `cost_effective_from` 이 ISO 날짜 아님 | "a paper cost_effective_from is not an ISO date" |
| `cost_schedule` ≠ `KR-KIS-PAPER-CONTEST-2026` | "a paper cost_schedule is not the version of the contest's schedule" |
| 주기 6개 중 0 이하·넘침 | "every paper period must be a positive number of milliseconds" |
| `buying_power_probe` 코드가 KRX 코드 아님·가격 0 | "a paper buying_power_probe is a KRX code at a positive price" |

D. **deploy init 이 보지 않는 것**(기동 때에야 드러남 — 설정 검증은 "reads nothing"): env 파일 존재·내용(`deploy.rs:128`
"passed through, never read") · `token_cache_dir` 존재(없으면 만든다) · `contest_lake_root` 판독(execd venue `degraded` "contest list
NOT_READY" · 러너 `paper_account_status.json` `tradable_not_ready`) · execd 가 `kis-paper-order` 빌드인지(경고만).
**그래서 예시 경로(`C:/stock/data/lake/canonical`)는 deploy init 을 통과하고 기동 뒤에야 막힌다.**

E. dry 검증 방법:
1. 대회 목록 판독(lake 그대로, 쓰기 0): `PYTHONPATH=python .venv/Scripts/python.exe -c "from stockbot_io.contest_universe import load_contest_universe as L; print(len(L(r'C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical')))"` → `351`(2026-10-11 실측).
2. deploy init: `deploy.toml` 사본에 블록을 넣고 사본의 `[paths] output_dir` 만 scratch 폴더로 바꿔 `stockctl deploy init <사본>` —
   운영 `C:\stock\deploy` 를 건드리지 않는다. rehearsal 이 scratch 에서 러너를 부팅하므로 시간이 걸린다. **2a 는 실행해 보지 않음.**

## 5. 대회 규정 대조 (1차 출처, 2026-10-11 열람)

| 항목 | 규정 원문(요지) | 코드·데이터 | 판정 |
|---|---|---|---|
| 기간 | 참가 09.21~10.31, 대회 10.12(월)~11.20(금), 수상자 검증 11.23~11.27 | `surface_http/runtime/paper.rs:126-127` · `cost_effective_from` 2026-10-12 | 일치 |
| 집계 시작 | (가이드북 FAQ) "대회 참가 신청일 기준 다음 영업일에 적용" | — | 정민님 할 일 ① |
| 원금 | "대회 참가신청을 하면 자동으로 1억원(사이버머니)이 계좌에 입금" | 수익률 기준 1억 `paper.rs:132` · 장부 개설 = 첫 예수금(코드에 시드 없음) | 일치 — S6 대조 |
| 리그 | AI리그(OpenAPI 활용): 개인·팀 리그 중복 불가, 팀 불가 | — | 정민님 할 일 ① |
| 비용 | 거래소/코스닥 수수료 0.0140527% · 세금 0.20% (ETF 0.0146527%·세금 없음) | `kis_venue.rs:246-266`(ETF 는 대회 목록에 없음) | 일치 |
| 대상 | "코스피200 종목 및 코스닥150 종목(26.09.21 기준)", 대회 중 지수 변경과 무관하게 시작일 목록 유지(상장폐지·거래정지는 매매 불가일 수 있음) | lake 351 · 신규 위험은 목록 밖이면 `VENUE_INSTRUMENT_NOT_ELIGIBLE`, 목록 미독이면 `VENUE_UNIVERSE_NOT_READY`, 보호 청산은 항상 통과(`kis_venue.rs:2530-2571`) | 일치 — DAT-26 '잔여'는 이미 구현(§8) |
| 위험 종목 | "관리, 감리종목, 우선주, 유동성이 낮은 주식 등 리스크가 높은 종목은 투자대상에서 제외" · 초저가주(1,000원 미만) 거래 제한 | 351 중 10월 종가 1,000원 미만 0 · 우선주형 코드 0(실측) · 관리·감리는 러너 지정 게이트(kr_status) | 현재 해당 없음 |
| 주문 | 현금 매수/매도만(미수·신용·공매도 불가), 지정가·시장가·최유리·최우선 | 모의 어댑터 = 현금 주문 | 일치 |
| 거래시간 | 동시호가 08:30~09:00·15:20~15:30, 정규 09:00~15:30, 익일 예약 15:40~익일 07:30. NXT 언급 없음 | 러너 KR 세션 판정이 모의 계좌에 KRX 시간만 쓰는지 미확인 | `[U]` §9 ⑥ |
| 체결 | 실제 시장 체결이 생겨야 체결(더 공격적 가격도 즉시 체결 아님) · 상한가 매수/하한가 매도 = {(실제체결량/총호가잔량)×주문수량}×0.1 · "장 종료후 4시까지 … 미체결 주문에 대해 체결이 이루어질 수 있음" | DAY 만료 바닥 16:00(`kis_venue.rs:623` `PAPER_DAY_END_FLOOR_HHMMSS`) | 일치 — LIVE-13 U5b 의 16:00 `[U]` 해소 |
| 수상 조건 | 매매일수 5영업일 이상 · **거래금액(매도+매수) 5억 이상** · 5종목 이상 · AI리그 API 체결 5회 이상 — 모두 **체결 기준** · 수익률 마이너스면 시상 제외 · 동률이면 거래금액, 거래일수 순 | 데스크 추적 `paper.rs:120-133,294-358` 은 매수+매도 합계를 목표와 비교 | 일치 — 단 `[U]` 문구('매수+매도 합계인지 확인 전') 제거 필요(§8) |
| 수익률 | 총평가금액 = D+1예수금 + 당일매도 − 당일매수 + 유가증권 평가(수수료·세금 차감), 수익률 = (총평가 − 원금)/원금 × 100, 소수 둘째 자리 | `paper.rs:120-122` | 일치 |
| 리셋 | 대회 중 1회, 10.12~10.16 신청, 다음 장 시작 전 초기화, 매매일수·금액·종목수도 초기화 | 봇 장부는 리셋을 모른다 | §9 ① |
| 분할·병합·감자 | 거래정지 기간 매매 불가, **매매개시일 전영업일에 보유 수량 조정** | LIVE-12 재기준(af)은 원장 ex = 변경상장일 | §9 ③ |
| 권리(유·무상·배당) | "권리발생일에 권리 발생 금액을 **현금으로 입금** / 권리락 시 보유 수량 × (전일종가 − 권리락가격) 금액 보정" — 무상증자 신주가 아니라 현금 | LIVE-12 는 BONUS_ISSUE 를 수량 ×q 로 재기준 | §9 ③ |
| 시장 조치 반영 | "실시간 변경되지 않으며 … 최소 1일 이상 차이" | — | 참고 |
| 결제 | 3일 결제, 체결 즉시 재매수·재매도 가능 | 주문가능현금 = `VTTC8908R` `ord_psbl_cash` | 참고 |
| 불공정 | 동일 IP·복수 아이디·허수성·통정성·고의적 반복 단일종목 매매 = 수상 자격 박탈 | — | 참고 |
| 증빙 | 1~10위는 11-30(월) 17:00 까지 재학·휴학증명서 이메일 제출 | — | 정민님(해당 시) |

## 6. 모의 경로 안전 시험 현황 (LIVE-5·LIVE-12 기준)

방법: 읽기 전용 safety-auditor 1회(시험 본문까지 읽음, cargo 0) + 2a 가 핵심 주장을 코드로 직접 대조(✔ 표시). 약어: PE =
`rust/stock-host/tests/paper_execution.rs`, ED = `tests/execd_driver.rs`(`pa::` = `mod paper_audit`), SC = `tests/shadow_config.rs`,
RN = `tests/runner.rs`, KV = `src/execution/kis_venue.rs`, PF = `rust/stock-execution/src/preflight.rs`, NT = `rust/stock-broker-kis/src/net/tests.rs`.

**먼저 — 게이트가 HTTP 단의 '한 번만 보냄' 시험을 돌리지 않는다 ✔.** 게이트 = `cargo test --workspace --all-targets`(`scripts/verify_repo.py:525`)
인데, NT 의 `orders`·`service_tests` 모듈은 `stock-broker-kis` 의 `order` 기능에서만 컴파일된다(기본 `default = []`; stock-host 는 `net` 만
켜고 `order` 는 `kis-paper-order` 빌드에서만 `rust/stock-host/Cargo.toml:20,101`). 배포 스크립트도 그 기능으로 **빌드만** 하고 시험은 돌리지
않는다(`deploy-20261006.ps1:1153`, `scripts/` 에 `--features order` 시험 없음). 빠지는 것: 'POST 는 무엇이 와도 한 번', '답이 유실돼도 한 번',
'늦은 답 보관', '나가기 전 철회는 안 나감', '매도가 대기 중인 매수 앞', '`SUBMIT=0` 은 보내기 전 거절', 그리고 SC 의 env 거부 분기. → 다음
게이트에 `cargo test -p stock-broker-kis --features order` + `cargo test -p stock-host --features kis-paper-order --test shadow_config
--test paper_execution --test execd_driver` 추가를 권고(cargo 슬롯).

| # | 계약 | 상태 | 있는 시험(본문이 단언하는 것) | 빈 곳 |
|---|---|---|---|---|
| 1 | 애매한 전송 → UNKNOWN, 재전송 0, 증거로 확정, 시간 넘으면 운영자 | 부분 | PE `an_ambiguous_send_waits_in_unknown_recovery_until_reconciliation_names_the_order`·`an_ambiguous_send_is_named_only_by_a_unique_match_of_the_brokers_evidence`(접수 통보 1개 = 확정, 2개 = 운영자, +601초 운영자, 전송 1)·`every_refusal_and_a_request_that_never_left_reject_the_order_after_one_send` · NT `[order]` 2건 | 드라이버(`ExecdDriver::tick`) 단 미시험, 일별체결 행으로 확정(KV:2196-2209)·통보 채널 단절 중 확정(KV:2294-2321) 미시험 |
| 2 | 늦은 응답이 UNKNOWN 을 확정 | 부분 | PE `…unique_match…`(늦은 Accepted → 확정, 전송 1) · NT `[order]` | 늦은 Rejected·늦은 애매 분기 미시험. **코드 공백 ✔**: 주문 이름이 정해진 뒤 도착한 늦은 응답은 비교되지 않는다(`match_unknown` 은 UNKNOWN 일 때만 늦은 응답을 봄 KV:2084-2165) — 접수 통보가 다른 주문(수동 주문 등)을 잘못 짝지었으면 놓친다 |
| 3 | 중복 주문 0·반복 통보 무변화·재시작 재전송 0 | 충족(작은 공백) | PE 재구동 전송 0·거절 유형별 전송 1(재시작 포함)·`notices_fill_the_order_partially_then_fully_and_a_repeated_notice_moves_nothing`(통보 중복 제거, 재시작 뒤 리듀서도 제거) | 모의 경로의 중복 주문 계수기·다른 ODNO 증거 거부·`bind` 의 소유 ODNO 거부 미시험 |
| 4 | 대기 중 재시작(PENDING 선기록 → 재시작 = UNKNOWN, 재전송 0, 확정) | 부분 ✔ | PE `a_restart_between_the_pending_commit_and_the_send_is_unknown_and_never_sends`(:275)·`a_restart_after_the_send_before_its_answer_is_unknown_and_sends_once`(:297)·`a_working_paper_order_across_a_restart_waits_for_the_brokers_row`(:1389) | 앞의 둘은 가짜 브로커(stub)이고 UNKNOWN 에서 멈춤 — 실제 venue 로 확정까지 가는 시험 없음. `plan/LIVE.md:24` 인수 문구('골든 미완')는 반쯤 낡음 |
| 5 | 부분체결 통보 → 수량·현금 보존 | 충족 | PE `…partially_then_fully…`(4+6 → FILLED, 수수료 올림, 예약 0, 보존) · ED pa 2건 | 매도/매수 코드가 틀린 통보·수량 판독 불가 통보 미시험 |
| 6 | 취소·정정·부분체결 후 취소·취소 실패·`replace_chain_id` | 부분 + 미구현 | PE 취소 1회 전송·통보로 CANCELLED·안 나간 취소 재요청·취소 답 유실 → UNKNOWN · ED pa 3건 | 부분체결 뒤 취소, 남은 수량과 다른 취소 확인(KV:2768-2782), 브로커의 취소 거절 미시험. **정정(revise)·`replace_chain_id` 는 코드에 없음**(venue 는 취소만 보냄 KV:2840-2847) |
| 7 | DAY 만료(장 마감 + 30분, 16:00 KST 이전 판정 0) | 충족 | ED pa `a_day_order_on_the_session_calendar_ends_after_sixteen_hundred_kst` 외 2건 | 수능 등 장 시간 변경일 달력 미시험. 규정 원문으로 16:00 확인(§5) |
| 8 | 호출 한도·429·EGW00201·타임아웃이 중복 주문을 만들지 않음 | 부분 | PE(EGW00201 → REJECTED, 재구동·재시작 뒤도 전송 1) · `pacing.rs` `an_order_post_is_never_retried` · NT `[order]` | venue 의 RateLimited 매핑·30초 재전송 창 만료(`service/durable/chain.rs:1939-1953`) 미시험, HTTP 단은 게이트 밖 |
| 9 | 오류 분류, AUTH = 신규 차단·보호 대조 유지 | 부분 | PE 거절 유형별 사유 기록·만료 계좌 → REJECTED·주문 능력 off | **AUTH 래치 동안 보호 청산도 거부 ✔**: 래치(KV:1764-1773)가 주문 능력을 끄면 check 6 `ORDER_CAPABILITY_DOWN` 에 보호 예외가 없다(PF:1750-1771). 토큰이 거부된 동안은 물리적으로 못 보내므로 의도와 같을 수 있으나 시험 없음 |
| 10 | 고아: 브로커에만 = `ORPHAN_BROKER_STATE`, 로컬에만 = `MISSING_BROKER_STATE`, 전략 귀속 금지 | **없음** | 고아 체결 통보는 아무것에도 적용 안 됨(PE) | IN-0061 이름이 코드에 없다(커널의 `ORPHAN_AT_BROKER`·`MISSING_AT_BROKER` 는 stock-host 가 안 씀). 브로커에만 있는 **주문**은 대조가 못 본다(모의 대조는 주문을 보고하지 않음 KV:2031-2040), 브로커에만 있는 **보유**는 `DIVERGED_UNKNOWN` |
| 11 | 보호 청산 연속성(계좌 진실 저하·kill·NOT_READY·`SUBMIT=0`) | **주문 경로·드라이버 단 없음** | PE `the_contest_list_refuses_entries_off_it_and_never_blocks_an_exit`(venue `admit` 만) · RN `each_accounts_lot_takes_its_own_protective_exit`(러너가 모의 보호 청산을 내지만 venue 로 안 보냄) | **`SUBMIT=0` 이면 보호 청산도 check 5 `PAPER_AUTHORITY_MISSING` 으로 거부 ✔**(PF:1703-1718, `is_complete()` = submit 켜짐 PF:1362-1369) — LIVE-13 되돌리기 문구가 말하지 않는 결과(§2 되돌리기·§9 ⑤). 계좌 진실 저하 땐 check 2 에서 `ProtectiveExit` 만 통과(일반 Exit·Reduce 거부) |
| 12 | kill + 대기 매수 취소 + 보호 매도 연속(모의) | **없음 + 배선 공백 ✔** | 모의 시험 없음(Shadow 판 `execution_persistence.rs` `a_kill_or_stale_truth_blocks_new_risk_while_a_protective_exit_still_reserves` 만) | 주문 서비스의 kill 래치 `ShadowExecutionAdapter::set_kill`(`shadow_adapter.rs:854`)을 **부르는 곳이 없다**(초기값 Clear, 모의 preflight 가 그 래치를 읽음). kill 은 runtime 의 BUY 승인과 러너 취소에서만 집행 → kill 직전에 승인된 BUY 는 취소가 늦으면 나갈 수 있다. 게다가 §9 ② |
| 13 | 대회 목록: 목록 밖 신규 위험 거부·미독 = NOT_READY | 충족 ✔ | PE `…contest_list…`(:999)·`the_contest_list_is_read_from_the_lake_at_its_exact_counts` · SC(목록 NOT_READY·`tradable_not_ready`) | — (DAT-26 '잔여'는 낡음 §8) |
| 14 | `SUBMIT=0` = 프로세스 밖으로 0 | 충족 | ED `a_paper_venue_with_submit_off_sends_nothing_and_shadow_runs_on` · PE `a_paper_order_never_reaches_the_shadow_drive_or_a_send_without_its_authority` · NT `[order]` | 1 → 0 전환 뒤 대기 주문 취소 미시험 |
| 15 | 모의 장애에도 Shadow READY | 부분 | ED `a_paper_venue_outage_never_takes_the_shadow_venues_readiness_down` · SC 5개 코드·중복 계좌·키 전 선언 | `PAPER_SERVICE_START_FAILED`·`PAPER_VENUE_REFUSED` 미단언 |
| 16 | 보유 0 일 때만 개설·개설 기록 먼저 | 부분 | RN `a_paper_ledger_opens_on_the_first_usable_cash_holding_nothing`(현금 없음·STALE·잔고 없음·수량 불명·보유 있음 = 미개설, HEALTHY + 0 = 개설, 재시작 뒤 기록 찾음) | 기록 → 장부 순서·기록 쓰기 실패·둘 사이 중단 미시험 |
| 17 | 체결통보 끊김 → DEGRADED → 신규 차단, 재연결 | 부분 | ED pa 재연결 뒤 행이 다시 진술할 때까지 저하 | 현금 HEALTHY + 통보 끊김 → BUY 거부 단독 시험 없음 |
| 18 | 실서버 주소·남의 키 거부 | 충족 | `host.rs` 2건 · NT 모든 요청 주소 검사 · `config.rs` 금지 키 18종·`paper` 외 거부 · `tr.rs` 모든 TR 이 모의 · `cutover.rs` 격리/예외 2건 | — |
| 19 | IN-0064 `FAILED_TO_EXECUTE_PROTECTION` | **미구현** | — | 정지 종목은 check 7 거절일 뿐. 가상 체결은 구조상 불가(체결은 통보·브로커 행에서만) |

### 시험 추가안 (우선순위, cargo 슬롯에서 worktree 로 — 지금은 명세만)

하네스: 가짜 브로커(`tests/support/paper.rs`)는 답을 넣지 않은 전송을 `Withdrawn` 으로 돌려주고 보낸 본문을 다 기록한다 — 답을 명시적으로
넣고 POST 수 = 철회 아닌 기록 수로 센다. 추가할 도우미 2개: `exit_on(account, …)`(ED:2379-2419 `exit()` 가 `kr()` 고정), `sell_fill_notice(…)`
(SP 의 `fill_notice` 는 매수 코드 고정).

1. **P1 게이트**: 위 '먼저'의 두 명령을 `verify_repo.py` `step_rust` 에 추가.
2. **P1 kill 배선 결정 + 시험**(행 12): kill 행(`kill_switch` 'KR-PAPER-1')에서 ① 신규 BUY = runtime 승인 거부·POST 0 ② `KILL_RESTING_BUY`
   취소 1회 → CANCELLED·예약 해제 ③ 보유 lot 보호 매도 = ACK·POST 1 ④ **의도적으로 실패하는 시험**: BUY 승인 → kill → tick ⇒ 기대
   `KILL_ENGAGED`, 지금은 전송됨. 모의 계좌에 kill 을 거는 운영 경로(§9 ②)도 같이.
3. **P1 보호 청산 × `SUBMIT=0`**(행 11-b): `paper_venue_with(…, false)` 로 보호 매도 → REJECTED `PAPER_AUTHORITY_MISSING`·POST 0 — 지금 동작을
   골든으로 박아 `plan/LIVE.md:25` 'no golden' 을 채우고, 원하는 동작(보호 청산만 허용할지)은 정민님·리드 결정.
4. **P2 드라이버 단 애매·늦은 응답**(행 1·2): `Unanswered` → UNKNOWN(전송 1·예약 유지) → 통보 4주 + 늦은 Accepted → PARTIAL 4·시도 행
   `ACCEPTED`/`RECONCILED`, 변형 = 접수 통보 2개 → 운영자, 일별체결 행 확정, +605초 운영자, 늦은 Rejected → REJECTED·예약 0, 그리고
   **의도적 실패 시험**: 통보가 ODNO X 를 확정한 뒤 늦은 답이 Y ⇒ 운영자 + 중복 주문 계수 +1 기대.
5. **P2 취소**(행 6): 부분체결 4 뒤 취소 → 본문 `ORD_QTY` 6·`QTY_ALL_ORD_YN` Y → 확인 6 → CANCELLED(체결 4·취소 6) · 확인 10 → UNKNOWN →
   일별 행으로 CANCELLED · 취소 거절 → ACK 로 복귀 · 취소 답 `Unanswered` → UNKNOWN.
6. **P2 호출 한도·재전송 창**(행 8): RateLimited → REJECTED·전송 1(재시작 포함) · 답 없음 + 31초 → `NOT_SENT` "resend window closed"·시도 행 1.
7. **P2 AUTH**(행 9): BUY 가 AuthFailed → 주문 능력 off·현금 DEGRADED → 보호 매도 = `ORDER_CAPABILITY_DOWN`·POST 0 → 새 잔고 뒤 능력 복귀 →
   보호 매도 POST 1(`SLL_TYPE` 01·시장가 `ORD_UNPR` 0).
8. **P3**: 고아(행 10: 브로커만 보유 → `DIVERGED_UNKNOWN`·BUY/SELL 거부·POST 0; 로컬만 → 현재 동작 기록 뒤 결정) · PENDING 재시작을 실제 venue
   로 확정까지(행 4) · `PAPER_SERVICE_START_FAILED` 단언(행 15) · 개설 기록 쓰기 실패(행 16) · 통보 끊김 단독(행 17).

## 7. 토스 실거래 읽기 검증 (2026-10-11 14:41 KST, 읽기 전용)

방법: 데스크 `GET /api/v1/account`(`ui.account.v1`) + 토스 저장소 `data/state/toss_account.sqlite` 읽기 전용 + 표준 로그 집계.
금액·종목·계좌 식별자는 출력하지 않고 일치 여부와 상대 차이만 봤다. 전후 `toss_account.sqlite`·`runtime/execution/human.sqlite`
크기·수정 시각 불변.

| 확인 | 결과 |
|---|---|
| 스냅샷 | `LIVE`, 관측 155초 전(기준 300초 `account_toss.rs:66`), 권한 `READ_ONLY`, 계좌 식별자 마스킹, 보유 1건(US), KR 0건 |
| 시장별 합계 | KR·US 둘 다 `totals.market_value` = 행 합계 **정확**, `nav` = 예수금 + 평가 **정확**(`nav_basis` `CASH_PLUS_HOLDINGS`) |
| 행 산술 | 평가 = 수량×현재가 · 매입 = 수량×평단 · 손익 = 평가 − 매입 모두 **정확**, 소유 `MANUAL_EXTERNAL`·권한 `ADVISORY_ONLY` |
| 저장소 ↔ API | `snapshot_id` 같음, KRW·USD 예수금과 시장별 평가 **정확** 일치 |
| 동기 | 2026-10-06 02:13 ~ 10-11 14:42 = 성공 4,116 · 실패 2(10-11 00:02·00:07 토스 HTTP 500, 다음 주기 회복). 주기: 장외 5분·장중 90초(`gaps.live_quote`) |
| 주문 원장 | 체결 83건, 마지막 주문 이력 읽기 154초 전 |
| **결함: 원화 환산 NAV** | 데스크 '원화 곡선'의 자본 스냅샷 `nav_krw` = KRW 예수금 + USD 예수금×환율 + `holdings_krw` 인데, `holdings_krw` = 토스 개요 `marketValue.amount.krw` = **국장 보유분만**(지금 0). 미장 보유 평가액(현재 원화 환산 총액의 15.5%)이 빠진다. 근거: `components.holdings_krw` = `broker_totals.market_krw` = KR 평가 정확 일치, US 평가×환율과는 100% 차이 · 저장된 스냅샷 212개 전부(모두 미장 보유만 있던 시점)에서 `market_krw` = 0 — 토스 원응답의 USD 몫은 저장되지 않아 원문 대조는 못 했지만 '원화 값 = 국장분만' 해석과 212/212 일치. 따라서 과거 원화 곡선(`capital_samples`)도 전부 미장 보유만큼 낮게 기록됐다 — 수정 때 `snapshot_history` 의 포지션으로 재계산할지 같이 정할 것. 생산자 `rust/stock-broker-view/src/ledger.rs:450-499`(`capital_snapshot`), 개요 파싱 `snapshot.rs:206-241`(USD 몫은 파싱 뒤 버림). 표시 전용(`combined.basis` `DISPLAY_ONLY`, 사이징 무관 STRATEGY §1)이지만 데스크 사실 오류 — **수정 작성됨(아래 '원화 NAV 수정'), 컴파일 전** |
| 데스크 상태 | `/api/v1/runtime/paper-accounts` = 미선언 문구(정상), `/api/v1/stack/health` 503(러너 정지, 정상) |

### 원화 NAV 수정 (2a, `wk/2a-paper`, 리드 97 승인 2026-10-11) — 작성만, cargo 슬롯 전

- **`capital_snapshot.v2`**: 보유 평가 = 포지션에서 — KRW 보유 그대로 + USD 보유 × 환율. 토스 개요 값은 `components.toss_overview_market_krw` 로
  옆에 남기고 어떤 수치도 그 뜻에 기대지 않는다. 새 성분 `holdings_kr_krw`·`holdings_usd`·`holdings_usd_krw`, `holdings_krw` = 원화 환산 보유 합계
  (USD 보유를 환산 못 하면 null). USD 보유도 환율이 필요하다(USD 예수금 0 이어도) → 없거나 묵으면 `FX_UNUSABLE`; 환율 조회 조건도
  'USD 예수금 또는 USD 보유 ≠ 0'(`ledger::needs_usdkrw`). KRW·USD 밖 통화 보유 = `INCOMPLETE`(0 으로 빼지 않음).
- **과거 표본 재계산** `stock-broker-view recompute-capital --repo-root <repo> [--db <store>] [--apply]`: 기본 dry-run(읽기 전용 열기, 쓰기 0),
  `--apply` = 한 트랜잭션. v1 표본마다 `snapshot_history` 의 같은 `snapshot_id`(내용 해시 = 같은 포지션·예수금·개요) 스냅샷을 **그 표본의
  관측 시각·기록된 환율**로 다시 계산. 보유 말고 표본이 적은 값(예수금·환율·환율 판정·종목 수·개요)이 하나라도 다르면 바꾸지 않고 보고
  (`inputs_disagree` — 예: 10-05 주말 종가 규칙으로 환율 판정이 뒤집히는 옛 표본은 재판정하지 않는다). v1 값은 문서 안 `restated.previous` 로 보존,
  두 번째 실행은 쓰기 0. 보고서에는 날짜·상태·필드명만(금액 없음).
- **운영 저장소 실측(읽기 전용, 금액 미출력)**: 표본 24일(2026-09-15~10-11, 전부 v1). `snapshot_history` 가 2026-09-28 18:50 KST(러스트 서비스 시작)부터라
  **재계산 대상 최대 11일(09-28~10-11)**, **불가 13일(09-15~09-27)** — 그 날들의 포지션은 저장소 어디에도 없다(옛 `pnl_samples` 에는 `market_values` 도 없음).
  11일 중 환율 판정이 지금 규칙으로 뒤집히는 날은 없다(같은 판정 규칙을 Python 으로 옮겨 읽기 전용 대조: 10-04 일·10-10 토는 기록도 지금도 STALE →
  v2 에서도 `FX_UNUSABLE`, 나머지 OK) — 확정은 설치 뒤 dry-run 보고서. 불가 13일은 v1 그대로 두고 목록으로 보고 → 재계산 뒤 원화 곡선은 09-28 에서
  미장 보유만큼 계단이 생긴다(그대로 둘지·비울지는 리드/정민님 결정).
- 종료 코드: 0 = v1 표본 중 스냅샷이 있는 것은 전부 재계산(또는 예정), 1 = 일부를 값 불일치로 남기고 **나머지는 썼음**(보고서 `inputs_disagree`),
  2 = 실행 실패(쓰기 없음).
- **실행 순서(리드·승인 사항)**: 설치(v2 빌드) → `stock-broker-view` 재기동 → `recompute-capital` dry-run → `--apply`. 서비스는 오늘 표본만 쓰므로
  재기동 전에 돌리면 오늘 행만 다음 주기에 v1 로 돌아가고, 다시 `--apply` 하면 고쳐진다.
- 시험: `tests/capital_v2.rs`(v2 값 손계산·환율 필요 조건·재계산 판정·임시 저장소 dry-run 무쓰기/apply 1회), `tests/parity.rs` 는 의도한 이탈만
  빼고 Python 값 유지(예수금·환율·판정·식별, v1 `holdings_krw` = 개요).

러너 소유 전환 때 주의(Shadow 기동 = stockctl 이 broker_view 자식을 띄움): 독립 실행 조회기(`STOCK Broker view standalone`, pid 12632)는
`stockctl start` 에 스스로 양보한다(`C:\stock\bin\broker-view-standalone.cmd` 주석). 같은 저장소에 두 작성자가 겹치지 않는지
(기동 직후 `stock-broker-view.exe` 프로세스 1개) 확인만 하면 된다.

## 8. 문서·코드 정정안 (리드 검토 뒤 커밋)

1. **`plan/LIVE.md:29`**(꺼둔 채 선언 0단계) — 예시 경로가 이 PC 와 다르다:
   - 지금: `env_file = 'C:/stock/env/kis-paper.env'`, `token_cache_dir = 'C:/stock/data/state/kis-paper'`, "나머지는 `rust/stock-host/deploy/operator.example.toml` 값"
   - 고침: `env_file = 'C:/Users/ddolm/orca/stockbot-v3/env/kis-paper.env'`, `token_cache_dir = 'C:/stock/state/kis-paper'`, `contest_lake_root = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical'`(= `[paths] lake_root`; 예시의 `C:/stock/data/lake/canonical` 은 없는 폴더 — deploy init 은 통과하고 기동 뒤 목록 미독으로 모의 신규 위험 `NOT_READY`), `buying_power_probe` 가격은 현재가 근처, 순서 = 선언 → 설치(probe·모의 execd 빌드) → 프로브(런북 §2)
   - 같은 항목 `:30` "`C:/stock/env/kis-paper.env` 로 복사" → 저장소 `env/kis-paper.env`, `:31` 프로브 명령의 두 경로도 같이.
2. **`rust/stock-host/deploy/operator.example.toml:258-275`** — 예시 주석에 "이 PC 는 env 파일이 저장소 `env/`, lake 가 저장소 `data/lake/canonical`"
   한 줄과 `contest_lake_root` = `[paths] lake_root` 와 같게 둘 것. (`shadow_config.rs:280-283` 문서 예시도 같은 경로 — 코드 주석이라 설치 동결 뒤.)
3. **`plan/DAT.md:189`** DAT-26 "잔여: paper 주문 경로의 목록 밖 종목 차단(Rust 소비자, Shadow 무관)" → 구현됨:
   `kis_venue.rs:2549-2571`(`VENUE_INSTRUMENT_NOT_ELIGIBLE`·`VENUE_UNIVERSE_NOT_READY`, 보호 청산 통과).
4. **`plan/LIVE.md:24`** 결정 대기 "대회 계좌 무보유 시작" → 구현됨(`shadow_config.rs:3926-3991`, 결정 문서 `:448` 이 이미 지적). 
   **`:26`** "16:00 KST 이전 판정 0 `[U]`(대회 장후 체결)" → 규정 원문 "장 종료후 4시까지 … 체결" 로 `[U]` 해소.
   남는 결정 대기 = 대회 계좌↔앱키 연결 방식(한투 문의) + 리셋 정책(§9 ①).
5. **`rust/stock-host/src/surface_http/runtime/paper.rs:296-298,348,357`** `[U]` '매매금액이 매수+매도 합계인지' → 규정 "최소 거래금액(매도+매수) 5억"
   으로 확정, `definition_uncertain` 제거(코드 — 설치 동결 뒤 worktree).
6. **`plan/LIVE.md:24`** 인수 "LIVE-5 골든 'restart during pending order'" → 골든은 있다(PE `:275`·`:297`, 가짜 브로커, UNKNOWN 까지).
   남은 것 = 실제 venue 로 확정까지(§6 행 4)와 `--features order` 시험의 게이트 편입(§6 '먼저'). `:25` "전송 꺼짐 상태의 보호 청산 자체를 돌린
   골든은 없다" → 동작은 확인됨(check 5 `PAPER_AUTHORITY_MISSING` 거부, §6 행 11), 골든은 추가안 3.
7. **원화 NAV v2 뒤(§7)** 남는 v1 표기: `STRATEGY.md:31`·`rust/stock-host/README.md:651` 은 리드 허락으로 2a 가 고침(ea5f50fc).
   남은 것 = `rust/stock-host/src/surface_http/account_toss.rs:16` 표 `capital_snapshot.v1` → `v2`(5a 파일, 다음 묶음). 데스크 읽기 코드는 스키마를
   검사하지 않고 `components` 를 그대로 넘기므로(`stage6.ts` `jsonObjectOrNull`) 동작 변경은 없다. 리드 결정(10-11): 재계산 못 한 v1 점은 보존하고
   데스크가 '미장 보유 미포함(v1)' 으로 구분 표시(정상 NAV 와 섞어 그리지 않음) — 5a 데스크 범위.

## 9. 새로 찾은 위험·설계 공백

1. **대회 리셋 ↔ 봇 장부.** 리셋은 브로커 계좌를 1억 현금으로 되돌리지만 봇 장부(runtime)는 lot 을 그대로 든다 → 대조 불일치
   (`DIVERGED`/`MISSING_BROKER_STATE`). 장부를 다시 여는 경로는 없다(개설 기록은 '미개설'일 때만). 권고: 리셋은 쓰지 않는 것을 기본,
   쓰려면 그 전에 절차 설계(정민님 결정 항목).
2. **모의 계좌 kill 은 지금 운영할 길이 없다.** ⓐ stock-human 은 `markets.<code>.account_id` 만 서비스한다(`deploy.rs:434-439,1874-1878`)
   → `KR-PAPER-1` 에 kill/pause/resume 을 보낼 수 없다. ⓑ 주문 서비스 안의 kill 래치(`ShadowExecutionAdapter::set_kill`
   `shadow_adapter.rs:854`)는 부르는 곳이 없어 늘 Clear 다(§6 행 12) — kill 은 runtime 의 BUY 승인과 러너 취소에서만 집행된다. 지금
   쓸 수 있는 멈춤 = 플랫폼 전체 `stockctl stop` 또는 `SUBMIT=0` + 재기동(둘 다 보호 청산까지 멈춤 — ⑤). `SUBMIT=1` 전에 결정할 것:
   모의 계좌를 사람 파이프에 넣을지(생성기 `--human-account` 에 `[[paper]]` 계좌 추가) + kill 래치 배선.
3. **모의 대회의 기업행위 처리가 실제와 다르다**(LIVE-12, af 에 전달): 유·무상·배당 권리는 **현금 보정**(무상증자 신주 미입고),
   분할·병합·감자는 **매매개시일 전영업일**에 수량 조정. 공통 층의 BONUS_ISSUE 재기준(수량 ×q 를 브로커가 확인해야 CONFIRMED)은
   모의 venue 에서 끝내 확인되지 않고, 분할 수량이 원장 ex(변경상장일)보다 하루 먼저 바뀐다. 어댑터별 기업행위 의미(신주 vs 현금)를
   venue 능력으로 선언할지 af 판단 필요(정민님 결정 2026-10-11 '어댑터는 거래처 차이만'에 해당).
4. **수상 조건 5억(매수+매도) 회전율.** 1억 계좌로 6주(29영업일) 안에 자본 2.5회 회전이 필요하다. S04 스윙 보유 기간으로 닿는지는
   Shadow 표본으로 추정해야 한다(c2·PM). 5영업일·5종목·체결 5회는 쉽게 넘는다.
5. **`SUBMIT=0` 되돌리기 = 보유 무보호 ✔.** 전송 스위치가 보호 청산까지 막는다 — preflight check 5 가 `SUBMIT=0` 이면 보호 매도도
   `PAPER_AUTHORITY_MISSING` 으로 거부(`rust/stock-execution/src/preflight.rs:1703-1718`, `is_complete()` = submit 켜짐 `:1362-1369`), 서비스도
   보내기 전 거절(`net/service.rs:338-346`). 대기 주문 취소도 못 보낸다. 보유가 있을 때는 `SUBMIT=0` 으로 내리지 말 것(또는 내리기 전
   보유 정리). 보호 청산만 허용할지는 결정 사항(§6 추가안 3).
6. **NXT·장외 시간**: 모의는 KRX 시간(08:30~15:30, 예약 15:40~07:30)만이다. 러너가 모의 계좌 주문을 KRX 정규 시간 밖에 내면 브로커가
   거절할 것 — 거절은 중복 주문을 만들지 않지만 기회 손실·경보 소음. 러너 KR 세션 판정 확인 `[U]`.
7. **체결 방식 차이**: 모의는 실제 체결이 생겨야 체결, 상한가 매수는 ×0.1 비례 — Shadow 체결 모델과 차이가 생긴다(venue 비교 화면이 이미 있음
   `/api/v1/runtime/venue-compare`).
8. **'한 번만 보냄' HTTP 시험이 게이트 밖 ✔** — §6 '먼저'. 배포는 `kis-paper-order` 로 빌드만 하고 그 기능의 시험은 아무도 돌리지 않는다.
   `SUBMIT=1` 전 cargo 슬롯에서 한 번 돌릴 것.

## 10. 정민님께 받아야 할 것 (리드 전달용)

1. AI리그 참가 신청(오늘 10-11 권장, 이미 했으면 리그 확인).
2. 대회 계좌용 모의투자 앱키·시크릿·HTS ID — 정민님이 직접 `env/kis-paper.env` 작성(§1 ③). 계좌번호·키는 채팅에 쓰지 않는다.
3. 승인 4건: 다음 설치에 `[[paper]]` · 프로브 1회 · Shadow 기동(`SUBMIT=0`) · `SUBMIT=1` 재기동.
4. 운영 규칙 확인: 대회 계좌 수동 매매 금지 · 리셋은 쓰지 않는 것을 기본(§9 ①).
5. 한투 문의 3건: 대회 계좌↔앱키 연결 방식(AI리그 계좌로 앱키 발급하는지) · 이미 개인수익률 리그로 신청했다면 AI리그로 바꿀 수 있는지
   (참가취소 → 재신청; 규정상 중복 참여 불가, ID 변경 시 참가 내역 초기화) · 0220W0(분할 신설 임시 편입)이 대회 시스템 목록에 있는지
   (S04 는 일봉 252봉이 필요해 어차피 진입 못 함 — 영향 작음).
6. (해당 시) 11-30 17:00 까지 재학·휴학증명서.

`SUBMIT=1` 전에 리드(필요하면 정민님)가 정할 것: ⓐ 모의 계좌 kill 경로(사람 파이프 편입 + 주문 서비스 kill 래치 배선, §9 ②) ⓑ `SUBMIT=0`
때 보호 청산만은 보낼지(지금은 전부 막힘, §9 ⑤) ⓒ `--features order` 시험 1회(§9 ⑧) ⓓ 리셋 정책(§9 ①).

**결정됨(리드 97, 2026-10-11)**: ⓐ 모의 계좌 kill 경로는 `SUBMIT=1` 전에 반드시 배선('미배선 = 완료 아님') — 설계 먼저(사람 파이프 편입 vs
runtime kill 이 모의 venue 에도 집행됨을 증명 + execd `set_kill` 배선, ARCHITECTURE 집행 소유권 근거) ⓑ 멈춤 수단 = kill, `SUBMIT` 은 첫 기동
전용: `SUBMIT=0` 은 보유 0 일 때만, 보유 중 `SUBMIT=0` 부팅은 사유 코드와 함께 거부(또는 그에 준하는 강제)를 설계에 포함(AGENTS §2 '신규
진입 차단이 보호 청산을 막으면 안 된다') ⓒ 주문 기능 HTTP '한 번만 보냄' 시험 = 게이트 편입(`verify_repo.py` 기능 목록) + 슬롯에서 1회
ⓓ 리셋 미사용. 원화 NAV 수정 승인 — 과거 곡선은 `snapshot_history` 로 파생값만 재계산(원 스냅샷 그대로). `SUBMIT=1` 은 ⓐⓑⓒ 가 닫힌 뒤 —
10-12 첫 주문은 욕심내지 않는다(5영업일 조건). `[[paper]]` 블록은 리드가 다음 설치 전에 검토·적용.
(§3 의 `approved_by = "대표님"` 은 기존 `paper_identity_exemption` 기록과 같은 값으로 둔 설정 문자열이다 — 승인자 이름 검사는 공백만 본다.)
