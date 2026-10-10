# ACY 해석 결함 · TCBI GATE_HOLD 원인 조사 (2026-10-10)

조사자: researcher (읽기 전용). 범위: 저장소 `C:\Users\ddolm\orca\stockbot-v3` 의 코드·`data/` (lake gen-1~8, us_identity archive, us_daily 보고, us-link 증거), 설치본 `C:\stock\logs`, EDGAR 공개 자료(설명 UA 사용). cargo 미실행, KIS 호출 없음, env 파일 안 읽음, 원장·승인 파일 쓰기 없음. 유일하게 실행한 바이너리 = 설치본 `C:\stock\bin\stock-migrate.exe symbols us-daily` **dry run**(`--apply`·`--daily-dir` 없음, `--out` = scratch) 2회 — 실행 뒤 `CURRENT` = 8, `us_daily/` 파일 변화 없음 확인.

---

## 결론 요약

| 항목 | 판정 |
|---|---|
| A. ACY → US-000003630 | **테스트 기대값 문제.** 원장 데이터도 resolver 도 맞다. `us-history:US-000011934:AMS:ACY:2016-01-01` 은 gen-6 `us-link` 의 `MAPPING_CORRECTED` 가 **supersede** 한 이벤트이고, 그 창은 같은 별칭·같은 valid_from 으로 생존 id US-000003630 에 옮겨졌다. 테스트가 superseded 이벤트까지 "자기 instrument 로 풀려야 한다"고 단언한다. |
| A. 규모 | gen-8 에서 실패 192건(LISTING 106 + CLASS 86) = 87 링크 쌍 전부, 102 티커. 전부 superseded 이벤트, 비-superseded 실패 0. gen-3/4/5 = 0건, gen-6/7/8 = 동일 192건 → gen-6(us-link 적용) 이 기점. |
| B. "failed=5" | **5 건이 아니다.** 로그의 `5` 는 관문 id 5("runner universe"). 실패 관문은 하나, 막힌 종목은 TCBI 하나. TXSE 5종목은 runner 유니버스(`@2026-10-06`)에 없어 관문 5 가 보지 않는다. |
| B. TCBI | **디렉터리가 맞다.** 8-K item 3.01(0001077428-26-000061, 2026-09-14): Nasdaq 거래 10-07 장 마감 종료, TXSE 10-08 개장부터. 8-A12B·Form 25 2026-10-07. 다만 standing 은 이동일을 10-09 로 적는다(하루 늦음). |
| B. 풀어 줄 근거 | standing 경로는 증거 CSV 를 읽지 않는다(`us_daily.rs:1470 evidence: None`) → 유니버스 종목의 venue 이동은 언제나 `Basis::Directory` → 관문 5 영구 보류. 해제 = 대표님 승인 파일을 쓴 one-shot `--day 2026-10-09 --evidence <csv> --apply`. 증거 6행(변형 A)·7행(변형 B) dry 실측 통과(아래 §B-5). |
| 추가 위험 | (1) 이미 취한 날(10-08)을 다시 one-shot 하면 BBCI·WORX 가 **중복 mint** 된다(`us_daily.rs:352`). 기존 `evidence_2026-10-09-txse.csv` dry 가 바로 그 10-08 재판정이다. (2) TCBIO 를 `DELISTED` 로 닫는데 실제는 TXSE 이전 + 티커 변경(`TCBI$B`). (3) 10-09 standing 을 그대로 커밋하면 TXSE 5종목 이동일이 10-05 가 아니라 10-09 로 기록된다. |

---

## A. ACY 해석 결함

### A-1. 테스트와 실패 비교

`rust/stock-symbol/tests/golden_security.rs`

- :142-146 문서 주석 "committed US ledger (… bootstrap gen-3) reads as it did before the SECURITY family existed" — 현재 CURRENT = gen-8, 낡음.
- :166-171 `assert!(events.iter().all(|e| e.alias().record_kind() != RecordKind::Security), "the committed ledger predates the SECURITY family")` — gen-4 부터 SECURITY 29,796행(gen-8 29,913행)이라 즉시 실패. 이것이 지금 보이는 첫 실패.
- :178 `for event in &events` — **superseded 이벤트를 거르지 않고** 원장 전 이벤트를 돈다.
- :180-191 실패 비교:
  ```rust
  let query = ResolveQuery::at_venue(event.provider_id(), venue, event.alias().value(), event.valid_from_ns());
  assert_eq!(master.resolve(&query).instrument(), Some(event.instrument()),
             "{} no longer resolves to its own instrument", event.event_id());
  ```
  ACY: left = `Some(US-000003630)`, right = `Some(US-000011934)`.
- :192-203 CLASS 분기도 같은 이유로 실패(superseded CLASS 이벤트의 instrument 는 그 시점 class 가 `[]`).

lake 위치: 테스트는 `CARGO_MANIFEST_DIR/../../data/lake/canonical` 을 읽고, 없으면 skip(:149-158). 릴리스 게이트 worktree 에 lake 가 없어 게이트는 이 경로를 한 번도 실행하지 않았다.

### A-2. 원장 행 (gen-8, `data/lake/canonical/symbol_master/market=US/period=2026/gen-8/part-0000.parquet`, 100,644행)

날짜 = ET 기준(UTC 05:00/04:00 = ET 00:00). 원장에는 CUSIP·이름 열이 없다(스키마 16열: event_id·revision·kind·record_kind·instrument_id·provider_id·namespace·alias·valid_from/to·source_id·source_revision·occurred/available/ingested_at·supersedes).

| event_id | 세대 | kind | instrument | ns | alias | valid_from | valid_to | source | supersedes |
|---|---|---|---|---|---|---|---|---|---|
| us-history:US-000011934:AMS:ACY:2016-01-01 | gen-4 | LISTED | US-000011934 | AMS | ACY | 2016-01-01 | 2022-03-28 | massive-reference `start=censored;end=rename` | — (**superseded**) |
| us-history:US-000011934:AMS:MTMT:2022-03-28 | gen-4 | RENAMED | US-000011934 | AMS | MTMT | 2022-03-28 | 2023-02-06 | massive-reference | — (superseded) |
| us-history:US-000011934:AMS:MPU:2023-02-06 | gen-4 | RENAMED | US-000011934 | AMS | MPU | 2023-02-06 | 2024-10-02 | massive-reference `end=lastseen` | — (superseded) |
| us-history:US-000011934:CLASS:STOCK | gen-4 | CLASSIFIED | US-000011934 | CLASS | STOCK | 2016-01-01 | (열림) | massive-reference | — (superseded) |
| us-history:US-000011934:FIGI_COMPOSITE:BBG000B9WP24 | gen-4 | SECURITY_MAPPED | US-000011934 | FIGI_COMPOSITE | BBG000B9WP24 | 2016-01-01 | 2024-10-02 | massive-reference | — (superseded) |
| us-history:US-000011934:FIGI_SHARE_CLASS:BBG001S5NCK1 | gen-4 | SECURITY_MAPPED | US-000011934 | FIGI_SHARE_CLASS | BBG001S5NCK1 | 2016-01-01 | 2024-10-02 | massive-reference | — (superseded) |
| us-history:US-000011934:SEC_CIK:0001036848 | gen-4 | ISSUER_MAPPED | US-000011934 | SEC_CIK | 0001036848 | 2016-01-01 | 2024-10-02 | massive-reference | — (superseded) |
| us-link:US-000003630:…:AMS:ACY:2016-01-01 | gen-6 | MAPPING_CORRECTED | **US-000003630** | AMS | ACY | 2016-01-01 | 2022-03-28 | us-link `US-000011934->US-000003630 LINK_DECIDED` | us-history:…ACY:2016-01-01 |
| us-link:…:AMS:MTMT:2022-03-28 | gen-6 | MAPPING_CORRECTED | US-000003630 | AMS | MTMT | 2022-03-28 | 2023-02-06 | us-link (kept) | …MTMT |
| us-link:…:AMS:MPU:2023-02-06 | gen-6 | MAPPING_CORRECTED | US-000003630 | AMS | MPU | 2023-02-06 | **2024-11-01** (filled) | us-link | …MPU |
| us-link:…:CLASS:STOCK | gen-6 | MAPPING_CORRECTED | US-000003630 | CLASS | STOCK | 2016-01-01 | 2026-10-02 10:55Z (trimmed) | us-link | …CLASS |
| us-link:…:FIGI_COMPOSITE / FIGI_SHARE_CLASS / SEC_CIK 0001036848 | gen-6 | MAPPING_CORRECTED | US-000003630 | | (위와 동일) | 2016-01-01 | 2024-10-02 (kept) | us-link | 각 원본 |
| us-history:US-000003630:AMS:MPU:2024-11-01 | gen-4 | LISTED | US-000003630 | AMS | MPU | 2024-11-01 | 2026-10-02 10:55Z | massive-reference `start=approx;end=bootstrap` | — |
| us-history:US-000003630:SEC_CIK:0001953021 | gen-4 | ISSUER_MAPPED | US-000003630 | SEC_CIK | 0001953021 | 2024-11-01 | (열림) | massive-reference | — |
| bootstrap:US:nasdaqtrader_symbol_directory@20261002#…:MPU | gen-1 | LISTED | US-000003630 | AMS | MPU | 2026-10-02 10:55Z | (열림) | universe-bootstrap | — |
| class:US:…@20261003#…:MPU | gen-2 | CLASSIFIED | US-000003630 | CLASS | STOCK | 2026-10-02 10:55Z | (열림) | universe-bootstrap | — |

같은 AMS:ACY 를 가진 다른 instrument 는 없다(ACY 별칭 행은 위 두 개뿐). 링크 근거 파일: `data/research/us-identity-stage/link/decided/us_same_issuer_links.csv:877` — `MPU,US-000011934,US-000003630,,0001036848,0001953021,2024-10-02,2024-11-01,…,LINK_DECIDED,…"lead 2026-10-08 tier 0: 8-K12G3 2024-11-14 0001213900-24-098539 + lane continuous"`. 적용 보고 `link/apply/symbols_us_link_report.v1.json`(dry_run=false, generation 6): "7 windows moved (1 filled, 1 trimmed)".

미조사: `data/state/us_identity/snapshots`·`lists`·US 유니버스 파일의 ACY/MPU 행(lake 와 링크 증거로 판정이 끝나 생략). `lower_bound.json` 에 US-000011934 문자열이 있음만 확인.

### A-3. 실제 이력 (EDGAR submissions, 2026-10-10 조회)

- CIK 0001036848: 현재명 Mega Matrix Corp., 이전명 AEROCENTURY CORP(1997-11-13~2022-03-14), 설립지 DE. → ACY(AeroCentury) → MTMT(2022) → MPU(2023-02) 은 한 회사.
- CIK 0001953021: Mega Matrix Inc, 설립지 E9(케이맨), 티커 MPU. 2024-11-14 8-K12G3(0001213900-24-098539, item 8.01) = 승계 발행인 신고(재설립).
- 즉 ACY 이력은 MPU 계보이고, 생존 id 를 US-000003630(부트스트랩 MPU id, 러너·lake·모의 키가 쓰는 id)으로 둔 것은 `us_link.rs:19-27` 계약("The later id survives … moved onto the survivor by a MAPPING_CORRECTED event that supersedes it: same alias, same valid_from")대로다. 교차 CIK 이므로 자동 `LINK` 가 아니라 리드가 결정한 `LINK_DECIDED` 이다. 재론 대상 아님.

### A-4. resolver 판정 — (a)·(b) 둘 다 아님

- `rust/stock-symbol/src/master.rs:542` `resolve` 는 `alias_windows`(provider, alias 접두 범위) → venue 필터 → `is_valid_at(at_ns)` 필터 → instrument 1개·창 1개일 때만 Resolved. 날짜를 무시하지 않는다.
- replay 2단계: `:267 apply_supersede` → `:522 remove_record_of(target)` 가 superseded 이벤트의 파생 창을 지운다. 이벤트 자체는 `events()` 에 남는다(append-only 설계, 모듈 주석 "the superseded event stays in the ledger; only its derived window goes" — golden_master.rs:228).
- 따라서 2016-01-01 의 AMS:ACY 는 US-000003630 의 교정 창 하나로 Resolved. Ambiguous 아님, 중복 identity 아님(StaleRevision 0, 겹침 0).
- Python 쪽 독립 resolver 없음: `python/stockbot_io/jobs/ingest_bars.py:286` 이 `stockcore.symbol_resolve`(같은 Rust 코드) 호출.

### A-5. 규모 (scratch 의 Python 재현, master.rs 의미 그대로: ledger_key 정렬 → 레코드 키 설치 → supersede 2단계 제거 → 테스트 루프)

| 세대 | 이벤트 | superseded | 실패 | 비-superseded 실패 |
|---|---|---|---|---|
| gen-3 | 23,864 | 0 | 0 | 0 |
| gen-4 | 100,186 | 0 | 0 | 0 |
| gen-5 | 100,222 | 0 | 0 | 0 |
| gen-6 | 100,621 | 399 | 192 | 0 |
| gen-7 | 100,635 | 399 | 192 | 0 |
| gen-8 | 100,644 | 399 | 192 (LISTING 106 · CLASS 86) | 0 |

- 실패 LISTING 106건은 전부 Resolved(다른 id), 즉 생존 id. CLASS 86건은 전부 `[]`.
- 87 링크 쌍(us-link source_revision 87종, MAPPING_CORRECTED 399건, 전부 같은 별칭·같은 valid_from 재진술) 모두 실패를 낸다. 티커 102종: ACY ADHD ADTN AESI AMAL AMX APA APO ARCT AU AVGO AXON AZN BATR.A BATR.K BATRA BATRK BEPC BG BGC BH BIOX BIPC BPRN BRBR BWMX CBAK CBAT CCEP CI CIB CLB CLBK CLMT CTO DEAC DK DKNG DMRC DYNS EVGN FCFS FORD FUN FWDI FWONA FWONK GORO GRMN HESM HHH HNVR J JEC KKR LFL LH LIN LION LIQT LLYVA LLYVK LMCA LMCK LTM MPU MRVL MTMT MTSL NCLH NCNO NE NN NVA NWN OI OKE PNFP QDEL QGEN REAX RKLB SBET SBGI SMMT SNT SNTI SOHU SOR ST TEAM TGLS TOPS UROY VACQ VIV VNOM XERS XOM XPRO XRX ZYME.
- 강화 단언 사전 검증(gen-8): superseded LISTING 이 **superseder 의 instrument** 로 풀림 = 위반 0 · 비-superseded SECURITY 가 자기 valid_from 에 `security_instruments` 로 정확히 1개(자기) = 위반 0 · ISSUER 가 자기 instrument 를 포함 = 위반 0 · superseded CLASS 86건이 superseder instrument 의 class 로 확인됨 = 위반 0.

### A-6. 수정안 (원장 무수정, AGENTS §2)

`rust/stock-symbol/tests/golden_security.rs` 만 고친다.

1. :142-146 문서 주석을 "CURRENT 세대(us-history·us-link 이후)"로 갱신.
2. :166-171 낡은 단언 제거 → 반대 방향 단언: SECURITY 행이 존재하고, 비-superseded SECURITY 이벤트마다 `master.security_instruments(provider, scheme, code, valid_from) == vec![instrument]`.
3. :178 루프: `master.is_superseded(event.event_id())` 이면 superseding 이벤트(같은 events 에서 `supersedes() == Some(event_id)`)를 찾아 **그 instrument** 로 풀리는지 단언("교정이 반영됐다"). 아니면 기존 단언. CLASS 분기도 동일(superseded CLASS 는 superseder instrument 의 class 로 확인).
   - 단순 skip 보다 강하다: 링크가 원장에 반영됐는지까지 고정.

### A-7. lake 없이 재현하는 fixture

`tests/common/mod.rs` 의 `Draft`(`.kind(EventKind::MappingCorrected).supersedes(id)`, `day(n)`, `id(MarketId::Us, n)`)로 충분. 모델 = `golden_master.rs:263 a_correction_removes_the_window_it_supersedes`.

- id1(dead) = `id(Us, 1)`: LISTED AMS:ACY day(0)..day(10), CLASSIFIED STOCK day(0)~, SECURITY_MAPPED FIGI day(0)..day(20).
- id2(survivor) = `id(Us, 2)`: LISTED AMS:MPU day(30)~.
- 교정: MAPPING_CORRECTED 3건(id2, 같은 별칭·같은 valid_from, `supersedes` = id1 의 각 이벤트), 원본보다 늦은 ingested.
- 검증 대상 = A-6 의 루프를 함수(`reconcile(&events)`)로 빼서 실원장 테스트와 fixture 테스트가 같이 쓴다.
- 기대: (i) 현 루프(:178-203 그대로)는 `ACY … no longer resolves to its own instrument` 로 실패 — 회귀 재현, (ii) 새 루프는 통과, (iii) 교정 하나를 빼면 새 루프가 실패(교정 미반영 탐지).
- 판정을 끝낼 실행(미실행): `cargo test -p stock-symbol --test golden_security` (repo lake 가 있는 트리에서 실원장 경로 포함). cargo 슬롯 규칙상 리드에게 넘긴다.

---

## B. TCBI — 2026-10-09 standing GATE_HOLD

### B-1. 로그·보고

- `C:\stock\logs\us-daily-standing.log` 3행: 10-07 APPLIED gen-7(14 events), 10-08 APPLIED gen-8(9), 10-09 **GATE_HOLD** events=37 sha=6deb93f1… `failed=5 runner universe: … TCBI VENUE_MOVED (Directory) · data\state\us_universe\US_LIQUIDITY_FLOOR@2026-10-06.json`.
- `failed=` 포맷 = `format!("{} {}: {}", g.id, g.name, g.detail)` (`rust/stock-migrate/src/bin/stock-migrate.rs:624-628`). `5` 는 관문 번호.
- `data/state/symbol_master/us_daily/2026-10-09.json` 관문: ①증거 OK(7 closes) ②미해결 0 ③caps 37/50·7/20 ④디렉터리 13,297 vs 13,293(+0.03%) OK ⑤ **FAIL**(TCBI 하나).
- 같은 날 닫는 창 7개: DDS·ET·SUN·SUNC·USAC NYS→TXSE, TCBI NAS→TXSE (전부 `basis=DIRECTORY`, `effective=2026-10-09`), TCBIO DELISTED(`massive:2026-10-08`). 관문 5 는 유니버스 종목만 본다 — `US_LIQUIDITY_FLOOR@2026-10-06.json`(2,549명)에 TCBI 만 있고 DDS·ET·SUN·SUNC·USAC·TCBIO 는 없다. (`@2026-10-05` 에는 DDS·SUN·SUNC·USAC 가 있었고 ET 는 둘 다 없음. 10-06 판본은 UNSUPPORTED_EXCHANGE 19→23 — F 코드 탈락으로 보이나 원인 미확인. 유니버스 결손으로 별도 후속 거리.)

### B-2. 디렉터리가 보인 것 (`data/state/us_identity/archive/date=*/`)

| 아카이브 일 | nasdaqlisted | otherlisted | roster(us_universe_master) exchange |
|---|---|---|---|
| 10-06, 10-07 | `TCBI|…|Q|…`, `TCBIO|…|Q|…` | — | 10-07: NASDAQ |
| 10-08 (파일 08:31 ET) | 없음 | `TCBI|…|F|TCBI|…`, `TCBI$B|… Depositary Shares 5.75% … Series B|F|TCBIpB|…|TCBI-B` | **OTHER** |
| 10-09 | 없음 | 동일 | **TXSE** |

10-08 standing 은 roster 가 `OTHER` 라 TCBI 를 "디렉터리에 있음 → 열어 둠(still_listed)"으로 두었고, F→TXSE 를 아는 설치본(10-09 13:43, b125e16c·b1b5feda 포함)이 10-09 에 처음 venue 이동으로 판정 → 이동일이 아카이브 날짜 10-09.

### B-3. 1차 근거 (EDGAR, CIK 0001077428 Texas Capital Bancshares)

| 서류 | 접수 | accession | 내용 |
|---|---|---|---|
| 8-K item 3.01·7.01·9.01 | 2026-09-14 | 0001077428-26-000061 | Nasdaq 상장 자진 철회·TXSE 이전 통지. "listing and trading … on Nasdaq will end at market close on October 7, 2026, and … trading will begin on the TXSE at market open on October 8, 2026." 보통주 티커 TCBI 유지, 우선주 새 티커 "TCBI PRB". **2026-11-09 부터 TXCP / TXCP PRB 로 티커 변경 예정.** |
| 8-A12B | 2026-10-07 | 0001077428-26-000068 | 보통주·우선주 Series B 를 Texas Stock Exchange LLC 에 등록 |
| Form 25 | 2026-10-07 | 0001077428-26-000070 | Nasdaq 상장·등록 말소(12d2-2(c) 자진) |
| 8-A12B | 2026-10-08 | 0001077428-26-000074 | 예탁주식(1/40 Series B) TXSE 등록, "ended at market close on October 7 … trading began on" TXSE |
| Form 25 | 2026-10-08 | 0001077428-26-000075 | 예탁주식 Nasdaq 말소 |

판정: 디렉터리가 맞다. TCBI 정확한 이동일 = **2026-10-08**(TXSE 첫 거래일). standing 의 10-09 는 하루 늦다.

### B-4. 보류 규칙과 해제 조건 (`rust/stock-migrate/src/us_daily.rs`)

- 관문 5 (:945-984, 판정식 :952-960): 닫히는 창 중 runner 유니버스 종목(`directory_key` 철자)이 `Basis::Filing | Basis::Massive` 또는 `CikPair` + `massive:` 근거가 아니면 실패.
- venue 이동 파생 (:525-575): 증거 없이 roster 의 다른 venue 로 보이면 `basis: Basis::Directory`(:570).
- standing 은 하루를 판정할 때 `evidence: None`(:1470) 으로 고정 — 증거 CSV 를 받을 인자가 없다. 그래서 유니버스 종목의 venue 이동은 standing 으로는 **절대 통과하지 못한다**. 설계 의도(모듈 주석 :47-54): "a held day is resolved by a one-shot `--apply --approval-file` for that day, never skipped". standing 은 보류 날에서 멈추므로 10-10 이후 날도 전부 대기 중.
- one-shot `run()`(:1225-1272)은 관문을 돌리지 않는다(승인 파일이 대신함). 증거 행은 `if let Some(ev) = evidence.get(ticker)`(:425) 로 모든 추론보다 우선, `basis: Basis::Filing`.
- 해제 근거 = 증거 CSV 행 `VENUE_MOVED,TCBI,,TXSE,2026-10-08,0001077428-26-000061` 을 실은 `symbols us-daily --day 2026-10-09 --evidence <csv> --apply --approval-file <대표님 승인>` (+ 기존 standing 과 같은 `--archive`·`--lake-root`·`--inactive`·`--daily-dir`). `--daily-dir` 에 APPLIED 보고가 쓰이면 `last_taken_day`(:1304) 가 10-09 를 취한 날로 보고 다음 standing 이 10-10 부터 이어간다. 승인 파일은 만들지 않았다.

### B-5. dry 실측 (설치본 stock-migrate, 2026-10-10 05:58Z, 쓰기 없음)

명령(실행 뒤 lake `_tmp/` 비어 있음·`CURRENT`=8 확인): `stock-migrate symbols us-daily --archive data/state/us_identity/archive --lake-root data/lake/canonical --day 2026-10-09 --inactive data/state/us_identity/lists/date=2026-10-09/inactive.parquet --evidence <scratch>/evX.csv --out <scratch>/dryX` (cwd = 저장소).

| 변형 | 증거 | 결과 |
|---|---|---|
| A | 기존 TXSE 5행(10-05) + TCBI 행 | DRY_RUN, events 37, replay 통과, disagreements 0. DDS·ET·SUN·SUNC·USAC → TXSE **@2026-10-05 FILING**, TCBI → TXSE **@2026-10-08 FILING**, TCBIO DELISTED(massive 10-08). 관문 5 기준 TCBI 가 Filing 이므로 통과 조건 충족. |
| B | A + `RENAMED,TCBIO,TCBI.B,TXSE,2026-10-08,0001077428-26-000074` | DRY_RUN, events 38, replay 통과. TCBIO 가 DELISTED 대신 RENAMED → TCBI.B@TXSE @2026-10-08. |

TCBIO 새 철자: 디렉터리 ACT `TCBI$B`, NASDAQ 표기 `TCBI-B`, CQS `TCBIpB`, 8-K 표기 "TCBI PRB". 원장은 `directory_key`(`$`/`-`/`/` → `.`) 철자를 쓰므로 `TCBI.B` 로 시험했다. KIS 철자는 미확인. 우선주는 roster 필터(common_stock_name_markers.v4) 밖이라 standing 은 새 창을 열지 않는다 — B 를 쓸지는 리드 판단.

### B-6. 같이 드러난 위험

1. **같은 날 재판정 시 중복 mint.** `us_daily.rs:352` `listing_open = e.valid_from_ns() < today && …` — 판정일 자정에 열린 창(그날 이미 적용된 LISTED)은 기준선에서 빠진다. 실증: `data/research/us-identity-stage/dry_2026-10-09-txse/`(10-08 일을 gen-8 위에서 증거로 재판정한 dry, generation_before 8)가 BBCI → US-000019741, WORX → US-000019742 를 LISTED 로 내는데, gen-8 에는 이미 BBCI = US-000019739, WORX = US-000019740 (us-identity-archive LISTED, 10-08)이 있다. 이 dry 를 `--apply` 하면 같은 티커·같은 venue 에 두 id → 이후 Ambiguous. STATUS "다음 ②(TXSE 5종목 반영, dry = 관문 통과)"가 이 10-08 재판정을 가리킨다면 적용하면 안 된다. TXSE 5행은 아직 취하지 않은 **10-09** one-shot 에 TCBI 행과 같이 넣는 것이 안전(변형 A/B 로 실측).
2. **standing 의 날짜 오류.** 10-09 보고 그대로 커밋됐다면 5종목 이동일 10-09(실제 10-05), TCBI 10-09(실제 10-08). 이번 보류 덕에 쓰이지 않았다. 증거 없는 venue 이동이 유니버스 밖 종목이면 관문 5 가 보지 않으므로, 같은 날짜 오류가 조용히 커밋될 수 있다(관문 1 은 Directory 를 증거로 인정).
3. **TCBIO 를 DELISTED 로 닫음.** Massive `delisted_utc` 10-08 은 Nasdaq 종료일일 뿐, 증권은 TXSE 에서 계속 거래(8-A12B 0001077428-26-000074). 관문 1·5 를 통과하므로 보류되지 않는다 — 정직성 결함.
4. **2026-11-09 TCBI → TXCP 예고.** SEC company_tickers CIK 쌍으로 RENAMED(`CikPair`)가 나올 텐데 Massive 근거가 없으면 관문 5 에서 다시 보류된다. 같은 8-K(…-000061)를 근거로 `RENAMED,TCBI,TXCP,TXSE,2026-11-09,0001077428-26-000061` 증거를 미리 준비할 수 있다.
5. 10-09 LISTED 중 CTAG·ILS·OILT·PWRX·TXS(ETP, TXSE)는 10-06 디렉터리에 이미 F 로 있었다 — 상장일이 첫 roster 반영일(10-09)로 기록된다(실제보다 늦음, 대략치). 범위 밖 관찰.

---

## 확인하지 못한 것

- cargo 미실행: 수정안·fixture 의 Rust 컴파일·실행 결과 없음. 규모 수치는 Rust 의미를 옮긴 Python 재현으로 얻은 것이다(정렬·레코드 키·supersede 2단계·is_valid_at·Resolved 조건 동일하게 구현). 판정용 실행 = `cargo test -p stock-symbol --test golden_security`.
- `us_identity/snapshots`·`lists` 의 ACY/MPU FIGI 이력, US 유니버스 파일의 MPU 행은 열지 않았다.
- TCBIO 의 KIS 철자, TXSE 주문 거래소 코드.
- 유니버스 10-06 판본에서 TXSE 4종목이 빠진 정확한 원인(UNSUPPORTED_EXCHANGE 추정).
- standing 작업의 예약 명령 원문(설치본 cmd 에서 찾지 못함) — dry 인자는 보고서의 상대 경로(`data\state\…`)로 맞췄다.

## 산출물·정리

- scratch: `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\fff6f02c-f708-4238-b415-d6181075e1a9\scratchpad\acy-rca\` (sim*.py, dump.py, web/ EDGAR 원본, evA/evB.csv, dryA/dryB 보고, um_*.json).
- 저장소 쓰기 = 이 문서 하나.
- 조사 중 띄운 `grep -rl 0001104659-26-108945 data scripts docs`(PID 41604, 읽기 전용)가 남아 있어 그 프로세스만 종료했다.
