# TRADING-PIPELINE 코드 대조표 (1:1)

> **보관(2026-10-18)**: 대조 기준이 통합 머리 6a14831de 이전(rel/20261013 + 그날 브랜치)이다. 10-18 기준 사실은 `plan/FINAL-FORM.md` §2 '지금' 열과 `docs/research/2026-10-18-flow-facts.md`.

> 목표 명세 `plan/impl/TRADING-PIPELINE.md` 의 항목마다 지금 코드가 무엇을 하는지 줄 단위로 대조한 표. 요약·우선순위·담당은 그 문서 §18, 정민님 결정은 §19.
>
> - 대조일 2026-10-13 저녁, 읽기 전용(cargo·env·data 접근 없음). 실행으로 확인한 것은 없다 — **OK = 코드 존재 + 배포 패키지 도달 + 호출 경로까지 읽어서 확인**, 가동 실적·지연은 실측 아님.
> - 기준 코드: rel/20261013(ada257c59) + 그날 작업 브랜치(c2-preinstall·wk/af-preinstall·wk/02-preinstall·wk/02-starter·wk/2a-sb50cxl·wk/2a-d5band·wk/ec-sb52). 목록 밖 브랜치(wk/af-tiers·c2-sb47·c2-sb54·af-sb54·c2-sb56·wk/af-sb43)에만 있는 기능은 공백으로 셌다 — 통합(33) 뒤 재대조에서 바뀐다.
> - 표지: **OK** = 구현됨 · **OK**(브랜치·미빌드) = 작업 브랜치에만 있고 아직 빌드 안 됨 · △ 부분 · ✗ 공백 · ⚠ 모순(명세와 코드가 다름, 어느 쪽이 틀렸는지 비고) · ? 미확인.
> - 대조 뒤 담당자 정정: §12-2 '플레이북별 추가 트리거 소비자 0'은 c2 가 d87761984(오늘 묶음)에 이미 연결했다고 답함(manage.rs playbook_stop → propose_playbook_add). 대조가 그 이전 코드를 읽은 것으로 보이며 재대조에서 확인한다.
> - **재대조 2026-10-14 (de, b6·c2 몫, 통합 미리보기 17b74ddd4)**: §7·§8·§9·§10·§11·§12·§13·§14 와 §17 의 보유·청산·주문·모의 행을 갱신했다(각 절 머리 표지, 절 끝에 남은 구현 목록). §1–§6·§15·§16 은 다른 담당의 재대조 몫이고, 아래 집계 표는 아직 10-13 기준이다.

## 집계

| 범위 | OK | OK(미빌드) | 부분 | 공백 | 모순 | 미확인 |
|---|---|---|---|---|---|---|
| §1–§6 데이터·유니버스·발굴·셋업·레벨·맥락 | 38 | 0 | 29 | 17 | 3 | 0 |
| §7–§10 시나리오·점수·진입·사이징 | 58 | 0 | 15 | 5 | 5 | 0 |
| §11–§17 실행·보유관리·청산·킬·데스크·측정·KR/US | 32 | 4 | 19 | 15 | 6 | 4 |
| **계** | **128** | **4** | **63** | **37** | **14** | **4** |

(표 행 기준 자동 집계 — 각 절 보고서의 자체 집계와 행 묶음 방식이 조금 다를 수 있다.)

---

# §1–§6 데이터·유니버스·발굴·셋업·레벨·맥락

- 명세: `plan/impl/TRADING-PIPELINE.md` v1 (d9819aa2e) §1 데이터 수집 · §2 유니버스 · §3 발굴 · §4 셋업 · §5 레벨·존 · §6 맥락
- 코드 기준(읽기 전용): **rel** = `C:\t\33-int` HEAD ada257c59 (rel/20261013). 오늘 밤 브랜치(`git show <ref>:<path>`): **c2** = c2-preinstall(2663a5c11) · **af** = `wk/af-preinstall`(b89e5a5c3, 과제문의 `af-preinstall` 은 이 이름) · **02** = wk/02-preinstall(7d42243a9) · **02s** = wk/02-starter · **cxl** = wk/2a-sb50cxl · **d5** = wk/2a-d5band · **ec** = wk/ec-sb52.
- 목록 밖 브랜치(오늘 세트 아님 — 해당 항목은 공백 + 메모): wk/af-tiers(TIERS·hold, "Not compiled yet"), c2-sb47, c2-sb54/af-sb54, c2-sb56, wk/af-sb43 등.
- 배포 세트(rel `scripts/ops/deploy/deploy-20261006.ps1:226`): S04 1.6.0 · S04R 1.1.0 · S03S 1.2.0 · S06 1.1.0 · S07 1.0.0 · S08 1.0.0 · S09 1.1.0 · S10 1.1.0 · S11 1.0.0.
- 가동 근거: 예약 작업 목록은 `schtasks /query`·`Get-ScheduledTask` 읽기만(2026-10-13 16시대). **실 deploy.toml 은 읽지 않음**(계좌 필드 가능) → `[collector] ranks`, `OHLCV.M1` 표, US 유니버스 경로는 `operator.example.toml`·스크립트로만 추정, "실 deploy.toml 미확인"으로 표기.
- 하지 않은 것: cargo·테스트 실행 없음, env·data/ 읽기 없음. "완료" = 코드 존재 + 배포 패키지 선언/바인딩 + 러너 호출(또는 예약 작업 생산자)까지 확인한 것. 실제 가동 실적(행 수·지연 실측)은 확인 안 함.
- **재대조 2026-10-14 (84, 02 몫 §1–§4)**: 기준 코드 = 통합 헤드 `bc020e2e5`(`wk/33-tonight-base`) + `wk/02-final` 685f64d56(감시 목록 §2 게이트, 미병합) + `wk/ec-sb52` 80aea947e. 앞선 읽기 전용 탐색기(329724895 기준)의 판정 변경 제안은 단서로만 쓰고 행마다 bc020e2e5 에서 다시 대조했다. 8f(@17b74ddd4)가 이미 고친 §1 행은 내용을 지키고 새로 참인 것만 덧붙였다(표지 `**재대조 10-14(84 @bc020e2e5, 미빌드)**`); rel(ada257c59) 밖 코드는 전부 미빌드 — 판정 표지에 (미빌드). 새 행 4개(§1-1 NXT 분봉·창 밖 보유 레인, §2 아침 stage/promote, §3-4 감시 목록 게이트). §5·§6 은 af(8f) 몫이고 아래 집계 표는 아직 10-13 기준(§1–§4 판정 이동은 행 비고의 '(10-13: …)' 로 읽는다). 운영 파일(실 deploy.toml·env·예약 작업)은 읽지 않아 해당 항목은 '운영 미확인'.
- 판정: 완료 / 부분 / 공백 / 모순(명세와 코드가 서로 다른 사실을 말함 — 대개 명세 정정 대상). 영향: 상/중/하(수익·정확성).

---

### §1 데이터 수집

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §1-1 | KR D1 = KRX Open API, 08:15 아침 연쇄, 늦으면 09:20 | `scripts/ops/bin/kr-morning-chain.cmd:1-60`(rel) → `ingest_daily.py --provider krx`(보드 전체). 예약 `STOCK Ingest D1 KR morning` 08:15(+09:20 재시도, 체인 주석). 미발행 = 종료 5 · (84) 체인 단계 8 = 유니버스 stage(`kr-morning-chain.cmd:57` → `universe-stage.cmd`, 메모리 부족이면 `:60` 에서 건너뜀) — §2 새 행 | **OK** | 상 | 체인 뒤 단계: 1b regular_session_values → setup_facts → screen_inputs → market_context → analysis_universe → core_screen → daily_values **재대조 10-14(84 @bc020e2e5, 미빌드)** 재시도 = 08:15 + **08:40** + 09:20(체인 머리말 `kr-morning-chain.cmd:4-6`, 7c29f4baa). 08:40 트리거가 실제로 등록됐는지는 운영 미확인(예약 작업은 저장소 밖). |
| §1-1 | US D1 = KIS HHDFS76240000, 07:15 잠정 / 20:20 확정 | `python/stockbot_io/providers/us/kis_daily.py`(rel). 예약: `Ingest D1 US` 07:00 · `US atlas` 07:15 · `US retry` 08:00 · `US final` 20:20 | **OK** | 중 | **명세 시각 부정확**: 러너 유니버스 수집은 07:00(애프터 도중, 거래량 r0), 07:15 는 아틀라스 |
| §1-1 | 정규장 거래량(regular_session_values.v1) → 셋업 커널 거래량 | derive.rs:147-159: 평균 거래량·돌파 거래량비·ZONES·CONFLUENCE 도 정규장 레인, 모르면 `volume_basis=DAILY[:REGULAR_VOLUME_UNKNOWN]`; 셋업만 미판정(derive.rs:111,516). 반영 유예 120 s(`regular_session_values.rs:33`). 생산 kr-morning-chain.cmd:14,44 · minute-kr-daily.cmd:12 | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 주봉 존 거래량은 공식 거래량 그대로(derive.rs:156-159). **KR/US 비대칭**: 생산자 KR 전용, US 레인은 `volume_basis=DAILY`(애프터 포함, derive.rs:155) · (10-13: **셋업만** 정규장. `FEATURE.avg_volume_20`·돌파 거래량비·ZONES 는 공식 일봉 거래량(애프터 포함) 그대로(derive.rs:110-112 "moving them is a later item"). 2026-09-14 이후 세션에만 대체. 정규장 값 채택 = 적재 + 15분(`stock-lake` daily_values.rs:58 DAILY_VALUE_ADMISSION_DELAY_NS) → 08:15 체인이면 S 의 셋업 판정 ≈08:35 이후, 09:20 재시도 경로면 ≈09:40(장중) — 명세 "늦으면 09:20" 에 +15분 빠짐) **재대조 10-14(84 @bc020e2e5, 미빌드)** 변동 없음 — 위 8f 내용 유지. 생산 스크립트는 KR 뿐(`kr-morning-chain.cmd:50`·`minute-kr-daily.cmd:12`), US 생산자 없음 → US 레인 `volume_basis=DAILY` 비대칭 그대로. 위 비고의 '+15분' 은 낡음(120 s, `derive.rs` 머리말 · `regular_session_values.rs:33`). |
| §1-1 | KR M1 = KIS WS(HOT) + REST 매분 테이프 → 진입 가격·확인·PM | `rust/stock-stream/src/tape.rs:1-25,113-136`(rel): HOT 전 종목 FHKST03010200 매분 → `bars_rest`; S1 은 WS. 러너 레인 = 테이프 하나 · (84) REST 테이프가 켜지면 `--tape-keys 2` 가 기본: `deploy.rs:300-302 DEFAULT_TAPE_KEYS=2`, `:2411-2412` 인자 방출, `[collector] tape_keys = 1` 로 끔, `:3070 collector_tape_keys` 검사; 수집기는 env 에 시세 키가 하나면 테이프 하나로 돌고 헬스 `snapshot.tape_keys`(asked/running)로 말함(`stock-stream.rs:172,348-376`, `collector.rs:648,993-995,1043-1044`, b61b8971a) | **OK**(미빌드) | 상 | 테이프는 **첫 키만**(collector.rs:74-78, 1372-1373). 용량 문제는 §1 '판단 지연 0' 행. 실 deploy.toml 의 `OHLCV.M1` 표(레인 원천 M1) 미확인 **재대조 10-14(84 @bc020e2e5, 미빌드)** '테이프는 첫 키만' 은 낡음 — 기본 2키. 수집기 모듈 머리말 `collector.rs` 머리말 'Two keys (SB-42)' 절('The REST tape stays on the first key')도 낡음(코드가 이김). 실제 env 에 둘째 시세 키가 있는지·실 deploy.toml 의 `OHLCV.M1` 표·`tape_keys`: 운영 미확인. |
| §1-1 | US S1 = KIS WS 키별 40칸 → US M1 롤업(SB-47) | WS 40칸×키(collector.rs:11, 67-73, rel), stream_coverage(rel). US M1 롤업은 c2-sb47(목록 밖) · (84) `deploy.rs:310 MINUTE_LANE_MARKETS = [Kr, Us]`(b8d891d93): 요구된 미장 종목의 M1 레인도 KR 처럼 REST 테이프에서 옴; `lane_cause.rs:7,51,64` 가 US 에도 TAPE_* 원인을 붙임(`LaneCauseSources.tape_markets`) | **OK**(미빌드) | 상 | US 판단 = M15 단일(`US_PRICE_LANE_IS_TRIGGER_TF`, S04 1.6.0 머리말). 02s STARTER_ENTRY 는 칸 순서만 **재대조 10-14(84 @bc020e2e5, 미빌드)** 'US 판단 = M15 단일(`US_PRICE_LANE_IS_TRIGGER_TF`)' 은 낡음 — `rust/` 에 그 심볼 없음(S04 1.6.0·S03S 주석에만 남음). 소켓 40칸은 S1 용으로 그대로. 미장 테이프의 호출 용량(8콜/s/키)·실가동 지연은 미측정, 미장 WS 호가 래더 채움은 미확인(운영 미확인). |
| §1-1 | 호가 10단계(WS H0STASP0 / REST 15분) → 스프레드·피벗 매도잔량 기록 → 호가 사실 | lake `quotes.v2` = 최우선 호가 + 상위 5단 잔량 합(`stock-stream/README.md` quotes 행, rel). REST 호가 = M15 경계 + 진입 대기 종목 수 초 간격(tape.rs:113-136, pending_book). 러너: 호가 없음/30 s 초과 = `DATA_NOT_READY`(plan.rs:61), 스프레드 > 50 bp = 기록만(plan.rs:66,3757-3763) · (84) `stock-stream/src/quotes.rs:132 LADDER_LEVELS=10`(`quotes.v3`), 가중 0 기록 행 `book_imbalance5/10`·`book_spread_ticks`·`book_pivot_sell_depth`(`stock-strategy/src/playbook/score.rs:1274-1295`) | △ 부분 | 중 | **명세 오류**: 저장은 10단계가 아니라 1단 + 5단 합(10단계는 데스크 live). 피벗 매도잔량 사실 없음. 호가가 진입 **필수 입력**인 점 명세 소비 칸에 없음 **재대조 10-14(84 @bc020e2e5, 미빌드)** 위 '저장은 1단 + 5단 합' · '피벗 매도잔량 사실 없음' 은 낡음 — KR 은 10단계까지 저장, 기록 행 있음. 남은 것: 미장 호가 깊이와 WS 행이 래더를 채우는지 미확인(테이프 경로만 읽음). △ 유지. |
| §1-1 | 순위 KR·US 매분 → rank_snap → S11·intraday_rank·sector_hot_count | `stock-stream/src/ranks.rs:1-45,78,93-105`(rel): KR VOLUME·FLUCT 보드(0001/1001)별 30줄, US_UP·US_AMOUNT; 러너 `composition/ranks.rs:47` 150 s 지나면 stale; 소비 `score_inputs.rs` intraday_rank·sector_hot_count, `discovery.rs` INTRADAY_MOMENTUM_V1 · (84) `ranks.rs:41,130 KR_PRICE_BANDS`(US 는 `US_PRICE_BANDS`): 기본 보드 + 가격대별 쪽을 더 읽음; S11 규칙 배포에 `[collector] ranks` 가 없으면 `S11_RANKS_NOT_CONFIGURED` 로 거부(`deploy.rs:299,3061`) | **OK**(미빌드) | 중 | 수집 켜짐 = `deploy.rs:201,2039` `[collector] ranks` — **실 deploy.toml 미확인**(example 에 없음). 보드별 30위까지만 보임. 순위 폴은 둘째 키(collector.rs:1406-1425). US 목록은 시장 필터로 US 창에서만 폴(1407-1414) — US MOM 실제 발화는 미확인(명세 SB-65) **재대조 10-14(84 @bc020e2e5, 미빌드)** '보드별 30위까지만' 은 낡음(기본 + 가격대 쪽). 'ranks 가 실 deploy.toml 에 있는가' 는 거부 규칙 덕에 S11 포함 배포는 보장되나 US 창 실제 발화·실 파일은 운영 미확인. |
| §1-1 | VI 10초 폴 → 진입 보류 X-3, 다리 | `stock-stream/src/vi.rs:10-15,85-87,158-168`(rel): FHKST01010100, 10 s 또는 ⌈대상/4⌉ s 로 늘어남, 4콜/s; 러너 VI 30 s 초과 = `VI_UNKNOWN` → `DATA_NOT_READY`(plan.rs 표 3행) · (84) `vi.rs:91-93,179,611` 머리 + `VI_TAIL_PER_SWEEP=8` 꼬리(가장 오래 안 본 순) | △ 부분 | 상 | **용량**: VI 대상 = 보유·주문·진입 대기·시나리오 준비 후보 전부. 대상 > ~120 이면 주기 > 30 s → 근접 순 뒤쪽 후보는 **첫 트리거 틱이** VI_UNKNOWN 으로 DATA_NOT_READY. 거절 뒤 그 후보는 PENDING_ENTRY 로 올라 소켓·pending_book·VI 앞줄을 받고 다음 분 재트리거(hot_set.rs "Pending entries") → 놓침이 아니라 ≈1분 진입 지연(판단 지연 0 위반). 다리(사다리)의 VI 보류는 미확인 **재대조 10-14(84 @bc020e2e5, 미빌드)** 위 '주기 ⌈대상/4⌉ s 로 늘어남 · VI_UNKNOWN → 첫 트리거 틱 DATA_NOT_READY' 용량 문장은 낡음 — 머리 대상은 10 s 안, 꼬리가 나머지를 돌림. 대상 집합은 그대로. 다리(사다리) VI 보류 미확인. VI 가 어느 키·페이서를 쓰는지는 문서 간 불일치(`vi.rs` 머리말 'the tape's KisRest' vs `collector.rs` '둘째 키') — 미확인. △ 유지. |
| §1-1 | KR 공시 = DART 목록 전 종목 + 보유·HOT 300초 폴 | `composition/disclosure.rs:11-36`(rel), 예약 `STOCK Data runner_inputs disclosures_kr` 07:00부터 5분 반복 12시간(hot_demand 대상), `ACC inputs KR` 19:30(전 종목 목록) | **OK** | 상 | 폴 = 07:00–19:00 KST. 폴 침묵은 A11 창 '깨끗' 증명 아님(정직) (84 @bc020e2e5) 변동 없음. 추가: 당일 목록 영수증 `dart_list_receipts.v1` 생산 = `poll_adverse_disclosures.py:268,368`(촉매 커버리지, §3-2 MOM 행). |
| §1-1 | US 공시 = SEC 8-K + 영수증(SB-54) → catalyst·no_news·청산 | 수집: 예약 `runner_inputs disclosures_us` 18:00부터 5분 반복 14시간. 판단: `disclosure.rs:38-44` US = `NotApplicable`; c2 3800ffae0 catalyst = `US_8K_NOT_WIRED` · (84 @bc020e2e5) 판단 연결됨: A11 `disclosure.rs:222 entry_gate` 의 US 분기(`:163 us_feed` — SEC fetch 영수증이 덮는 구간) ← `runner.rs:7629,11685`; 촉매 `disclosure.rs:711 catalyst` US 분기 ← `runner.rs:8567`; no_news `disclosure.rs:609 us_news_window`; 8-K 항목→분류(`stock_strategy::disclosure::SEC_8K_ITEMS`: 4.02·1.03 차단+청산, 3.01 신규 차단, 3.02·3.03 동결, 1.01 촉매 양, 머리말 `:36-46`, 오너 D5 10-14); `US_8K_NOT_WIRED` 없어짐(535f0f63e) | **OK**(미빌드) | 상 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 공백 해소(코드): 진입 게이트·촉매·no_news 에 더해 보유 종목의 청산·동결 판정에도 US 분기가 있음(`disclosure.rs:395-419`, 청산 `:308 exit_trigger`·동결 `:338 freeze_trigger`). 주의: A11 '깨끗함' 은 SEC fetch 영수증이 창을 덮어야 성립 — 못 덮으면 `DisclosureGate::Unknown`(신규 위험 `DATA_NOT_READY`), no_news 는 `US_8K_COVERAGE_UNSTATED`. 영수증이 실제로 창을 덮는 비율·폴 지연 실측 없음, 8-K 항목 → KR 분류 대응의 정확성 미검증. (10-13: ✗ 수집만, 판단 연결 0 — SB-54 는 목록 밖 브랜치) |
| §1-1 | KR 수급(외국인·기관·개인, 공매도, 신용) → 점수 기록 행·flow 축(SB-64) | 기록 행 9개 `composition/kr_flow.rs:1-26,84-95,429-458` → 러너 `runner.rs:4040,6394-6406,7913-7920` → `score.rs:1261-1302` RECORD_ROWS → `plan.rs:3963-3972,4095-4113`(score_rec_*). 신용 원천 `stock-stream --credit-daily`(`bin/stock-stream.rs:73,828-841`) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 보유 관리 flow 축 소비자 없음(manage.rs 검색 0). `--credit-daily` 예약이 저장소에 없음 · (10-13: 명세 '장후'와 달리 장중 4회도 수집 중(문서 밖)) (84 @bc020e2e5) 변동 없음. `--credit-daily` 예약 없음 재확인(`scripts/` git grep 0건) → 신용잔고 행은 `MARGIN_NOT_COLLECTED`(`kr_flow.rs:359`). 호출량·`FHPST04760000` 단위 배수는 미측정(리드 몫, 키 실행 필요). |
| §1-1 | 프로그램 매매 KR → 기록 행 | `kr_flow.rs:72-75,102-104,543-566` program_rows; `runner_inputs.rs:202` FLOW_SETS; 생산 `scripts/ops/data_jobs/symbol_features.py:13,50`(kr_flow 20:30) | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 값 = 직전 세션 일별(장중 아님 — 명세 정정). `kr_flow.rs:72-77` 주석 낡음 |
| §1-1 | 업종지수 장중 KR(KIS 46) → 섹터 열기 원천(SB-64) | 수집 `stock-stream/src/sector_index.rs:1-20`(46 업종 + 0001/1001, 60 s, 둘째 키 `collector.rs:1490-1505`) → `quotes.rs:119,192,293` → `runner.rs:9231-9238` → 기록 행 `runner.rs:7898-7912`; 오늘 섹터 수익 `runner.rs:7919-7945`·`sector_index.rs:432-480` | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 섹터 열기 4입력 중 3개가 지수, `sector_hot_count`·`sector_leader_rank` 는 구성원 기준(`score_inputs.rs:28-34`). `score_inputs.rs:47-49` 주석 낡음 · (10-13: 명세 일치(목표)) |
| §1-1 | 섹터 ETF US 11종 **실시간** → 섹터 열기·국면 | 일봉 `scripts/ops/bin/us-daily-final.cmd:10,25`(reference_etfs 20:20) → RS 2행 `derive_sector.rs:14-24`; 장중 SPDR 11 + SPY·QQQ 60 s `sector_index.rs:22-27,89` → `runner.rs:7919-7945`; 섹터 국면 기록만(`derive_sector.rs:35-45`) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 쪽 낡음(§1 64행 '일 1회·실시간 아님'). US 폴은 US 창 REST 테이프가 켜져야 돎(`collector.rs:1900-1903`, 실 deploy.toml 미확인) · (10-13: **명세 오류**: 판단 경로는 섹터 ETF 를 쓰지 않음, 실시간 아님) |
| §1-1 | 지수 D1 KR·US, 확정 18:30(KR) → RS·국면·폭 | ingest_benchmarks.py:107-120 `KR_INDEX_FINAL_HOUR=(18,30)`, 415-418 18:30 전 실행 거부; ingest_daily.py:32-34,575-586(KOSDAQ 보드 지수 605-610). 개정 = 창 재수집·값 다르면 revision+1 | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** **KR/US 비대칭**: 18:30 커서 KR 전용, US 는 07:15 잠정/20:20 확정 재관측(us-daily-final.cmd) · (10-13: KOSDAQ 기준지수 없음(SB-56, c2-sb56 목록 밖). SB-66(2a-idxfix)은 데스크 캐시 쪽) |
| §1-1 | 재무·펀더멘털 → 관측 태그(가중 0) | 수집 ingest_fundamentals.py·dart_fundamentals.py·sec_fsds.py·stock-analysis piotroski.rs; 점수표에 재무 행 없음 | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 깊이 미검증(관측 태그 소비처 미추적) · (10-13: 깊이 미검증) |
| §1-1 | 기업행위 → 수정주가·포지션 재기준 | manage.rs:804-817,970-972 `CORPORATE_ACTION_REFUSED/PENDING/SUSPECTED`; 가격 기준 뷰 derive.rs(재독 안 함) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · (10-13: factor 없는 행위 = 레인 절단 → 셋업 미판정(§3 모순 행)) |
| §1-1 | 매물대 = lake M1 + 크레온 5분, 일 1회 빌드 → 레벨 근거 E2 | 리더 VolumeProfileBook(volume_profiles.rs:315), derive.rs:1520 from_lake, runner.rs:6381 refresh, 60세션(derive.rs:622); 생산자 래퍼 끝 minute-kr-daily.cmd:16(`--last-sessions 3`)·minute-us.cmd:15 | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 예약 작업 정의는 저장소에 없음(data_requirements.py:179 이름만) — `C:\stock\bin` 배포 확인 필요. M1 적재 종목만(KR 상위 4,000, US 500) 밖은 `vp_evidence=NOT_READY`. **KR/US 비대칭**: US 500 vs KR 4,000, KR 만 크레온 M5 · (10-13: **일 1회 빌드 생산자 없음**(1회성 백필만) → 백필 뒤 새 세션 프로필이 안 쌓여 창이 낡음. 크레온 = 상폐 없음(생존편향, source_revision 기록)) |
| §1-1 | 애프터마켓 분봉 KR(bars_ext) → AFTER_H_BREACH(SB-67) | 판단 소비 = `bars_rest_ext`(수집기 REST, 보유 한정): extended_tape.rs:1-25, runner.rs:8581-8601, manage.rs:10135-10150 `AFTER_H_BREACH`(손절 − 0.3 D1-ATR). `bars_ext` 는 데스크 차트만(chart.rs:190,3204) · (84) NXT 는 수집·읽음: `extended_tape.rs:13-20,43` 이 `bars_nxt`(NXT 프리 08:00–08:50 · 애프터 15:40–)를 KRX `bars_rest_ext` 와 따로 관측 — 아래 새 행 2개 | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** NXT 미수집(`NXT_NOT_COLLECTED/SUPPORTED`), 모의 계좌 확장 주문 미지원, 비보유 종목 확장 분봉 미사용. **KR/US 비대칭**: KR 16:00–20:00 J 만, US 프리·애프터; KR 15:40–16:00·NXT 안 읽음 · (10-13: 데이터셋 이름 명세 부정확) **재대조 10-14(84 @bc020e2e5, 미빌드)** 8f 의 'NXT 미수집(`NXT_NOT_COLLECTED/SUPPORTED`) · NXT 안 읽음' 은 낡음 — `NXT_NOT_COLLECTED` 는 lake 에 `bars_nxt` 자체가 없을 때만. 그대로인 것: 비보유 종목 확장 분봉 미사용, KRX 15:40–16:00 은 KRX 쪽에서 안 읽음, 공급사 백필 `bars_ext` 는 판단 경로 미소비(데스크 차트만). △ 유지. |
| §1-1 (신규) | NXT 분봉(KR) → 보유 종목 확장 세션 손절 ⑦ (D7) | 수집 `stock-stream/src/nxt.rs` + `tape.rs:87-96`(`bars_nxt`, 구분 `NX`, 보유 lot·작업 주문 `held_due` 만, 각 주기 KRX 뒤); 스키마 `stock-lake/src/schema.rs:324 BARS_NXT_DATASET`; 읽기 `extended_tape.rs:13-20,43 NXT_DATASET`; 모의 체결 가격 `execution/extended_hours.rs:22`·`market_feed.rs:141` | **OK**(미빌드) | 중 | d2688928e·775589423·064e5b941, 정민님 D7 10-14. 보유 한정 — 후보·비보유의 NXT 분봉은 수집·소비 안 함. 실 수집 가동·행 수 미실측. |
| §1-1 (신규) | 창 밖 보유 종목 연장 세션 레인(held lane) | `stock-stream/src/held_lane.rs`(`run` :759), `collector.rs:86-94,692,838,893`: 시장 창이 닫힌 동안(KR 08:00–08:50, US 프리·애프터 중 클램프 창 밖) lot·작업 주문의 연장 세션 분을 REST 로 — 첫 키, 열린 창의 테이프 클라이언트·페이서 공유, `LaneGates` 로 창과 쓰기 충돌 없음; 헬스 `held_lane` | **OK**(미빌드) | 중 | a62814dc2. `--rest-tape` 일 때만. 실 가동·지연 미실측. |
| §1-2 | PIT: 완료봉·available_at·occurred≤available≤ingested≤decision, DART 무시각 = 다음 세션, 정정 = revision | 이전 근거 유지 + extended_tape.rs:15-16(ingested_at_ns 이전 행만) | **OK** | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 호가·순위·VI 재독 안 함 |
| §1-2 | NO_TRADE ≠ MISSING, 1초·1분 공백 원인 | coverage.rs:44-47 S1(WS)만 NO_TRADE/NOT_WS_SUBSCRIBED/FEED_MISSING; 러너 lane_cause.rs:149 `WS_SLOT_FULL:<limit>` | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** KR REST M1 무거래 분은 행·원인 없음(`tape_age` 만). **KR/US 비대칭**: US 는 stream_coverage 초 단위 원인, KR 은 없음 · (10-13: S1(WS)만. **WS_SLOT_FULL 코드 없음**(구독 안 됨과 합쳐짐). REST M1 테이프의 무거래 분은 행 없음(원인 행 없음)) **재대조 10-14(84 @bc020e2e5, 미빌드)** US 도 REST 테이프 원인(TAPE_*)을 `lane_cause::explain`(`lane_cause.rs:7,51,64`)이 붙임(KR·US) — 8f 의 'US 만 초 단위 원인, KR 은 없음' 은 원인 표기까진 해소. 그대로인 것: 무거래 분의 행 부재(lake 에 원인 행 없음), 원인은 조건 문구에만. △ 유지. |
| §1-2 | 지수 일봉 확정값만 판단 입력(SB-66) | §1-1 지수 행과 같은 근거(ingest_benchmarks.py:107-120,415-418; ingest_daily.py:575-586) | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** **KR/US 비대칭**: 위 지수 행과 같음 · (10-13: 명세 내부 불일치: §1-2 는 규칙으로, §1-3 은 공백으로 적음. 판단 경로는 사실상 확정값, 규칙(18:30 커서·개정 창)은 목록 밖) |
| §1-2 | KR 분봉 시가·종가 단일가 거래량 귀속(SB-43b/43c) | 43b 수집 경로 고침: 백필 kis_minute.py:187-215 `closing_auction_relabel`, 실시간 fetch.rs:315-335 `relabel_closing_auction`; 이미 쌓인 것 move_closing_auction.py(1회성); 43c 크레온 접힘은 매물대 `vp_basis` 원인(derive.rs:606-612) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 시가 단일가(08:30–09:00) → 09:00 봉 귀속 규칙은 코드에서 못 찾음. KR 전용 개념 · (10-13: 매물대·RVOL·종가 위치가 의존) |
| §1-2 | 키 역할: 첫 키 = 판단 테이프, 둘째 키 = 순위·호가·VI·sweep | collector.rs:67-78, 1372-1380, 1406-1425(rel): 첫 키 = REST 테이프; 둘째 키(side_api) = pending-entry 호가·VI·**순위**("The ranking polls ride the second key", 1416)·데스크 live/sweep | **OK** | 하 | 명세와 일치. 수집기 모듈 주석(collector.rs:17-18, 704-708 "on the tape's client")은 낡음 — 코드가 이김 **재대조 10-14(84 @bc020e2e5, 미빌드)** 기본 `tape_keys=2` 이면 둘째 키도 테이프를 돎 — '둘째 키 = 부수 폴' 은 `tape_keys=1` 일 때 기준. 키별 분담 세부는 `collector.rs` 코드를 재독하지 않음(미확인). |
| §1 목표 | 판단 지연 0(제때) | tape.rs:1042-1072: 정규장 주기에서 **live 레인은 마감 시각 무시하고 전부** 폴, 첫 접촉만 50 s 예산; 8콜/s(첫 키). HOT 순서 = 근접 순(collector.rs:2283-2299) · (84) `tape.rs:996-1040 TapeClass`(보유·작업 주문 → PENDING_ENTRY → 후보 → 관찰 이름 순으로 매분 머리), `tape.rs:1039,1183-1187 TapeView.arrival`(클래스별 분 종료 → 수신 지연)·`arrival_ws_held`(소켓 보유 종목 간격)(fe0a68f26); 머리·꼬리 + 기본 2키 | △ 부분 | 상 | HOT live 레인 > ~400 이면 한 주기 > 60 s → 전 HOT 종목 M1 이 분 단위로 밀림(뒤쪽 = 근접도 낮은 쪽이지만 그 종목들의 트리거·시나리오·SESSION.ACTIVITY 도 지연). 둘째 키 예산은 테이프에 안 씀 **재대조 10-14(84 @bc020e2e5, 미빌드)** 순서·도착 지연 계측 코드는 있으나 실가동 지연은 아직 미측정 → △ 유지. 위 '한 주기 > 60 s' 산식은 첫 키 단독 기준(8 콜/s) — 2키 기본이면 절반(둘째 키 실존 운영 미확인). |
| §1 목표 | 수집 데이터는 판단 어딘가에 쓰이거나 이유 기록 | 새 연결: 애프터 분봉(보유 한정), US 8-K no_news(disclosure.rs us_news_window·영수증), 업종지수; 수급 flow 축은 기록 행만 | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** '쓰이지 않음' 표지를 모은 목록 없음. **KR/US 비대칭**: US 8-K 영수증 없으면 `US_8K_COVERAGE_UNSTATED`; US block·청산·촉매는 D5 로 wk/5a-report 진행 중 · (10-13: SB-64·SB-54·SB-67) **재대조 10-14(84 @bc020e2e5, 미빌드)** 미장 8-K 는 이제 촉매·A11 게이트·no_news 에 쓰임(위 US 공시 행). 남은 미소비 = 공급사 백필 `bars_ext`·수급 flow 축(기록만). |

### §2 유니버스

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §2 | KR 시총 ≥ 500억 | `stock-strategy/src/universe.rs:64,67`(rel) GATE_MIN_MARKET_CAP_KRW · KR_UNIVERSE_RULE `kr_universe.cap-500eok.liquidity-10eok-mean20.2026-10-13`; 시총 = KRX 보드, 없으면 KIS 마스터(universe_gate.rs:20) | **OK** | 상 | |
| §2 | KR 20세션 공식 거래대금 평균 ≥ 10억, n≥5 = n 평균 + TURNOVER_MEAN_N:n, n<5 = TURNOVER_HISTORY_SHORT:n | `composition/universe_gate.rs:18-30,219`(rel), universe.rs:69,73,87-89; runner.rs:7720-7790 gate_kr_discoveries(admitted 에 TURNOVER_MEAN_N) | **OK** | 상 | close×volume 안 씀(공식 ACC_TRDVAL) |
| §2 | HARD 제외 = 거래정지·관리·투자위험·경고·정리매매 | universe_gate.rs:5,23(rel) — kr_status 관측; plan.rs 표 3행 A16 DESIGNATION_BLOCK 도 동일 5종 | **OK** | 상 | 관측 없음 = NOT_READY(통과 아님) |
| §2 | ETF·ETN 제외 | 명시 규칙 없음. KR 유니버스 = LAKE_D1(operator.example.toml:51; deploy.rs:1300-1333) = KRX 주식 보드(--provider krx). ETF 가 lake D1 에 안 들어온다는 것은 원천(주식 보드 엔드포인트) 특성에 따른 **추정, 미검증** · (84 @bc020e2e5) 명시 규칙 있음: `deploy.rs:1659-1678`(`NOT_COMMON:<class>`)·`:1743 kr_class_rule`(KR 심볼 마스터 분류가 STOCK 아니면 ETF/ETN/ETP 제외, b4a1f928b); 리츠·인프라펀드·DR·외국주·투자회사는 `MEMBER_CLASS:<class>` 로 포함하고 기록 | **OK**(미빌드) | 하 | **재대조 10-14(84 @bc020e2e5, 미빌드)** '명시 규칙 없음 · 추정, 미검증' 은 낡음 — 마스터 분류 기반 명시 규칙(rel 에는 없음, 미빌드). 배포 유니버스 = `LAKE_D1`(`deploy.rs:554,1435`): lake D1 전 id − ETF/ETN, **시총·유동성 하한 없음** — 하한은 §2 게이트가 후보 단계에서 적용. 리츠 등 포함은 명세 미언급. (10-13: △) |
| §2 | 우선주 포함 | 제외 규칙 없음(LAKE_D1 전 종목) | **OK** | 하 | |
| §2 | 영숫자 신형 코드(0047N0) 수용 | rel 2b05005a8(02 krcode 병합): analysis_request·ledger·review_market; 수집기 구독은 e454e7fb5 | **OK** | 하 | 러너 유니버스·lake 는 이전부터 보유(87종) |
| §2 | US 보통주(NASDAQ·NYSE·AMEX)·시총 ≥ $3억·20세션 ADV ≥ $1,000만 | `stock-strategy/src/us_universe.rs:47-55`(rel), 판본 생산자 `stock-host/src/us_universe.rs:12-20,131`(master 보통주 필터), 게이트 runner.rs:7799-7850 | **OK** | 상 | US 유니버스 = 월 판본 파일(deploy-20261006.ps1:246, 예약 `US universe monthly` 11-01) — 실 deploy.toml 경로 미확인 |
| §2 | US 도 n≥5 규칙(KR 과 같은) | rel: 20세션 전부 공식이어야 함(window.len()==20 ∧ unofficial==0 ∧ missing==0). 02 feceaf29a: us_floors_min, US_GATE_ADV_MIN_SESSIONS=5 · (84) `composition/us_universe_gate.rs:26` 평균 = 공식값이 있는 세션의 n 평균(n≥5); 생산자 `stock-strategy/src/us_universe.rs:65 US_UNIVERSE_RULE=us_liquidity_floor.v2` | **OK**(미빌드) | 중 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 게이트·생산자 모두 n≥5(rel 위 후속 커밋, 미빌드). 10-13 '빌드 여부 미확인' 은 이 코드가 빌드 전임을 확인. (10-13: △) |
| §2 | 월 판본 생산자와 게이트가 같은 함수 | 02 212b8344c us_liquidity_floor.v2 생산자도 n≥5 · (84) 새 상장은 일일 추가(757e522f2)로 판본 파일에 들어가고, `us-universe-refresh.ps1:70-89` 가 staged 경로(`universe-stage.ps1`)로 deploy.toml 에 넘김 | **OK**(미빌드) | 중 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 같은 규칙으로 정렬. 러너에 닿는 시점 = stage 뒤 스택이 내려가 있을 때 promote 또는 다음 재기동의 promote 단계(스택이 떠 있으면 러너가 `UNIVERSE_REFRESH_PENDING` 보고, `us-universe-refresh.ps1:70-74`). 아래 새 행. (10-13: △ '다음 월 빌드(11-01)부터') |
| §2 | 보유 종목은 판본에서 빠져도 유지 | deploy.rs:2686-2705(rel) keep_held + 경고 "the §2 gate stands before any new entry" | **OK** | 중 | 두 시장 공통 |
| §2 | 장중 MOM 경로도 같은 게이트 | runner.rs:7636-7690 → gate_kr_discoveries / gate_us_discoveries 가 셋업·MOM 신호 전부 거름(rel) | **OK** | 중 | 단 게이트 전 '러너 유니버스' 사전 필터(§3 S11 행) |
| §2 | 셋업 판정 범위 하한 KR 10억·US $1,000만(lake facts_floor) | `stock-analysis/src/setup_facts.rs:48-58`(rel) · (84) 기준 `setup_facts.rs:60 TURNOVER_BASIS=OFFICIAL_TRADED_VALUE_MEAN_20S_N5` | △ 부분 | 하 | **lake setup_facts 작업·데스크 오버레이만** 적용. 러너 STRUCTURE.SETUPS 는 하한 없이 전 종목 판정 후 §2 게이트 — 두 경로 범위가 다름 **재대조 10-14(84 @bc020e2e5, 미빌드)** 러너 `STRUCTURE.SETUPS` 는 KR 배포 전 종목(하한 없음)을 판정하고, lake setup_facts·데스크는 `facts_floor`(같은 규칙·같은 기준)를 적용. 리드 결정 2026-10-14: 러너 셋업 판정에 별도 하한을 두지 않고 HOT 감시 목록(SETUP_WATCH·RANK_SURGE)이 같은 §2 게이트를 통과하게 함 — wk/02-final 74480ecd9+685f64d56(**미병합·미빌드**, §3-4 새 행). 판정 범위 차이는 의도된 것이나 판정 자체는 여전히 하한 없음이므로 △. (10-13: OK) |
| §2 공백 | setup_facts 하한 = 종가×거래량(공식 대금 아님, SB-70) | setup_facts.rs:134 turnover20 >= floor (turnover20 산식 미추적) · (84) `setup_facts.rs:53,60`(`FEATURE_VERSION 1.7.0`, 기준 `OFFICIAL_TRADED_VALUE_MEAN_20S_N5`) | **OK**(미빌드) | 하 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 종가×거래량이 아니라 공식 거래대금 n≥5 평균(SB-70). (10-13: ✗ '세부 미검증') |
| §2 공백 | 유니버스 밖 순위 종목의 '왜 밖인지'(SB-59) | runner.rs:7642-7663: 러너 유니버스 밖 순위 종목은 outside_universe 개수만. 게이트 제외는 code+detail 기록(universe_excluded) · (84) `composition/ranks.rs:168-176`: 종목별 원인 `BENCHMARK` · `OTHER_MARKET:<m>` · `LISTED_NOT_PLACED` · `NOT_IN_DEPLOYED_UNIVERSE:<as of>` · `NOT_IN_DAILY_FEED`(ba8a2588e) | **OK**(미빌드) | 중 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 개수만이 아니라 종목별 사유를 말함(SB-59). (10-13: △) |
| §2 목표 | 5거래일 안에 나올 수 있는가(참여율 1 %) | plan.rs:66 ADV 1 % 수량 상한 LIQUIDITY_DENY(rel) | **OK** | 중 | 유니버스 게이트가 아니라 사이징에서 |
| §2 (신규) | 아침 유니버스 stage → 확인 → promote (C1-4) | 소비 `stockctl deploy init --stage`(`stockctl.rs:873`)·`deploy promote`(`stockctl.rs:855`); 생산 `scripts/ops/bin/universe-stage.ps1`(stage → 리허설 확인 → **스택이 내려가 있을 때만** promote, `-NeedMB 6600`, 로그 `C:\stock\logs\universe-stage.log`) ← `kr-morning-chain.cmd:57`(단계 8; 메모리 부족 시 7 로 건너뜀 `:60`)·`us-universe-refresh.ps1:70-89` | △ 부분 | 상 | 97b1e6b4c, 미빌드 — 설치 항목(`universe-stage.ps1`·`.cmd`·체인 복사). 메모리 문턱 6600 MB 는 러너 부팅 피크(5600+1000, `ops-shadow-up.ps1` 규칙) 차용 — 리허설 자체 피크 미실측. 스택이 떠 있으면 stage 만 되고 promote 는 다음 정지·재기동 때라, 러너가 새 유니버스를 받는 시점이 매 아침 보장되진 않음. 실 가동 관측 없음. |

### §3 발굴

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §3-1 | 완료 D1 마다 러너가 자기 D1 레인(260~310봉)으로 setups::scan → STRUCTURE.SETUPS, 규칙 .7 | derive.rs:67-112, 563-565(rel) SETUPS_WARMUP=260 · SETUPS_WINDOW=310(stock-analysis scan_setups.rs:46,50); SETUP_RULE "scan-setups.2026-10-13.7"(stock-data screen/setups.rs:76) · (84) `derive.rs:788-790 SETUPS_WARMUP = scan_setups::LOOKBACK = setups::JUDGE_MIN_BARS(60, setups.rs:1363)` · `SETUPS_WINDOW = SCAN_WINDOW 310`(`scan_setups.rs:53-57`) (92307786e) | **OK**(미빌드) | 상 | 260봉 미만·창 절단은 아래 모순 행 **재대조 10-14(84 @bc020e2e5, 미빌드)** 판정 하한 260 → 60 봉(커널·사실·lake) — 명세 목표 문구 '260~310봉' 의 260 은 낡음(리드 46 C1-1, 정정 대상). 60 미만의 처리는 §4 READY/WATCH 행·아래 모순 행. 패키지 쪽 260 은 새 판으로(아래 패키지 세트 행). (10-13: OK, 260) |
| §3-1 | 33쌍 − A4(T2) − E2(T3) = 31쌍 | `stock-strategy/src/registry/policy.rs:70-99,500-575`(rel): 배포 규칙 쌍 12+2+7+2+4+1+1+2 = 31 | **OK** | 중 | 스캔은 33쌍 모두 게시(데스크·사실) |
| §3-1 | 후보 = READY ∧ E 의 0.5 ATR 안(추격 상한 안) ∧ 관측 전용 아님 | `stock-strategy/src/candidate_tags.rs:405-407`, `stock-data/src/screen/setups.rs:368-386`(rel) within_reach | **OK** | 중 | **명세 부정확**: 타이밍별. T1/T2/T3/T5 = E 아래 0.5 ATR ∧ E 위 추격 상한(돌파 3 %·눌림 1 %·스프링 1.5 %, setups.rs:300-331), T3 은 종가 ≥ X 추가, T4 = E−0.25 ATR ~ E+0.5 ATR, T6 = 제한 없음. OBSERVE_ONLY = 빈 목록 |
| §3-1 | 같은 종목 여러 쌍 = 쌍마다 후보, 한 종목 한 포지션 | scope D1_SETUP_<SETUP>_<Tn>(policy.rs:70-72); plan.rs 표 3행 INSTRUMENT_HELD/WORKING/TAKEN | **OK** | 중 | |
| §3-1 | 패키지 세트(S04 1.6.0 … S11 1.0.0) | deploy-20261006.ps1:226-228(rel), 각 strategy.toml · (84 @bc020e2e5) `deploy-20261006.ps1:226-228`: S04 **1.6.2** · S04R **1.1.1** · S03S **1.2.1** · S06 **1.2.0** · S07 **1.1.1** · S08 **1.1.1** · S09 **1.2.0** · S10 **1.1.1** · S11 1.0.0 — 각 `OHLCV.D1 warmup_bars = 60`(W1 12)(7003b1da8; 예 `S04_SWING_BREAKOUT/1.6.2/strategy.toml:62,70`) | **OK**(미빌드) | 중 | S07/S08 = V1 공장, CONFLUENCE·REGIME·BREADTH 미선언. S04 1.6.0 머리말 "리드 46 결정 ③ 국장 전용"은 결정 ③(M1·M5 레인은 KR 만)을 가리키는 것으로 보이나 패키지 범위로 읽힐 소지 **재대조 10-14(84 @bc020e2e5, 미빌드)** 배포 세트가 새 판으로 갱신됨(저장소). 설치된 세트는 아직 옛 판(전부 D1 `warmup_bars = 260`) — 새 판 활성화 = 설치 항목. 활성화 전까지 `scan.rs:2368 let warm = counted >= requirement.warmup_bars` 가 260봉 미만 레인을 능력 게이트에서 막음(아래 모순 행). |
| §3-2 | 수집기 매분 순위 → rank_snap → 러너 유니버스 게이트 → 후보 OBSERVING → HOT | discovery.rs:131-176(rel), runner.rs:7636-7690, hot_set.rs(ENTRY_NEAR_CANDIDATE) · (84) 순위 읽기 = 기본 보드 + 가격대 쪽(`ranks.rs:41,130`); 감시 목록 `hot_set.rs:111-190` | △ 부분 | 상 | 게이트 **전에** 러너 유니버스(배포 종목 목록, runner.rs:2460-2481) 밖 종목은 버려짐. 보드별 30위 밖은 안 보임. 종목·세션당 후보 1개. 실 deploy [collector] ranks 미확인 **재대조 10-14(84 @bc020e2e5, 미빌드)** '보드별 30위 밖은 안 보임' 은 낡음(가격대 쪽 추가). 러너 유니버스 밖 이름이 게이트 전에 버려지는 점·종목·세션당 후보 1개는 그대로. 실 deploy `[collector] ranks` 는 운영 미확인. |
| §3-2 | 승격 = 하한 통과 하나(결정 h), 등락률·RVOL·섹터는 기록·점수 | discovery.rs:144-150 "Nothing else filters" | **OK** | 중 | |
| §3-2 | MOM 측정 경고 → 촉매 0.25 로 점수에서 거름 | score.rs:897-910 MOM catalyst 250,000 · (84 @bc020e2e5) 점수표 5곳에 `row("catalyst", CATALYST_TODAY, 250_000, 0.0, 1.0)`(`stock-strategy/src/playbook/score.rs:295,1030-1126`) ← `runner.rs:8567 disclosure::catalyst` → `score_geometry.rs:244-261 catalyst_today`: 당일 공시 있으면 양성 1/아니면 0, 공시 0건 + 당일 목록을 끝까지 읽었다는 영수증(KR `dart_list_receipts.v1`, US 종목의 SEC fetch 영수증; `disclosure.rs:52-60,668-700 day_covered`)이면 0, 둘 다 없으면 MISSING `DISCLOSURE_DAY_UNREAD`(0 아님); 영수증 생산 `poll_adverse_disclosures.py:33,268` | △ 부분 | 중 | **US 비대칭**: KR 은 당일 공시 없으면 촉매 0 → 0.25 감점, US 는 US_8K_NOT_WIRED 로 분모에서 빠짐 → 같은 조건이면 US 점수가 높게 나옴. 결정 대기(§19-3) **재대조 10-14(84 @bc020e2e5, 미빌드)** 10-13 의 'KR 0.25 감점 / US `US_8K_NOT_WIRED` 로 분모 이탈' 비대칭은 해소(535f0f63e) — `POLL_HOT_SET_ONLY`·`US_8K_NOT_WIRED` 없어짐, 두 시장 같은 규칙. 단 필터는 '그날 목록 영수증이 있는 날' 에만 0 으로 작동하고, 영수증 없는 날은 MISSING 이라 점수 합성에서 빠짐 — 그 합성 규칙(분모 재정규화·커버리지 하한)은 329724895 에서 읽은 내용이고 bc020e2e5 에서 재독하지 않음: 8f 대조 필요. 영수증 생산 주기·실제 덮는 비율 미실측. §19-3 결정 대기 문구는 비대칭이 풀려 낡음. |
| §3-3 | 데스크 종목 검색 = 같은 커널 → of_pair → V2 공장 → DESK_PATTERN, 러너 후보 우선 | `stock-host/src/surface_http/desk_pattern.rs:1-40,63,172`(rel) · (84) `desk_pattern.rs:14,211`: 레벨 = 러너 자신의 `STRUCTURE.CONFLUENCE` 띠(`RUNNER_CONFLUENCE`, SB-55) | △ 부분 | 중 | 레벨 = LevelInput::Absent(LEVEL_FACT_MISSING:CONFLUENCE_NOT_IN_RUNNER_FACTS) → X·H 가 러너(띠 규칙)와 다를 수 있음; 판정은 데스크 하한(facts_floor) 적용 → **'봇이 보는 그대로' 아님** **재대조 10-14(84 @bc020e2e5, 미빌드)** 위 'LevelInput::Absent / LEVEL_FACT_MISSING' 은 낡음 — 레벨은 러너 띠. 남은 차이: 데스크는 `facts_floor` 적용·러너 판정은 하한 없음(§2 하한 행, 리드 결정) → 여전히 '봇이 보는 그대로' 는 아님. △ 유지. |
| §3-3 | 맞는 쌍 없음 = NO_SETUP_MATCH + 가장 가까운 셋업·빠진 조건(SB-69) | desk_pattern.rs:34,230(rel): NO_SETUP_MATCH + 판정 수만 · (84) `desk_pattern.rs:35-38,137-138 nearest_setup`: 맞는 쌍이 없을 때 진입선에 가장 가까운 놓친 셋업(ATR 거리 + 놓친 조건) 또는 `NO_STRUCTURE` | **OK**(미빌드) | 하 | **재대조 10-14(84 @bc020e2e5, 미빌드)** SB-69 코드 완료. (10-13: △ '판정 수만') |
| §3-4 | 장중 M15 완료봉 '돌파 임박' 재판정 | 없음(D1 마다 1회) · (84) `STRUCTURE.SETUPS_M15`(T2·T4 쌍을 당일 완료 M15 봉으로 판정, `derive.rs:25`); 바인딩 조건 = 운영 파일이 `[capabilities."STRUCTURE.SETUPS_M15"]` 를 말할 때만(`deploy.rs:877-880,3218-3227`, `package-set.ps1:106-115,362`) — 아니면 경고만 내고 장중 셋업 없음; `operator.example.toml` 에는 항목 없음 | △ 부분 | 상 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 명세 일치 '없음' 은 낡음 — T2·T4 한정 구현(T1/T3/T5/T6 은 설계상 D1 전용). 실 deploy.toml 의 SETUPS_M15 선언 여부: 운영 미확인(없으면 장중 재판정 꺼짐). (10-13: ✗) |
| §3-4 | HOT 근접 순 우선순위 필요 | `composition/hot_set.rs` 머리말 "Precedence inside a rank"(rel): priority + distance_bp → urgency; 소켓 배분·테이프 순서(collector.rs:2283-2299)·VI 순서(vi.rs:81,509-535) 모두 사용 · (84) `hot_set.rs:360-380`: 거리 = `entry.price_timeframe()`(STR-32 WP2, 없으면 trigger_tf) 완료봉 기준 — KR·US 같은 규칙(SB-47); 감시 목록 `SETUP_WATCH`(`SETUP_WATCH_K=40`/시장, `:111-190`)가 관찰 이름을 거리 순으로 담음; 배포 패키지가 `price_tf = "M1"` 선언(S04 1.6.2 toml:201 · S03S 1.2.1 toml:182) | **OK**(미빌드) | 중 | **명세 정정**(§3-4·§9-4 "필요/확인 필요"): 정렬 자체는 구현됨. 다만 distance_bp 는 패키지 `entry.trigger_tf` 의 최신 완료봉 기준 = KR 셋업 패키지 전부 **M15**(price_tf M1 아님) → 근접 순위가 15분마다만 갱신. OBSERVING 은 거리 없음 → 뒤로 **재대조 10-14(84 @bc020e2e5, 미빌드)** 위 'distance_bp 는 trigger_tf=M15 → 15분마다만 갱신 · OBSERVING 은 거리 없음' 은 낡음 — 가격 TF(M1) 완료봉 기준. (10-13: △) |
| §3-4 | HOT 수용량(테이프 ≈ 400/분, 후보 1,691) | §1 '판단 지연 0' 행 + VI 행 · (84) 머리·꼬리 순서 `tape.rs:996-1040`, VI 머리·꼬리 `vi.rs:91-93`, 기본 2키(`deploy.rs:302`) | △ 부분 | 상 | 용량 확대(둘째 키 테이프 분담 등)·M1 폴 대상 제한 규칙 없음 **재대조 10-14(84 @bc020e2e5, 미빌드)** '용량 확대 규칙 없음' 은 낡음 — 코드 있음. 실측은 없음: 둘째 시세 키 실존(운영 미확인)·주기당 호출 수·`arrival` 지연 미측정, 키당 8 콜/s 총량은 그대로. (10-13: ✗) |
| §3-4 (신규) | HOT 감시 목록(SETUP_WATCH·RANK_SURGE)이 §2 게이트를 통과 | wk/02-final 685f64d56 · 74480ecd9(**bc020e2e5 에 미병합**): `runner.rs:7306 judge_watch`, `:13050 watch_gate_pass`, `:13092 keep_admitted`, `TickReport.watch_excluded`(`:1610`), 코드 `WATCH_UNIVERSE_EXCLUDED`(`:13034`, 사유는 틱당 한 번만 보고); 감시 목록 정의는 bc020e2e5 의 `hot_set.rs:111-190`(`SETUP_WATCH_K=40`/시장) | **OK**(브랜치·미빌드) | 중 | 리드 결정 2026-10-14: 러너 셋업 판정엔 별도 하한 없음, 감시 목록이 §2 게이트와 같은 기준으로 걸러짐. 685f64d56 은 통과·제외 판정을 자유 함수로 빼고 단위 시험을 붙인 커밋; 통합 시험·실가동 없음. 병합 전까지 bc020e2e5 의 감시 목록은 게이트 없이 틱 슬롯을 받음. |
| §3 목표 | 급등 소형주·신규 상장 놓치지 않기 ↔ 셋업 판정 조건 | derive.rs:34-37,67-95(rel): 260봉 쌓이기 전 STRUCTURE.SETUPS 미게시, 310봉 창 안 가격 절단(factor 없는 행위·KR 가격제한 밖 종가)·20일 넘는 달력 공백 = PRICE_BREAK_OR_GAP_IN_WINDOW 미판정 · (84) 판정 하한 60봉(`derive.rs:788`) · 패키지 새 판 `OHLCV.D1 warmup_bars = 60`(7003b1da8, `S04_SWING_BREAKOUT/1.6.2/strategy.toml:62`); 종목별 원인 `BARS_SHORT_FOR_SETUP:<n>/<need>`(`derive.rs:98`) | ⚠ 모순 | 상 | §2 는 n≥5 신규 상장을 받는데 31쌍 발굴은 상장 ~1년 뒤부터, 감자·유증·장기 정지 종목은 창 지날 때까지 제외 — PB-MOM 만 잡을 수 있음. 명세 어디에도 없음 **재대조 10-14(84 @bc020e2e5, 미빌드)** 모순의 원인이던 패키지 260 은 새 판에서 60(D1)/12(W1) 로 내려옴(저장소) — 새 판 활성화 = 설치 항목이므로 설치 전까지 ⚠ 유지; 설치되면 60봉 미만만 미판정(`BARS_SHORT_FOR_SETUP`)이라 △ 또는 OK 로 내림. 감자·유증·장기 정지의 가격 절단·20일 공백 미판정은 그대로. |

### §4 셋업·패턴 판정

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §4 | 셋업 = 기하, t−1 까지 구조, t 는 발화·근접·무효 | stock-data screen/setups.rs 머리말 규칙 .4(rel) "a base … ends on the bar before the judged one" | **OK** | 중 | |
| §4 | READY / WATCH / 판정 불가(MISSING 품질 행 — 0 아님) | setups.rs:158-170 Bucket; derive.rs:411-422 setups_judged=false + setups_unjudged(PRICE_BREAK_OR_GAP_IN_WINDOW · REGULAR_VOLUME_UNKNOWN) · (84) `derive.rs:73-111`: 미판정 사유가 종목별로 게시됨 — `PRICE_BREAK_UNADJUSTED:<n>/<need>` · `SESSION_GAP_OVER_20D:<n>/<need>` · `BARS_SHORT_FOR_SETUP:<n>/<need>`(`:98`) · `REGULAR_VOLUME_UNKNOWN`; '모든 레인이 첫 봉부터 원인 행을 가짐'(`:99-100`, 리드 46 #2-5) | **OK**(미빌드) | 중 | **재대조 10-14(84 @bc020e2e5, 미빌드)** 위 '워밍업 미달(<260봉)은 사실 자체가 없음 · 종목별 원인 행 없음' 은 낡음. (10-13: △) |
| §4 | A3 bases_v2(.6) + .7 판정 봉 저가 ≤ H 면 셋업 아님 | setups.rs:71-76, 2513-2568(rel) | **OK** | 중 | |
| §4 | 같은 커널을 러너·lake 거울·데스크가 씀 | 러너 derive.rs setups::scan, lake stock-analysis setup-facts, 데스크 scan_with_geometry(chart/setups.rs, desk_pattern.rs) | △ 부분 | 중 | 커널은 같지만 입력이 다름: lake·데스크는 하한(facts_floor) 적용, 러너는 없음; 데스크는 CONFLUENCE 없음 **재대조 10-14(84 @bc020e2e5, 미빌드)** 데스크가 러너 CONFLUENCE 를 쓰게 됨(§3-3 행) — 위 '데스크는 CONFLUENCE 없음' 은 낡음. 하한 차이는 그대로(§2 하한 행·리드 결정). △ 유지. |
| §4 공백 | STRUCTURE.TIERS(M15·H1·D1/W1 정렬) — af 생산자 완료, 점수 소비 다음 판 | 커널 tiers.rs:49 TIERS_RULE, derive_tiers.rs:64 daily_tiers, derive.rs:2537,2677-2693(D1), 3482-3519(M15·H1 완료봉마다); 소비 runner.rs:8490-8555 → score.rs:62-72,315-319; 선언 S04 1.6.1 toml:137 외 | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 점수 한정(진입 차단·보유 관리 소비자 없음, PB-REV·PB-MOM 의도적 제외) · (10-13: **명세 표현 오류**: "af 생산자 완료"는 오늘 세트 밖·미컴파일 브랜치) |

#### §1–§4 남은 구현 (84, 2026-10-14)

| 순위 | # | 행 § | 내용 | 파일/함수 | 크기 | 선행 | 결정 필요 |
|---|---|---|---|---|---|---|---|
| 상 | S14-1 | §3-1 패키지 세트 · §3 목표 · §3-1 스캔 | 새 패키지 판(D1 `warmup_bars = 60`)과 아침 stage 스크립트 설치·활성화. 설치 전엔 260봉 미만 신규 상장·급등 소형주가 능력 게이트에서 막힘 | `scripts/ops/deploy/deploy-20261006.ps1:226-228`, `universe-stage.ps1`·`.cmd`·`kr-morning-chain.cmd`·`us-universe-refresh.ps1` 의 `C:\stock\bin` 복사 | S | 게이트·설치 창(설치 중 HEAD 고정) | 아니오 |
| 상 | S14-2 | §1-1 KR M1 · §1 판단 지연 0 · §3-4 HOT 수용량 | 둘째 시세 키 실존·실 deploy.toml 의 `OHLCV.M1` 표·`tape_keys` 확인 후 가동 첫 장에서 `TapeView.arrival`·`arrival_ws_held` 실측(클래스별 지연). 둘째 키 없으면 단일 키 8 콜/s 용량 한계가 그대로 | `deploy.rs:300-312,2411`, `tape.rs:1039,1183`, 수집기 헬스 `snapshot.tape_keys` | S(확인)·M(용량 조정 필요 시) | 운영 파일 확인(값은 안 읽음) | 둘째 키 없을 때 용량 대안(대상 제한 규칙) |
| 상 | S14-3 | §2 셋업 판정 범위 하한 · §3-4 감시 목록 | wk/02-final 685f64d56·74480ecd9(감시 목록 §2 게이트) 병합·빌드. 병합 전 bc020e2e5 의 감시 목록은 게이트 없이 슬롯을 받음 | `runner.rs:7306 judge_watch`, `:13050 watch_gate_pass`, `:13092 keep_admitted` | S(병합) | 통합 창(33) | 아니오(리드 결정 2026-10-14) |
| 상 | S14-4 | §3-4 장중 M15 재판정 | 실 deploy.toml 에 `[capabilities."STRUCTURE.SETUPS_M15"]` 선언 + `operator.example.toml` 에 항목 추가. 없으면 장중 셋업이 경고만 내고 꺼짐 | `rust/stock-host/deploy/operator.example.toml`, `deploy.rs:3218-3227` | S | 운영 파일 확인 | 아니오 |
| 상 | S14-5 | §1-1 KR 수급(신용) | `--credit-daily` 일일 예약 작업(스크립트 + 작업 정의) 추가. 호출량 먼저 측정, 키 실행이 필요해 리드 몫 | `stock-stream --credit-daily`, 새 `scripts/ops/bin/credit-daily.cmd`(미작성) | S–M | 키 실행(1회성 예약), 호출량·`FHPST04760000` 단위 배수 측정 | 아니오 |
| 중 | S14-6 | §3-2 MOM 촉매 | 영수증 생산 주기·실제 덮는 비율 실측; MISSING 의 점수 합성 규칙(분모 재정규화·커버리지 하한)을 bc020e2e5 에서 8f 와 대조 — 영수증 없는 날의 MOM 점수가 어떻게 나오는지 | `score_geometry.rs:244-261`, `playbook/score.rs`, `disclosure.rs:668-700`, `poll_adverse_disclosures.py:268` | S | 8f 대조 | 아니오 |
| 중 | S14-7 | §1-1 US 공시 | SEC fetch 영수증이 A11 창을 덮는 비율·폴 지연 실측(못 덮으면 US 신규 위험이 `DATA_NOT_READY`); 8-K 항목 → KR 분류 대응(`SEC_8K_ITEMS`) 검증 | `disclosure.rs:163 us_feed`, `stock_strategy::disclosure` | S–M | Shadow 가동 후 기록 | 아니오 |
| 중 | S14-8 | §1-1 US M1 · 호가 | 미장 테이프 호출 용량(8 콜/s/키)·미장 WS 호가 래더 채움·US 호가 깊이 확인 — 실측 없음 | `deploy.rs:310`, `quotes.rs:132`, `collector.rs` | S–M | 가동 후 측정 | 미장 WS 사다리 부족 시 대안 |
| 중 | S14-9 | §2 아침 stage | `universe-stage.ps1` 메모리 문턱(`-NeedMB 6600`)은 러너 부팅 피크 차용 — 리허설 자체 피크 실측. 08:40 재시도 예약 작업 등록 확인(운영) | `universe-stage.ps1:21,39,70`, `kr-morning-chain.cmd:4-6` | S | 운영 확인 | 아니오 |
| 중 | S14-10 | §1-1 정규장 거래량 | US 의 정규장 거래량 생산자 없음(US 레인 `volume_basis=DAILY`, 애프터 포함) — KR/US 같은 깊이 원칙으로 메울지 | `derive.rs` 머리말 `volume_basis`, `scripts.ops.kr_regular_session_values`(KR 전용) | M | 미장 정규장 구간 원천 확인 | 예 — 미장 애프터 포함 거래량 유지 vs 정규장 대체 |
| 중 | S14-11 | §1-1 애프터마켓 분봉 | 공급사 백필 `bars_ext` 를 판단 경로가 읽을지(현재 데스크 차트만) · 비보유 종목 NXT 분봉 수집 여부 결정 | `extended_tape.rs`, `tape.rs:87-96` | S–M | — | 예 — 비보유 종목까지 확장 세션 분봉을 모을 가치 |
| 하 | S14-12 | §1 낡은 주석·명세 문구 | `collector.rs` 머리말 'Two keys (SB-42)' 절('The REST tape stays on the first key'), `kr_flow.rs:72-77`, S04 1.6.0·S03S 패키지 머리말의 `US_PRICE_LANE_IS_TRIGGER_TF` 언급, 명세 §1 '호가 10단계 저장 아님'·§2 ETF 규칙 문구 정정 | `stock-stream/src/collector.rs`, `kr_flow.rs`, `plan/impl/TRADING-PIPELINE.md` §1·§2 | S | — | 아니오 |
| 하 | S14-13 | §1-2 NO_TRADE | 무거래 분의 행 부재(원인이 조건 문구에만) · 시가 단일가 거래량 09:00 귀속 규칙(SB-43b/c) — 8f 몫과 겹침 | `tape.rs`, `fetch.rs:315-335` | M | — | 아니오 |

(운영 미확인으로 남긴 것: 실 deploy.toml 의 SETUPS_M15·ranks·tape_keys·둘째 시세 키, 08:40 예약 등록, 신용잔고 예약·호출량, 미장 WS 래더, stage 메모리 피크. 코드 확인 불가가 아니라 운영 파일·예약 작업을 읽지 않았다.)

### §5 레벨·존

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §5-1 | E1/E6 ATR 지그재그 피벗 존(터치·반응·FLIPPED), W1·D1·H1·M15(HOT) | `stock-data/src/structure/level_engine.rs` 머리말 표(rel); derive.rs:123-134 D1 + H1/M15 완료봉마다 재접기 | **OK** | 상 | M15 레인 = HOT 종목만 → 비HOT 종목의 띠에는 M15 근거 없음 |
| §5-1 | E2 매물대 POC·VAH·VAL·HVN·LVN, 60세션, bar_source M1/M5 | derive.rs:189-205: 60세션(622), `vp_bar_source` M1/M5/M1+M5(595-597), `vp_evidence_cause`(670-672), `vp_off_basis`; M5 기원 ±½ M5 띠(613-619, SB-61) | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 최근 큰 스윙 이후 창·셋업 베이스 창은 아직 없음(derive.rs:200-201). **KR/US 비대칭**: KR 만 M5 혼합 · (10-13: 생산 예약 없음(§1 매물대 행). M5 기원 POC·VA 를 선으로 읽음 [U](af VP_M5_LINE, SB-61 미적용) — 명세 밖) |
| §5-1 | E3 앵커 VWAP(스윙·갭일·공시일) | derive.rs:2731-2770(anchored_vwap_evidence 2757), conf_sources `AVWAP`(4477,4484), 앵커 = D1/W1 스윙·갭일·돌파일·공시일(202-212, set_event_anchors 1540); 합 `SESSION_SUMS/D1_PROXY/MIXED`(646-650) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 프로필 없는 종목은 D1 대용. **KR/US 비대칭**: 공시일 앵커 US 8-K 사용 여부 미확인(derive.rs:1556) · (10-13: 명세 일치(다음)) |
| §5-1 | E4 전일·전주·전월 고저종, 갭 가장자리, 52주·역대 고가 | level_engine period_evidence(rel) | **OK** | 중 | |
| §5-1 | E5 EMA10·21, SMA50·150·200, W1 SMA10·30 | level_engine ma_evidence(rel), 기울기 포함 | **OK** | 중 | |
| §5-1 | 장중 레벨: 세션 VWAP·σ, 발달 매물대, 시초 범위, M15 BOS/CHoCH | derive.rs:205-216: 세션 VWAP ±1·2σ, 발달 프로필 POC/VAH/VAL, 5/15/30분 시초 범위, M15 스윙 돌파, US 프리마켓 고·저; 족 `INTRADAY`(4478-4481), `intra_resolution`(216-217) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** `intraday_only` 띠(진입 존 아님, 631-634), CHoCH 별도 증거 없음. **KR/US 비대칭**: 프리마켓 고·저 US 만, KR 프리장(08:30–09:00·NXT) 안 읽음 · (10-13: 세션 VWAP·σ 는 점수(vwap_position_sigma)·MOM 발굴(ORB·VWAP)에만 있음) |
| §5-2 | 묶기 폭 = TF 별 min(0.5×TF ATR, 1.0×D1-ATR), ≥3틱(PER_TF) | level_engine.rs:301-312 `PER_TF{k:0.5, cap_d1_atr_mult:1.0, min_ticks:3}`, derive.rs:3032 `build_bands(..., BandWidth::PER_TF)` | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · **D 골든 검토 10-14(8f, a912638df): 일봉 기준 SINGLE = PER_TF(5종목 띠 하나까지 동일), 시간봉 기준 PER_TF 가 근처 H1 띠를 0.1~0.7 D1-ATR 폭으로 분리(TSLA 품은 띠 3.6 → 0.47, 다음 저항 0.77 → 0.15) → PER_TF 유지 OK** · **띠 겹침·중첩 수정 f5128e8a4(wk/5a-report, 미빌드): 열린 띠에 닿는 상자는 합류(띠가 덮음), 틈 너머는 첫 구성원 허용폭 그대로 — 띠 서로소, 품은 띠 안 저항 없음(실차트 5종목×2모드 단언); level_engine_real_golden 재생성 필요** · (10-13: af 들어가면 완료) |
| §5-2 | 강도 = Σ 근거×TF(W1 4·D1 3·H1 2·M15 1)×터치×반응×최근성 [U] | level_engine.rs:196-260(rel) | **OK** | 중 | 표시·정렬 전용(거래 점수 아님). M3 0.5 가중 추가(명세 밖) |
| §5-2 | 상태 Untested/Tested(n)/Flipped/Broken | level_engine 머리말 State(rel) | **OK** | 중 | 존 없는 띠(MA·매물대만) = Untested |
| §5-2 | 존마다 버팀 점수(hold) 대 압력, "지금은 쪽마다 하나" | level_engine.rs:1171 `HOLD_RULE=zone-hold.v0`, 1241 side_pressure, 1269 hold_score; 발행 derive.rs:717,719 `hold_pressure_down/up`, `sup<k>_hold`/`res<k>_hold`(4320); `in` 띠는 러너 계산(runner.rs:2211-2228) | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 압력이 쪽마다 하나(띠별 아님 — 아래 SB-57 행); 시장·섹터 방향 미포함(derive.rs:728-729) · (10-13: **명세 오류**: '지금' 상태가 아님(오늘 세트 밖·미컴파일). T4 진입 보류 setup_entry::hold_pressure(rel)는 다른 것(봉 패턴 보류)) |
| §5-2 | 띠별 압력(SB-57) | side_pressure 는 쪽당 하나(level_engine.rs:1241), plan.rs:3992-3993 "one side's pressure is shared" | ✗ 공백 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · (10-13: 명세 일치) |
| §5-2 | 공장이 읽는 사실 sup/res lo·hi·strength·evidence_n·state·tfs·hold | V2 공장 v2.rs:110-126 `sup<k>_lo/hi/strength/evidence_n/state/tfs` 만(hold 없음); hold 는 점수 `zone_hold_at_e`(score.rs:315-319)·사다리 다리 기록 `leg<n>_hold`(plan.rs:4014-4020)만 | ⚠ 모순 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세가 '공장이 hold 를 읽는다'면 코드와 다름 — v2.rs pick_legs·band rule 에 hold 추가 또는 명세 정정 · (10-13: hold 없음) |
| §5 목표 | 손절·사다리·불타기 위치가 같은 존에서 | 손절·사다리 = V2 공장 CONFLUENCE 띠(v2.rs:15, 1041-1052); 불타기·트레일 = manage.rs 존 머신 저항 띠(5246-5262,5297-5305,5424, SB-74 B) | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 불타기가 존 기준으로 완전히 옮겨졌는지(V4 HL·스윙 고점과의 관계) 미확인 · (10-13: 불타기·트레일은 존 기준 아님(§12 공백과 연결)) |
| §5 목표 | N봉 창이 아닌 근거 있는 구간 | S04 1.6.1 toml:1·89 STRUCTURE.ZONES required → optional, 배포 세트(deploy-20261006.ps1:226) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 1.6.0 이하 lot 은 필수 그대로; S03S/S06 ZONES 선언 미확인 · (10-13: ZONES 결손 = 필수 결손 → HOLD_NEW_ENTRY) |

### §6 맥락

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §6 | REGIME.COMPOSITE → regime_bucket UPTREND/RANGE/DOWNTREND/HIGH_VOL(HIGH_VOL = 변동성) | `composition/derive_regime.rs` 머리말(rel), score_inputs.rs:371-404 (elevated/panic → HIGH_VOL, 아니면 bull/sideways/bear) | **OK** | 중 | |
| §6 | 점수표 세트 선택(곱수 아님) | score.rs:36-48, 1024-1121(rel) 5×(1+4) | **OK** | 중 | |
| §6 | KR 기준 = KOSPI | benchmarks.v1.json KR KOSPI(rel) | **OK** | 중 | |
| §6 | KOSDAQ 종목은 KOSDAQ(SB-56) | RS: `runner.rs:8131-8170` rs_index, `derive.rs:1823-1836`, `deploy.rs:2034-2073,3245-3262`(benchmarks.v1.json board_benchmarks :23-39), 일봉 `ingest_daily.py:605-625`. 국면·폭: `derive_regime.rs:1-20` KOSPI 하나 | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 국면 세트를 보드 지수로 할지 결정 필요(명세 155행). 낡은 주석 `plan.rs:943`·`score_geometry.rs:34` · (10-13: 국면·폭·RS 모두 KOSPI 기준) |
| §6 | US = 섹터별 QQQ/SPY | 국면 = SPY, 사이징 축 = regime_basis(`regime_basis.v1.json` markets.US.sectors, `regime_basis.rs:14-19`, `plan.rs:205-220,1225-1262`) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 정정됨(155행) · (10-13: **명세 오류**(또는 공백으로 고쳐 적기)) |
| §6 | BREADTH.INTERNALS 폭 행, 국면 세트 안에서는 국면 칸 0 | score.rs:42-46 regime_index_vs_sma200_pct 어느 표에도 없음, breadth 행 유지(rel) | **OK** | 중 | |
| §6 | 섹터 열기: 섹터 RS(20세션)·당일 섹터 수익·강세 종목 수·대장 순위, 모든 플레이북 0.15–0.20 | 원천 `score_inputs.rs:26-49,101-109` + 지수 `runner.rs:7919-7945`; sector_heat 행 75개, 그룹 가중 0.150(`score.rs:910-912`)~0.228(`:421-423`) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 0.20 넘는 표 있음 — 명세 범위 정정 또는 재배분. KR 은 KRIDX 일봉 예약이 없으면 RS 2행이 원인 코드로 빔 · (10-13: 표에 따라 0.197~0.228(예 BRK_HIGH_VOL 0.228) — '0.15–0.20' 약간 초과. 당일 섹터 수익 = 구성원 순위·HOT M1(업종지수 아님). KR 섹터 = KIS 업종 축, US = NASDAQ screener) |
| §6 | 공시 block 5종(감사거절·횡령·상폐·부도·거래정지) = 즉시 청산 + 신규 금지 | `stock-strategy/src/disclosure.rs:109-113,191-197`(rel); 청산 ExitMemo::exit_trigger, 진입 plan.rs 표 3행 DISCLOSURE_BLOCK | **OK** | 상 | 진입 차단은 **90일 창·점수 ≤ −70**(관리종목지정·감사의견 한정도 포함) — 명세 밖. KR 만(US NotApplicable) |
| §6 | warn(감자·유증) = 불타기 동결 | disclosure.rs:199-202 FREEZE_CATEGORIES(rel), composition/disclosure.rs:5-7 | **OK** | 중 | |
| §6 | 촉매(당일 공시) = MOM 점수 | KR `runner.rs:8507-8535` → `composition/disclosure.rs:561-`; US = `US_8K_NOT_WIRED`(`runner.rs:8523-8526`, `score_geometry.rs:244-252`) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** US catalyst() 분기 + `runner.rs:8507` sec 전달 · (10-13: US 미연결 + §3-2 비대칭) |
| §6 | no_news_window = PULL·REV 점수(US 는 8-K 영수증 뒤) | `runner.rs:7647-7700`(US sec_filings·sec_receipts); `disclosure.rs:415-445,493-560` us_news_window, `:382-412` material_8k; 영수증 `poll_adverse_disclosures.py` | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 영수증 없으면 `US_8K_COVERAGE_UNSTATED` · (10-13: KR 완료, US 공백(SB-54)) |
| §6 | 뉴스: 가중 작게, 보유 관리에서만(미결 f) | 판단 경로 입력 0; 데스크 표시 `surface_http/analysis/chart/news_late.rs:1-39`, `analysis.rs:419` | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 결정 ②(진입 X, v1 데스크 표시만) 기준 — 명세 159행 정정 · (10-13: 정민님 결정 대기) |
| §6 공백 | 결정 d: 하락장이면 다음 지지선(시나리오 나무) | `discovery.rs:1192-1209` → `revise_to_support :1678-1765`(X 종가 이탈 → next_support_v2, `SCENARIO_NEXT_SUPPORT`); `stock-domain/src/scenario.rs:113-136` | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 국면 조건 없음(X 이탈이면 개정) — 명세 160행·§18-1 #2 문구 통일 · (10-13: 명세 일치) |

---

### 판정 집계

| 절 | 완료 | 부분 | 공백 | 모순 | 계 |
|---|---|---|---|---|---|
| §1 | 8 | 11 | 6 | 1 | 26 |
| §2 | 10 | 4 | 1 | 0 | 15 |
| §3 | 6 | 5 | 2 | 1 | 14 |
| §4 | 2 | 2 | 1 | 0 | 5 |
| §5 | 5 | 5 | 4 | 0 | 14 |
| §6 | 7 | 2 | 3 | 1 | 13 |
| **계** | **38** | **29** | **17** | **3** | **87** |

### 명세 오류·정정 제안 (코드 사실 기준)

1. (정정 아님) §1-2 키 역할은 코드와 일치 — 순위는 둘째 키(collector.rs:1416). 수집기 모듈 주석만 낡음.
2. §1-1 US D1 — 07:00 러너 유니버스 수집(애프터 도중) · 07:15 아틀라스 · 08:00 재시도 · 20:20 확정.
3. §1-1 섹터 ETF US — 일 1회(07:30) 참조 자료이며 판단 경로(섹터 열기·국면)는 ETF 를 쓰지 않는다.
4. §6 US 국면 — SPY 단일. '섹터별 QQQ/SPY'는 기록용 regime_basis 표.
5. §1-1 호가 — lake 저장은 최우선 + 상위 5단 잔량 합(quotes.v2). 10단계는 데스크 live 뿐. 호가는 진입 필수 입력(30 s, 없으면 DATA_NOT_READY)이라는 소비 사실을 적어야 함.
6. §1-2 WS_SLOT_FULL — 그런 코드 없음(NOT_WS_SUBSCRIBED 에 합쳐짐). 실제 코드 목록으로 교체.
7. §1-1 애프터 분봉 — 장중 수집 데이터셋은 bars_rest_ext, bars_ext 는 저녁 백필.
8. §3-1 후보 근접 '0.5 ATR' — 타이밍별 규칙(E 위 추격 상한 3/1/1.5 %, T4 −0.25 ATR, T6 무제한)으로.
9. §3-4·§9-4 '근접 순 HOT 우선순위 필요/확인 필요' — 정렬은 이미 구현(distance_bp → urgency). 남은 공백은 (a) 거리가 M15 완료봉 기준이라 15분마다 갱신, (b) **용량**(테이프 첫 키 8콜/s·live 레인 전부 매 주기, VI 4콜/s).
10. §4 'TIERS af 생산자 완료' · §5-2 '지금은 쪽마다 하나' — wk/af-tiers 미컴파일, rel·오늘 세트에 없음.
11. §1-2 vs §1-3 지수 확정값 — 하나는 규칙, 하나는 공백. 판단 경로는 S+1 08:15 재수집으로 사실상 확정값.
12. §2 신규 상장 n≥5 — 셋업 발굴의 260봉 워밍업·310봉 창 절단 제약을 함께 적어야 함(§3 모순 행).
13. §3-2 '순위에 오른 종목을 유니버스 게이트' — 게이트 전에 러너 유니버스(배포 종목 목록) 밖 종목은 버려짐.
14. §1-1 매물대 '일 1회 빌드' — 그런 예약 생산자 없음(1회성 스크립트).
- (패키지 문서, 명세 아님) S04 1.6.0 머리말 '국장 전용'은 패키지 범위로 읽힐 소지(결정 ③ = KR M1·M5 레인); SESSION.ACTIVITY 주석 "T2 는 RVOL 없이는 발화 안 함"은 1.6.0 guard(setup_fire 단독)와 어긋난 낡은 주석 — 배포 9개 패키지 guard 어디에도 RVOL AND 없음(결정 h 준수).

### 명세에 없는데 코드가 하는 것 (판단에 영향)

- **셋업 판정 제외 조건**: 260봉 워밍업 전엔 STRUCTURE.SETUPS 자체가 없음, 310봉 창에 가격 절단(factor 없는 기업행위·KR 가격제한 밖 종가)이나 20일 넘는 달력 공백이 있으면 미판정(derive.rs:34-37,84-95).
- **진입 필수 입력 거절**(plan.rs:52-64): 호가 30 s 초과·없음, 시장 이벤트 15분 이상, VI 행 30 s 초과, kr_status 관측 없음(A16), A11 공시 창 미확인 → 모두 DATA_NOT_READY. 첫 트리거 틱이 거절되면 PENDING_ENTRY 로 올라 다음 분 재트리거 — 수집 용량이 곧 진입 지연(≈1분)을 정함.
- **A11 진입 차단 90일 창**(점수 ≤ −70: 감사의견 거절·부적정·한정, 횡령·배임, 상장폐지·관리종목지정, 부도·회생, 거래정지) — 명세 §6 은 '즉시 청산 + 신규 금지'만.
- 옛 v1 돌파 검출기(52주·rectangle)가 매 D1 계속 돌아 key_levels·ZONES 입력이 됨(derive.rs:51-66,113-122). ZONES 는 S04 1.6.0 등에서 **필수** capability.
- 일봉 파생 중 셋업만 정규장 거래량, avg_volume_20·돌파 거래량비·ZONES 는 애프터 포함 공식 거래량(derive.rs:110-112).
- HIDDEN_GEM.GRADE(ACC 퇴역 10-06)가 여전히 파생되고 S04 1.6.0 이 optional 선언; SECTOR_RS.MAP 은 선언되나 바인딩 없음(package-set.ps1:106).
- PB-MOM: 종목·세션당 후보 1개, KR 보드별 30위(거래량·등락률)만, 체결강도 목록 미사용, 개장부터 M1 없으면 대기(MOM_M1_NOT_FROM_OPEN), M3 버킷 15개 미만이면 D1 ATR 쿠션(넓어져 8 % 상한에 걸리기 쉬움) — discovery.rs:144-176.
- MOM 촉매 행의 KR/US 비대칭(KR = 0점, US = 분모 제외).
- KR 유니버스에 리츠·인프라펀드·투자회사·외국주·KDR 포함(f47f2a9eb).
- 수급 장중 4회 수집(09:40/11:30/13:30/14:40), US 8-K 18:00–08:00 5분 폴 — 둘 다 판단 미사용.
- 레벨 엔진: 쪽마다 띠 5개, M3 TF 가중 0.5, M5 기원 매물대 POC·VA 를 선으로(af [U]), 크레온 5분 = 상폐 없음(생존편향).
- 데스크 DESK_PATTERN 은 CONFLUENCE 를 못 읽음 — 러너가 CONFLUENCE 를 runner_facts 에 저장하지 않기 때문(desk_pattern.rs:14,63).
- KR 정규장 거래량 채택 = 적재 + 15분 → 09:20 재시도 날은 S 의 셋업 판정이 ≈09:40(장중)에야 가능.
- 테이프 첫 접촉 = 장 시작까지 역페이지(KR 30행/콜, 최대 14쪽) — HOT 신규 진입마다 콜 소모(tape.rs:30-36, 205).

### 수익 영향 상위 공백 8

1. **셋업 발굴 범위 모순(§3·§2)** — 260봉 워밍업·310봉 창 절단으로 신규 상장(~1년)·최근 감자/유증/장기정지 종목은 31쌍에서 빠짐. '급등 소형주를 놓치지 않는다'와 정면 충돌, PB-MOM 만 남음. [상]
2. **HOT 수집 용량(§1·§3-4)** — 테이프 첫 키 8콜/s, live 레인 전부 매 주기 → HOT > ~400 이면 M1 주기 > 60 s(판단 지연 누적); VI 4콜/s·30 s 기한 → 준비 후보 > ~120 이면 근접 순 뒤쪽은 첫 트리거 틱 VI_UNKNOWN 거절 → 다음 분 재트리거(≈1분 지연, 놓침 아님). 근접 순 정렬은 이미 있으나 거리 = M15 완료봉 기준(15분 갱신). [상]
3. **US 판단 맥락 결손(§1·§6)** — 8-K 미연결(촉매·no_news·청산), US 국면 SPY 단일, 섹터 ETF 미사용, US M1(SB-47) 없음 → US M15 단일 판단. [상]
4. **매물대 E2(§1·§5)** — rel = NOT_READY. af 리더는 들어오지만 일 1회 생산 예약이 없어 백필 뒤 창이 낡음. 단일가 귀속(SB-43c)도 미해결. [상]
5. **존 hold·압력·TIERS(§4·§5)** — 오늘 세트에 없음(af-tiers 미컴파일). 존 기준 재시나리오(§12 1순위)의 전제 입력. [상]
6. **장중 셋업 발굴 없음(§3-4)** — 31쌍은 하루 1회 D1. 장중 '돌파 임박' 재판정 없음. [상]
7. **수집했지만 안 쓰는 데이터(§1, SB-64)** — 수급(장중 4회 포함)·프로그램·업종지수 장중·호가 깊이. [중]
8. **PB-MOM 발굴·점수 왜곡(§3-2)** — 러너 유니버스 사전 필터, 보드별 30위 한계, KR/US 촉매 비대칭, KOSDAQ 기준지수 없음(SB-56). [중]

(다음 순위: 데스크 종목 검색 시나리오 ≠ 러너(CONFLUENCE 없음, 하한 적용) · 앵커 VWAP · 장중 레벨 · 정규장 거래량이 셋업에만 적용)

### 남은 불확실성

- 실 deploy.toml([collector] ranks, OHLCV.M1 표, US 유니버스 판본 경로) 미확인.
- 오늘 브랜치의 빌드·시험 통과 여부 미확인(02 7d42243a9 커밋문에 "Rust unbuilt").
- 운영 수치(HOT 종목 수, 테이프 주기 ms, VI 주기, rank_snap 행) 미측정 — 용량 판정은 코드 상수(8콜/s·4콜/s·30 s·150 s·50 s 예산) 기준 추론.
- SB-70 산식, 재무 태그 깊이, VI 의 사다리 다리 적용은 추적하지 않음.

---

# §7–§10 시나리오·점수·진입·사이징

- 작성: 읽기 전용 대조(코드 수정·cargo·env·data 접근 없음), 2026-10-13.
- 명세: `plan/impl/TRADING-PIPELINE.md` v1 (전문 읽음).
- 코드 기준(약칭):
  - **rel** = `C:\t\33-int` (rel/20261013, HEAD ada257c59)
  - **c2** = `c2-preinstall` 2663a5c11 (rel 위 13커밋: 30 % 상한, PM 1R, BRK-PB 단계, 실패 돌파, 등급 순서 등) — `git archive` 로 꺼내 읽음
  - **02s** = `wk/02-starter` 7fc51d7bb (STARTER_ENTRY 칸 우선순위)
  - **d5** = `wk/2a-d5band` 69ee1728b (가격띠 D-5-BAND; 기준은 "tonight base" = rel + c2 20f3c507a + 02-preinstall + sb50cxl)
  - **af** = `wk/af-preinstall` b89e5a5c3 (CONFLUENCE 매물대·PER_TF 폭) — 지시문의 `af-preinstall` 브랜치명은 존재하지 않아 `wk/af-preinstall` 을 읽음
  - `wk/02-preinstall`(유니버스 n≥5·SB-62 문구), `wk/2a-sb50cxl`(UNKNOWN 취소), `wk/ec-sb52`(blank 사유) 는 diff 를 확인했고 §7–§10 의 판정·수량·트리거를 바꾸지 않음.
- 배포 세트 도달 확인: S04 1.6.0(V2·PB-BRK, T2/T3) · S04R 1.1.0(V2·PB-RET, B1/B2 T4) · S03S 1.2.0(V2·PB-PULL, C3 KR 프로필 1:2:2, `setup_fire AND NOT setup_hold`) · S06 1.1.0(V2·PULL C1/C6) · S09 1.1.0(V2·PULL D3/E3/E4) · S10 1.1.0(V2·PB-REV E1) · S11 1.0.0(V2·PB-MOM) · S07/S08 1.0.0(**V1 공장**·PB-EVT). 배포 세트에 `eligible_families`(Family 게이트) 없음. 전 패키지 `tranche_policy_ref = SWING_INVALIDATION_LADDER_V1` = `X_MODEL_TRANCHE`(stock-strategy registry/policy.rs:1046) → `plans_starter` 참 → 스타터 경로는 S04 T2 쌍에서 도달.
- 판정: 완료 / 부분 / 공백 / 모순. 영향: 상(수익·진입 자체가 막히거나 크게 틀림) / 중 / 하.

---

### §7 시나리오 생성 (E·X·H·다리·만료·개정)

> 재대조 2026-10-14 (S7 담당): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터). 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)". 배포 세트 = `scripts/ops/deploy/deploy-20261006.ps1:226-228`(S04 **1.6.1**·S04R 1.1.0·S03S 1.2.0·S06 1.1.0·S07 1.1.0·S08 1.1.0·S09 1.1.0·S10 1.1.0·S11 1.0.0). 호출 경로 = `DiscoveryPlanner`(discovery.rs:638 `scenarios`) → `Injected`(`into_injected` discovery.rs:386) → runner.rs:9452(attach)·9470(개정) → `scan.rs:1094`.


| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 7-1 | E = 셋업 진입가(T4 틱 아래, 그 외 틱 위) | `stock-strategy/src/lifecycle/factory/v2.rs:883-908`(lines: T4 `RoundMode::Down`, 그 외 `Up`), MOM `:935-940`; 호출 `stock-host/src/composition/discovery.rs:1497-1510`(compose_setup)→runner.rs:9452 | **OK** | 하 | S04 1.6.1·S03S 1.2.0 등 배포 패키지 전부 `policy_refs = SETUP_SCENARIO_FACTORY_V2`(S07/S08 1.1.0 만 V1). MOM 은 앵커 E 틱 위. BRK-PB 의 E 는 피벗 그대로(아래 7-2 행) |
| 7-1 | X 띠 규칙: CONFLUENCE 지지 띠 중 폭 상한 안 가장 깊은 띠 하단 × (1−50 bp), 없으면 셋업 X | `v2.rs:480-483`(PULL·BRK) → `band_x :1001-1022`, `usable_bands :977-997`(BROKEN 제외, `lo > X ∧ hi < E` 엄격, 깊은 순), `under_buffer :963`; 입력 `discovery.rs:1508, 1779-1784 confluence_bands`(healthy 사실 아니면 `LevelInput::Absent` → 셋업 X) | **OK** | 중 | CONFLUENCE 가 anchor=현재가 아래 띠만 게시한다는 점(derive.rs:26)은 10-13 인용 그대로 **미재확인**. af 의 PER_TF 폭·매물대가 띠를 바꾸면 X·다리가 움직임(조건부). 폭 상한은 `cap_for`(v2.rs:456) = 패키지 상한, 돌파 계열은 아래 폭 상한 행 |
| 7-1 | X 위 하락 = 정상 눌림(2·3차 다리 자리) | PULL T4 무장 `close > X(1−b)` `stock-data/src/structure/playbook_entry.rs:192-193`; 다리 발주 `stock-host/src/composition/manage.rs:11226-11262`(floor = max(X, stop)) | **OK** | 하 | 보유 lot 의 X 는 `entry_structure_lo`. 다리는 상시 휴식 주문이 아니라 가격이 `LEG_ARMING_BAND_BP` 100 bp(manage.rs:690) 안에 들 때 발주(10-13 비고 유지) |
| 7-1 | H = X − ⌈0.5 ATR⌉ | `v2.rs:520`; `stock-strategy/src/lifecycle/factory.rs:1191-1215 hard_stop`(delta 올림·H 틱 내림); 패키지 `hard_stop_cushion_atr = 0.5`(S04 1.6.1 toml:229, S04R 1.1.0:187, S10 1.1.0:189, S11 1.0.0:111) | **OK** | 하 | MOM 쿠션 ATR = M3 ATR14, 부족 시 D1 폴백(`v2.rs:431-434` stop_atr) |
| 7-1 | 장중 체결가 H 터치 = 즉시 보호 청산 | 진입 전: `stock-data/src/structure/setup_entry.rs:227-230`(x_broken: 트리거 TF 저가 ≤ H) ← 패키지 `invalidate = "setup_x_broken"`(S03S 1.2.0 toml:179) ← `stock-host/src/composition/scan.rs:2890`; 보유 중: `manage.rs:453`(③ 무조건, kill·A11·VI 무관) | **OK** | 하 | 진입 전 H 판정은 M15 봉 저가(체결가 아님). 보유 중은 print 단위 |
| 7-1 | 1R = 계획 평단 − H | 단일 `plan.rs:3199-3200`(risk = limit − stop); 사다리 `stock-strategy/src/swing_ladder.rs:689 plan_invalidation_ladder`(Σqᵢ(pᵢ−H)); 프로필 `plan.rs:3524-3640`(L = base×loss_pct×등급 단계 `:3593`); PM `manage.rs:5964 playbook_risk`(평단 − initial_stop) | **OK** | 하 | |
| 7-1 | X 는 종가 확인(D1 종가 < X(1−50 bp)) → EXIT_BY_AVG | `manage.rs:454-455`(표), `:13124 exit_by_avg`, `:13144 x_confirm_step`: KR 종가 단일가 창의 최신 체결가, US 15:55 ET 고정 시각 체결가로 판정; 진입 전(후보)은 완료 D1 종가 `setup_entry.rs:220-226` | △ 부분 | 중 | **스펙 문구 ≠ 코드 사실 그대로**: 보유 lot 의 X 는 D1 종가가 아니라 마감 근사 체결가(문서화된 근사, STRATEGY §4-1). 평단 아래 STOP_LOSS / 위 TAKE_PROFIT 분기는 일치. 후보 단계는 실제 D1 종가 |
| 7-1 | X(논지) vs H(최후 방어선) 구분 | 위 두 행 | **OK** | 하 | |
| 7-1 | 다리 대상 = PB-PULL T4 | 공장은 PULL+T4 전부 다리 계산 `v2.rs:572-582`; 사이징 `plan.rs:3142`(프로필 먼저)→`size_profile_ladder :3524`, 아니면 `SETUP_LADDER_PAIRS`(swing_ladder.rs:825: C4·D2·D3) `plan.rs:1729`; 프로필 쌍 = S03S 1.2.0 toml:222(C2×2·C3·C4·D1·D2)·S06 1.1.0:199(C6)·S09 1.1.0:202(D3) **전부 `ladder_profile_markets = ["KR"]`**(S03S:223·S06:200·S09:203) | △ 부분 | 중 | **KR 은 PB-PULL T4 전 쌍이 사다리**(10-13: C3·C4·D2·D3 만이었음 — 정민님 ⑤ 반영). 남은 것: ① **US 계정은 프로필이 없음**(`profile_for(..market)` policy_params.rs:1613) → US 의 C4·D2·D3 = 균등, C2×2·C3·C6·D1 = 단일(다리는 시나리오에 얼어 있으나 미사용) ② T4 가 아닌 PULL 쌍(C1·C5 T5, E3 T3/T6, E4 T6)은 다리 없음 — 스펙 "PB-PULL T4" 와 일치. (10-13: △) |
| 7-1 | 2·3차 = X~E 사이 가장 강한 띠, 0.5 ATR 간격 | `v2.rs:1043-1074 pick_legs`(`MIN_LEG_GAP_ATR_PPM` :72; 띠 상단 가격·동률=깊은 쪽 `strongest :1077`); 띠 없으면 `FallbackReason` → 셋업 기하 + `ladder_levels_fallback` | **OK** | 하 | 프로필 사다리는 얼어 있는 다리를 `plan_profile_ladder_on`(swing_ladder.rs:1050)에 넘기고 `ladder_profile_min_leg_gap_atr` 0.5(toml) 로 다시 거름 |
| 7-1 | 금액 1:2:2 | `ladder_profile_amount_weights = [1, 2, 2]`(S03S 1.2.0 toml:224, S06 :201, S09 :204) → `plan.rs:3603` | △ 부분 | 중 | KR 의 PB-PULL T4 전 쌍은 OK(10-13: C3 한정). **US 는 프로필 없음 → C4·D2·D3 수량 균등**. 명세 §7-1 문구는 시장 구분이 없음 |
| 7-1 | 세 다리 뒤 H 계획손실 = NAV 4 % × 등급 단계 | `ladder_profile_loss_pct = 4.0`(S03S 1.2.0 toml:225, S06 :202, S09 :205); `plan.rs:3143 tiered(card, profile.loss_ppm())`, `:3592-3594`(B 4 %·A 5 %·C 3 %·D 2 %) | △ 부분 | 중 | KR 전 T4 PULL 쌍은 OK(10-13: C3 한정, 균등 사다리는 1R = 50 bp 로 8배 차이였음 → KR 에서 해소). **US 는 여전히 1R = 0.5 % NAV × 단계**(`size_setup_ladder plan.rs:3328`, risk_budget `:3387`) — KR 과 위험 예산 8배 차. (10-13: △) |
| 7-1 | 30 % = 세 다리 합 상한 | 프로필 `ladder_profile_notional_cap_pct = 30.0`(toml S03S:227·S06:204·S09:207) → `plan.rs:3561`; 균등·단일 `NOTIONAL_CAP_PPM` plan.rs:532 → `:3274, :3361` | **OK** | 하 | |
| 7-1 | X10: 갭 관통 시 X 위면 더 싼 체결, X 아래면 폐기 | `manage.rs:11226-11262`(floor = max(X 고정, stop); 위면 arm, 아래면 `discard_rungs` LadderDiscard) | **OK** | 중 | 다리는 상시 휴식 주문이 아니라 print 로 발주(`:11250`). 보유 lot 은 OPEN_POSITION 최우선 HOT 이라 print 공급(10-13 인용, 미재확인) |
| 7-1 | 미체결 TTL 5거래일 | `stock-strategy/src/lifecycle/factory.rs:223 QUEUE_TTL_TRADING_DAYS = 5`, `:1336 queue_expiry`; `v2.rs:568-571`; 만료 닫기 `discovery.rs:1511-1514`(부착 시점), `scan.rs:1446-1458`(CandidatePlan::Expire → HORIZON_EXPIRED) | **OK** | 하 | 기준 = **후보 생성 시각**(BRK→BRK-PB 개정도 원래 만료 유지). 지지 개정(`next_support_v2` v2.rs:830)은 **개정 시각부터 5거래일 재계산** — 개정마다 수명이 늘 수 있음(각 개정이 X 종가 이탈을 요구해 횟수 자체는 제한적, depth 기록만) |
| 7-1 | 체결 뒤 시간 규칙 없음 | `manage.rs:11162-11171`(L1: `holding = qty>0` 이면 다리 시간 만료 없음), `profile_legs_expired :11290-11311`은 보유 0 일 때만; 패키지 V4/V5 키 목록에 time_stop·holding_limit 없음(`stock-strategy/src/policy_params.rs:420-470` 확인) | **OK** | 중 | (10-13: ⚠ — 균등 사다리 Horizon·프로필 `leg_ttl 20` 만료가 체결 뒤에도 있었음 → L1 로 폐기). **낡은 문구**: manage.rs 모듈 문서표 `:458`("legs live to the scenario's Horizon")·S03S 1.2.0 toml:229 주석("1차 체결 뒤 20거래일")은 옛 동작 — 키는 문법 요구로 남음(S06 :206 주석은 맞음). ⑧ TimeStop·HoldingLimit 도 배포 패키지에서는 불발: 전 패키지 `exit policy_ref = STRUCTURE_LADDER_V1` 이고 그 우선순위 열(`stock-strategy/src/policy_params.rs:648-657`)에 TimeStop·HoldingLimit 이 없음(manage.rs:735-743 은 전체 상위 집합 상수, `:2153` 은 V1–V3 StrategyParams 채움) |
| 7-1 | 종결 사유 7종 | `stock-domain/src/candidate.rs:196-214` | **OK** | 하 | |
| 7-1 | 폭 상한 (E−H) > 8 %E → STOP_TOO_WIDE, C3 프로필 30 % | 공장 `v2.rs:63-67 BREAKOUT_STOP_WIDTH_CAP_PPM = 12 %`, `:425-471`(cap_for), `:520-564`; 계획 `plan.rs:3203-3205, 3556`, `draft_x_model :5609-5627`, `x_width_refusal :5632`; 프로필 상한 `stock-strategy/src/policy_params.rs:1627-1635 stop_width_cap_ppm_for`(프로필 쌍 30 %, toml S03S:226) | **OK** | 중 | **⑥ 반영됨**: 돌파 계열(BRK·BRK-PB·MOM)은 X 가 돌파 구조 안(`E − 0.5 ATR − 쿠션` 이상, v2.rs:441-455)일 때 12 %, 더 깊으면 패키지 8 % → 지지 시나리오(BREAKOUT_TO_SUPPORT `v2.rs:527-558`)로 개정. BRK-PB 고변동 차단은 ATR≳7.5 % → ≳12 % 로 완화(10-13 비고 해소). 프로필 30 % 는 KR T4 PULL 전 쌍(스펙 문구는 "C3"만) |
| 7-1 | stale·도달 범위 = 기록만 | `v2.rs:565-567`(stale_breakout·entry_unreachable 기록), `discovery.rs:1516 scenario_note`, V1 경로 `:1542-1565` | **OK** | 하 | |
| 7-2 | PB-BRK: A1·A2·A3×4·A5·A6·A7·A8·A9, E=피벗, X=띠 규칙 | `stock-strategy/src/playbook/mod.rs:178-206 of_pair`; `stock-strategy/src/registry/policy.rs:535`(D1_SETUPS_BREAKOUT_V2, A4 제외); S04 **1.6.1** toml:167 | **OK** | 하 | 배포 세트는 1.6.0 이 아니라 1.6.1(STRUCTURE.ZONES required → optional 만 다름, toml:5 주석). 명세 §7 머리말 "S04 1.6.0" 은 1.6.1 로 |
| 7-2 | PB-BRK 실패 돌파 청산(§13 ③) 배선 | `manage.rs:5889-5932 failed_breakout/breakout_failed`, 돌파 봉 동결 `:5842-5860 freeze_breakout`(첫 결정에서 M1 봉 저가·피벗 동결, 이후 어느 날이든 판정), 호출 `:9865-9901`(`ExitReason::Protective`, 세션·실행 중 청산만 보류) | **OK** | 중 | (10-13: △ — 돌파 봉이 M1 390봉 한계로 다음 세션에 사라지고 경로가 discretionary hold 였음 → 동결 + 보호 열로 해소). 남은 조건: 동결은 첫 체결 직후 결정에서 M1 레인에 돌파 봉이 있어야 함(`BreakoutBar::NotHeld` 면 영구 false) — **US M1 레인(SB-47) 상태·러너 중단 직후 복구 시 실제 발생률 미측정** |
| 7-2 | PB-BRK-PB = D1 종가 돌파 확정 뒤 | 단계 결정 `discovery.rs:1481-1495`(compose_setup: after_breakout → AfterBreakout), `scan.rs:3086-3095 after_breakout`(감지 시각 기준), 트리거 선택 `scan.rs:3119-3125`, `Lines.detected_at_ns` `scan.rs:3177`; 커널 `stock-data/src/structure/playbook_entry.rs:227-259`(`bar.ts_ns() >= lines.detected_at_ns`로 돌파 D1 탐색, 접촉·재회복은 `max(돌파 봉, ready)` 이후) | **OK** | 상 | 호출자가 넘기는 값 = `record.created().occurred_at_ns()`(감지 시각, scan.rs:2870 → playbook_verdict 인자 `:3102`)로 확인. (10-13: ⚠ — `Rule::BrkPb` 가 돌파 D1 을 ready 이후에서만 찾아 AfterBreakout 시나리오가 구조상 arm=false) → `detected_at_ns` 를 Lines 에 넘겨 해소(playbook_entry.rs:97-102, 테스트 `:478-492`). MOM 은 `detected=ready`(scan.rs:3037) |
| 7-2 | PB-BRK-PB E = 돌파 띠 상단 | `v2.rs:484-495`(E = 쌍 피벗 그대로, X = (E−0.5ATR)(1−b)); 터치선 E+0.5 ATR `playbook_entry.rs:239-240` | **OK** | 하 | 명세 §7-2 가 이미 "피벗(코드 사실 — 돌파 띠 상단 아님)"으로 정정되어 일치(10-13: ⚠ — 스펙 오류). 잔여 2건: ① `stock-strategy/src/playbook/mod.rs:106` Variant::BrkPb 문서 주석 "E = the top of the breakout band" 가 낡음 ② 추격 상한 — BrkPb 는 marketable(playbook_entry.rs:77-83)이라 되찾기 종가가 피벗×1.03(`registry/policy.rs:501-503` BREAKOUT 300 bp) 위면 `chase_exceeded`(:296-318); 0.5 ATR > 3 %(ATR > 6 %) 종목에서 터치선(E+0.5 ATR) 위 구간 일부 발화 보류 — 발생률 미측정 |
| 7-2 | BRK-PB 부착 뒤 확정 = 시나리오 개정 API(공백) | `discovery.rs:1584-1669 revise_setup`(WATCH/ARMED·첫 개정·부착 뒤 D1 돌파일 때 AfterBreakout 재조합) ← `:1192-1208`; 적용 `scan.rs:1094-1124 on_scenario_revision`→`stock-strategy/src/lifecycle/candidate.rs:992-1051 revise_scenario`; 러너 `runner.rs:9470-9486`, 재생 배선 `runner.rs:2066, 2104`(revisions), 테이프 `stock-runtime/src/tape.rs:184`; 내구 쓰기 `stock-host/src/service/durable/tick.rs:647, 748-764 keeps_history` + `stock-domain/migrations/candidate_scenario_history.sql`(세대 25, sqlite.rs:211-215·272, migrate.rs:961-969) | **OK** | 상 | (10-13: ✗). 개정이 거절되면(`SCENARIO_REVISION_REFUSED` fault, discovery.rs:1660-1667) 후보는 PB-BRK 의 베이스 저점 X·넓은 H 를 유지한 채 BRK-PB 트리거로 진입 → 사이징이 넓은 H 기준(수량 작음). 공장 거절 빈도 미측정. 개정 원인(BRK_TO_BRK_PB)은 note 에만 있고 시나리오 문서에는 없음(지지 개정만 `SupportRevision.cause` 보존) |
| 7-2 | PB-PULL: C1·C2×2·C3·C4·C5·C6·D1·D2·D3·E3·E4, X 띠 규칙 | `playbook/mod.rs:178-189`, 쌍 목록 `registry/policy.rs:555-575`, `v2.rs:480-483` | **OK** | 하 | E3 T3·T6 둘 다. 배포: S03S 1.2.0(C2×2·C3·C4·C5·D1·D2)·S06 1.1.0(C1·C6)·S09 1.1.0(D3·E3·E4) |
| 7-2 | 사다리 C3 KR 1:2:2, C4·D2·D3 균등, 나머지 단일 | `plan.rs:3142-3150`(프로필 우선), `plan.rs:1729-1735`(ladder·profile 판정), 프로필 쌍·시장 = 위 다리 대상 행 | △ 부분 | 중 | **명세 문구가 낡음** — 코드는 이미 "KR PB-PULL T4 전 쌍 1:2:2 프로필"(정민님 ⑤ 결정 17:0x). 명세 §7-2 표 해당 칸·§19-5 "현재" 칸을 고칠 것. 코드 쪽 공백은 **US 프로필 없음**(다리 대상·1:2:2·4 % 행과 같은 건). (10-13: OK) |
| 7-2 | PB-RET B1·B2: E=레벨, X=E(1−b), 점수=BRK-PB 표 | `v2.rs:496-499`; 점수 표 = §8 재대조(`score.rs` 공유, 완료) | **OK** | 하 | `plan.rs` "PB-RET 카드 없음" 주석 낡음 건은 §8 담당 |
| 7-2 | PB-REV E1: X=스프링 저점 | `v2.rs:500` (셋업 X) | **OK** | 하 | S10 1.1.0 만 도달(E2 발굴 제외) |
| 7-2 | PB-EVT F1·F2·F3: V1 공장, 점수 B 고정 | S07/S08 1.1.0 `policy_refs = SETUP_SCENARIO_FACTORY_V1`(toml S07:76·S08:85), `playbook/mod.rs:136 EVT_PLAYBOOK_PM_PACKAGES`; 점수 = §8 재대조 | **OK** | 하 | 카드 없음 → 0.35 문턱 미적용. 배포 세트는 1.1.0(10-13 표기 1.0.0 은 낡음) |
| 7-2 | PB-MOM: ORB/VWAP, X = M3 스윙 저점 또는 VWAP−30 bp, 세션 만료 | `v2.rs:501-508, 568-570`(만료 = 앵커 세션 종료); `stock-data/src/intraday_momentum.rs:76 MOM_VWAP_BUFFER_BP = 30`; `discovery.rs:2028 compose_momentum`(KR 6자리 코드 / 그 외 US 티커 분기 `:2040`), 발굴 `:125-170` 문서 | **OK** | 하 | 발굴은 "러너가 넘기는 KR 유니버스로 제한"(문서 `:129-133`) — US 순위표가 러너에서 실제로 공급되는지·US MOM 발화는 SB-65(**미확인**). 돌파 계열이라 ⑥ 12 % 적용(v2.rs:436) |
| 7-3 | 시나리오 개정(revision) — 존 넘을 때 새 E·X·H·다리 | **진입 전**: BRK→BRK-PB(위 행), 지지 개정 L2 `discovery.rs:1678-1772 revise_to_support`→`v2.rs:760-837 next_support_v2`/`:654-747 support_facts`(X 종가 이탈 → 그 아래 가장 강한 띠, 사다리 없음 `legs: None`), 부착 때 돌파→지지 `v2.rs:527-558`; 거래 규칙 `scan.rs:3110-3125`(지지 시나리오는 자기 플레이북 PULL T4 한정발화), `runner.rs:10696-10699`(스타터 없음), `manage.rs:7339`; 분할 이력 보존 위 행. **보유 중**: 존 기계 `manage.rs:5354 zone_decide`(X'=`entry_structure_lo`, PM_ADD_ZONE_*)는 lot 메모리를 바꿀 뿐 레지스트리 시나리오 revision 이 아님(`revise_scenario` 는 WATCH/ARMED 만, candidate.rs:1006) | △ 부분 | 상 | (10-13: ✗). 진입 전 개정 2종은 코드·내구·재생까지 연결. **보유 중 개정(돌파한 존 위 새 E·새 다리·새 X/H 를 시나리오 개정으로 기록)** 은 없음 — 존 기계가 X'·불타기만 처리(§12 재대조 몫; D3 결정 10-14 04:3x "보유 중 개정 = 새 E·새 다리"의 D3 는 10-14 04:3x 에 리드 6e 가 확정 — 구현 없음, §12 와 분담). **명세 §7-3 "현재: 부착 뒤 개정 불가(SCENARIO_ALREADY_ATTACHED)"·§18 1순위 문구가 낡음**(scan.rs 에 `on_scenario_revision` 존재; `SCENARIO_ALREADY_ATTACHED` 는 같은 revision 재부착 거절로만 남음, scan.rs tests:3237) |

#### §7 남은 구현 (재대조 2026-10-14, de)

| # | 행 § | 내용 | 파일/함수 | 크기 | 선행 | 결정 필요 |
|---|---|---|---|---|---|---|
| S7-1 | 7-1 다리 대상 · 1:2:2 · NAV 4 % · 7-2 사다리 | US 계정에도 사다리 프로필 적용: S03S·S06·S09 의 `ladder_profile_markets` 에 `US` 추가(패키지 새 판 + 배포 세트 + `setup_priority` 표 행·`stop_width_cap_ppm_for` 영향 점검). US 는 M15 트리거·`SB-47` 전 레인이므로 다리 발주 print 공급 점검 포함 | `strategies/packages/S03S_SWING_PULLBACK_BUY/<새 판>/strategy.toml`·S06·S09 `ladder_profile_markets`, `scripts/ops/deploy/deploy-*.ps1` PackageSet, `strategies/capital/setup_priority.v1.json`(PM/cap 키 동반), `plan.rs:1731` 자동 | M | 없음(패키지 판 갱신만) | 아니오(10-14 04:4x "KR 에 있는 기능은 US 에도 같은 깊이 — 비대칭은 메운다" 적용). 단 리드 결정 7("미장 사다리는 KR Shadow 실측 뒤")을 철회로 기록할 것 |
| S7-2 | 7-2 사다리 · 7-1 폭 상한 · 7-3 · 개정 문구 | 명세 문구 갱신: §7-1 금액·4 % 칸에 "KR 전 PB-PULL T4 쌍(프로필), US 는 S7-1 전까지 균등/단일", §7-2 사다리 칸·§19-5 "현재" 칸, §7-3 "현재: 부착 뒤 개정 불가" → 진입 전 개정 2종 구현됨/보유 중 개정 §12, §18 1순위 상태, §7 머리말 배포 세트(S04 1.6.1, S07/S08 1.1.0) | `plan/impl/TRADING-PIPELINE.md` §7·§18·§19 | S | 없음 | 아니오 |
| S7-3 | 7-1 시간 규칙 낡은 문구 | 코드 문서·주석 정리: manage.rs 표 `:458`, S03S 1.2.0 toml:229 주석("1차 체결 뒤 20거래일")을 L1 동작(체결 뒤 만료 없음)으로. toml 은 패키지 지문이 바뀌므로 다음 판 때 | `stock-host/src/composition/manage.rs:458`, `strategies/packages/S03S_SWING_PULLBACK_BUY/1.2.0/strategy.toml:229`(주석만 — 지문 영향 확인) | S | 없음 | 아니오 |
| S7-4 | 7-2 BRK-PB E | `playbook/mod.rs:106` 주석 "E = the top of the breakout band" → "E = the pivot, X = (E − 0.5 ATR)(1−b)" | `stock-strategy/src/playbook/mod.rs:106` | S | 없음 | 아니오 |
| S7-5 | 7-2 BRK-PB E (추격 상한) | 측정 먼저: BRK-PB 발화가 `chase_exceeded`(피벗×1.03)로 보류되는 비율(ATR > 6 % 종목). 높으면 BrkPb 의 `chase_bp` 를 `max(300 bp, 0.5 ATR 환산)` 로 | `stock-host/src/composition/scan.rs:3155-3160 chase_bp`, `stock-data/src/structure/playbook_entry.rs:296-318` | S(측정은 Shadow 기록 집계) | Shadow 가동 후 `chase_exceeded` 기록 | 예 — "BRK-PB 되찾기 추격 상한을 돌파와 같은 3 % 로 둘지, 0.5 ATR 까지 넓힐지" (결정 h/곱수 금지 원칙과 무관한 진입 상한) |
| S7-6 | 7-2 실패 돌파 | 돌파 봉을 M1 이 아니라 영구 레인(M15 또는 D1 저가)에서도 동결: `BreakoutBar::NotHeld` 의 발생 경로 측정 후, US(M1 SB-47 전)·재기동 직후에도 `failed_breakout` 이 판정되게 M15 봉 폴백 추가 | `stock-host/src/composition/manage.rs:5842-5882 freeze_breakout/breakout_bar` | S–M | US M1 레인 상태(SB-47) 확인 | 아니오 |
| S7-7 | 7-2 BRK-PB 개정 | 개정 원인(BRK_TO_BRK_PB)을 시나리오 문서에 남김(현재 note 한정) + 개정 거절(StopTooWide 등) 시 후보 정책(유지 vs 닫기) 확정 | `stock-domain/src/scenario.rs`(SupportRevision 일반화 또는 revision_cause 필드; **세대 25 스키마 변경 동반 — 신중**), `discovery.rs:1649-1667` | M | 개정 거절 빈도 측정. 구체 사례: BRK→BRK-PB 개정은 원래 만료(생성 +5거래일)를 유지하므로 5일째 돌파 확정이면 `revise_scenario` 가 ALREADY_EXPIRED 로 거절(candidate.rs:1033-1040) → 후보는 넓은 H 의 PB-BRK 시나리오로 BrkPb 트리거를 탐 | 예 — "BRK-PB 개정이 거절되면(만료 임박·StopTooWide) PB-BRK 의 넓은 H 로 계속 진입할지, 후보를 닫을지" |
| S7-8 | 7-3 | 보유 중 개정의 기록: 존 기계가 바꾸는 X'·새 다리·새 E 를 레지스트리 시나리오 개정(또는 동등한 불변 기록)으로 남길지 §12 담당과 결정. 현재 lot 메모리 + PM_ADD_ZONE_* 판정 기록만 | `manage.rs:5354 zone_decide`, `candidate.rs:992 revise_scenario`(진입 뒤 허용 불가 — WATCH/ARMED 한정) | L | §12 재대조(zone_decide 실제 동작·새 다리 여부) | 아니오 — D3("보유 중 개정 = 새 E·새 다리")는 owner-decisions.md:29 에 10-14 리드 6e 확정. 구현 항목이며 §12 담당과 분담(zone_decide 가 새 다리까지 만드는지는 §12 재대조에서 확인) |
| S7-9 | 7-1 X 종가 확인 | 명세 문구 정정(보유 lot 의 X 는 마감 근사 체결가) 또는 실제 확정 D1 종가로 구현 변경 — 후자는 EXIT_BY_AVG 가 다음 날 시가에 나가는 비용이 있어 현 근사 유지 권장 | `plan/impl/TRADING-PIPELINE.md` §7-1 / `manage.rs:454` | S | 없음 | 아니오(문구) / 예(코드 변경 시 — "X 확인을 마감 근사 체결가에서 진짜 D1 종가로 바꿀까요") |

집계: OK 25 / △ 6 / ✗ 0 / ⚠ 0 / ? 0 (31행).

### §8 점수·등급·배분

> 재대조 2026-10-14 (de, b6·c2 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터 적음). 코드 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)".

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 8 | score = Σwf/Σw(아는 행만), coverage | `stock-strategy/src/playbook/score.rs:1498-1573` score_in(`:1543` score, `:1544-1547` coverage); 호출 `stock-host/src/composition/plan.rs:3973`(playbook_card) ← `size` `:3066` ← `plan()` | **OK** | 하 | 국면 표 선택 `score_in(playbook, regime, …)`, 국면 없으면 기준표 + `score_regime_missing__<원인>`(plan.rs:4151-4162) |
| 8 | 모르는 행 = 분모 제외 + 원인 코드 | `score.rs:1514-1530`(Known/Unknown/NotSupplied/NonFinite/Duplicate/Stated); `plan.rs:4241-4259` `score_missing_<id>__<원인>`(`CAUSE_NOT_PASSED`·`KNOWN_WITHOUT_F` 포함), 원인 수집 `:3952-3955` | **OK** | 하 | D 거절 행도 같은 근거를 condition 문자열로 실음(plan.rs:3089-3101) |
| 8 | 25표·합 10⁶·그룹 ≤ 0.25·rule .6 | 표 `score.rs:323-1145`, 선택 `:1194-1241`; 검사 `stock-strategy/tests/golden_playbook_score.rs:63-86`(합·그룹 ≤ 250 000) | **OK** | 하 | **명세 문구 낡음**: 규칙은 `.8`(`score.rs:85` `playbook_score.2026-10-13.8`), .7 행(TIERS·ZONE_HOLD) 포함. RET 는 BRK-PB 표 공유, EVT 표 없음(`:1232`) |
| 8 | Norm::Band 거래량 극단 감점 | `score.rs:124-139, 152-167` | **OK** | 하 | 돌파 거래량 배수·MOM 등락률 |
| 8 | 등급 A≥0.75·B≥0.55·C≥0.35·D<0.35 | `score.rs:87-92, 1336-1348` | **OK** | 하 | |
| 8 | 0.35 = 유일한 점수 거르개 | `score.rs:96-100, 1440-1450`; `plan.rs:3063-3072`(본진입), `:3083-3129` below_threshold(`SCORE_BELOW_THRESHOLD` / 아는 행 0 = `SCORE_COVERAGE_LOW:<coverage_ppm>`), 스타터 `:5315-5320` | **OK** | 하 | 10-13 비고("coverage < 0.5 → 무조건 B → 문턱 통과")는 **해소**: rule .8 이 강제 B 를 없앰(score.rs:20-25, 1548). 한 문턱에 거절 코드 둘. 문서 잔재: score.rs:7-9 "Nothing here gates an entry", :96-99 "coverage under 0.5 is B and enters", :1427-1431·:1440-1441, plan.rs:3077 |
| 8 | D = 진입 안 함 + "진입했다면" 기록(지표별 근거) | 거절 행 `plan.rs:3083-3129`(카드 근거 `evidence name=value`); ④ 감시 목록 `runner.rs:9830-9875`(WATCH_BELOW_THRESHOLD 로 release), `plan.rs:534-539`, 재판정 메모 `scan.rs:3683-3686`, 탈락 `scan.rs:1539-1545`(호출 `:1137` close_candidate, `:1377` 타이머 만료); 반사실 라벨 `composition/valuation.rs:1045` | △ 부분 | 하 | 재채점 자체는 됨(풀린 후보가 다시 발화하면 카드 재계산). **감시 표지가 why_not 마커에 실림** → 발화 안 된 뷰 한 번이면 `marked_wait`(scan.rs:1929-1958) → `apply`(:1491-1493)가 마커를 `ENTRY_NOT_TRIGGERED` 등으로 덮어 `watch_promoted_on_rescore`·`watch:DROPPED` 가 사라짐. scan 분류 만료(:1759-1768)·X 무효(:1504-1517) 경로는 `watch:DROPPED` 를 안 붙임. 시험(tests/scan.rs:1866-1913)은 바로 다음 뷰 재발화·타이머 만료만 봄. 스타터의 문턱 미달은 `STARTER_REFUSED` 보고만, no-trade 행 없음(plan.rs:4950) (10-13: OK) |
| 8 | coverage < 0.5 = B [리드] | `score.rs:20-25, 93-94, 1547-1548`(coverage < 0.5 = `coverage_low` 기록만, 등급 = 점수); 아는 행 0 = 거절 `plan.rs:3102-3116`; 표지 `plan.rs:4203-4205` | **OK** | 중 | 명세 정정(리드 6e 10-14): 최신 결정 = 코드 — §18-1 #24(강제 B 는 버그, 등급 = 점수, 점수 불가 = SCORE_COVERAGE_LOW, rule .8)가 §19 ④ 표에 실린 채 정민님이 17:0x 에 ④ 를 답함. TRADING-PIPELINE.md §8(200행)을 그렇게 고침, 05:3x 원장 문구는 리드가 고침. 동작: 아는 행이 적고 점수 낮으면 거절(D), 적고 점수 높으면 A ×1.25(golden_playbook_score.rs:282-317) (10-13: OK; 재대조 첫 판: ⚠) |
| 8 | 위험 단계 A×1.25·B×1·C×0.75 (62/50/37 bp, 5/4/3 %) | `score.rs:102-109, 1456-1458` apply_tier; `plan.rs:4053-4057` tiered → 단일 `:3141`, 프로필 사다리 손실 `:3142-3154`, 균등 사다리 `:3155-3157`, 스타터 `:5328`; 기록 `risk_tier_ppm` `:4194` | **OK** | 하 | floor. D×0.5 는 진입 없음(기록만). 프로필(5/4/3 %)이 이제 S03S T4 전 쌍·S06 C6·S09 D3 에 걸림(§7/§10 범위). 위 행의 결과로 coverage < 0.5 인 A 도 ×1.25 |
| 8 | 배분: 같은 틱 등급→점수→우선순위 표→진입 키, 셋업·모멘텀 구분 없음 | `plan.rs:1808-1835` grade_order(카드 없음 = B·점수 없음 맨 뒤), 정렬 `:2049-2055`, 스타터 `:4849-4854`; 문서 `:134-153`(L5) | △ 부분 | 하 | 셋업 우선 계급·순위표 단계 제거(L5) — 10-13 의 "동점이면 셋업이 MOM 앞" **해소**. **명세 문구**: "우선순위 표" 단계는 L5 로 순서에서 빠짐(표 행은 capital link 기록만) → 문구 고칠 것. **남은 것**: 같은 틱의 트리거(`plan()`)와 스타터(`plan_starters`)가 따로 정렬·중재 — 트리거 뒤 스타터(runner.rs:9761 → :9956)라 현금이 모자라면 등급 무관 트리거가 먼저. 문서 잔재 plan.rs:1812-1813·:3778 "PB-RET 카드 없음"(실제 BRK-PB 표로 채점) (10-13: △) |
| 8 | 틱이 다르면 먼저 트리거 | `plan.rs:140-141` 문서; truth hold 로 넘어온 트리거는 처음 결정 시각 유지 `plan.rs:1471-1484` draft_decided_at, `runner.rs:4387-4479` | **OK** | 하 | |
| 8 | 재보정 n≥100·이동 상한·탐색 기록 | 골격만: `stock-host/src/surface_http/runtime/measure.rs:50-54`(min_n 100·상한 ±0.02/0.04/0.08), `:621-652`(상태 `LOCKED`, (플레이북, 국면) 셀 n·eligible, `trial_registry` 의 `recalibration:` 행 수); 라우트 `surface_http/server.rs:38, 171` | △ 부분 | 하 | 읽기 모델(데스크 /api/v1/runtime/measure)만. `recalibration:` trial 행을 **쓰는 곳 없음**(rust/·python/·scripts/ 검색), 행별 확신도는 코드에 없음(문헌 표 참조 문자열). 재보정 실행부 없음 — n ≥ 100 전이라 측정 전 단계 (10-13: ✗) |
| 8 | 입력 생산자(RS·52주·no_news KR·돌파일 저가·거래량 배수·섹터 열기 3종·국면·폭) | 02 `composition/score_inputs.rs:8-49`; c2 `composition/score_geometry.rs:5-37`; 러너 `runner.rs:8467-8560` view_readings(catalyst `:8515-8535`); 계획 측 `plan.rs:3871-3901`(진입 거리·돌파일 저가·돌파 거래량) | **OK** | 하 | KR `catalyst_today` 는 당일 공시가 300 s 폴(핫셋)에만 → 안 보이면 `POLL_HOT_SET_ONLY`. 섹터 행의 업종지수 기준은 승인 표지(`derive_sector.rs:103-124` `SECTOR_BASIS_NOT_APPROVED`)에 걸림 — 정민님 결정 12 승인 반영 여부(설정 파일)는 범위 밖이라 ? |
| 8 | US no_news·catalyst = US_8K_NOT_WIRED | no_news: SB-54 `disclosure.rs:416-442, 493-552` us_news_window(8-K 중요 항목 + 수신 영수증, 없으면 `US_8K_COVERAGE_UNSTATED`); catalyst: `disclosure.rs:68-70`(applies = KR), `:561-570` → NotApplicable → `runner.rs:8524-8526` → `score_geometry.rs:246-252` `US_8K_NOT_WIRED` | △ 부분 | 중 | no_news 는 생산됨. **US catalyst 는 여전히 생산 안 함** → US PB-MOM 의 catalyst 그룹(0.25)이 늘 분모 밖 = KR 과 다른 분모. §18-1 #10 의 확인 항목("US 촉매가 KR 과 같은 분모인지")의 답 = 아니오 (10-13: OK) |
| 8 | tiers·hold(.7) 다음 판 | 표 `score.rs:62-72, 317-320`(TIERS_ALIGNMENT_RANK·ZONE_HOLD_AT_E); 생산 `composition/derive_tiers.rs`, `derive.rs:465`, 러너 `runner.rs:8490-8504, 8554-8555`, 존 hold `plan.rs:3804-3860`; 패키지 선언 STRUCTURE.TIERS optional(S03S·S04 1.6.1·S04R·S06·S09; S10·S11 표에는 행 없음), 배포 템플릿 `scripts/ops/deploy/package-set.ps1:161-163` | **OK** | 하 | **명세 문구 낡음**("다음 판" → 이번 판 .7/.8). 결손 = `NO_TIERS_FACT`·`TIERS_LONG_UNDECIDED`, 진입 막지 않음 (10-13: ✗) |

### §9 진입 트리거 (TF·정의 1 + 확인 1·지연·스타터·HOT)

> 재대조 2026-10-14 (de, b6·c2 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터 적음). 코드 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)".

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 9-1 | KR 가격 M1·확인 M5(M1 롤업)·관리 M15·구조 D1/W1 | 가격 입력 결속 `stock-strategy/src/registry/inputs.rs:285-301`(setup_arm/fire·mom_arm/fire → price_tf); V2 슬롯 `scan.rs:2854-2889`; 확인 레인 `scan.rs:3161-3170`; 레인 깊이 `runner.rs:13039-13057`(M1 = 현 세션만); 패키지 `strategies/packages/S04_SWING_BREAKOUT/1.6.1/strategy.toml:195-201` | **OK** | 하 | S07/S08 1.1.0 은 V1(트리거 TF M15/M1, setup_entry 커널) |
| 9-1 | US = SB-47 전 M15 단일(`US_PRICE_LANE_IS_TRIGGER_TF`) | SB-47 들어옴: 상수 제거(rust/ 검색 0), US 도 price_tf/confirm_tf — `hot_set.rs:374-378`, `scan.rs:3161-3166`; M1 = 체결(S1) 롤업 `stock-host/src/deploy.rs:28-36, 1919-1927, 2050-2055, 2092-2096`, `lake_intraday.rs:368-374`; M5 템플릿 `package-set.ps1:185-189` | **OK** | 중 | 목표(§9-1 "SB-47 설치 시 S1 → M1/M5") 기준 OK. 단 US 가격·확인 레인은 **소켓 체결로만** → 소켓 밖 US 후보는 M1 없음 = MISSING(발화 불가; 이전 M15 도 같은 출처). 배포 전제 `plan.minutes`(운영자 설정) ?. 7개 패키지 머리 주석(S04 1.6.1 :10-11, S03S·S04R·S06·S09·S10 :9-10)이 "US = SB-47 전까지 trigger_tf(M15)·US_PRICE_LANE_IS_TRIGGER_TF" 로 낡음 (10-13: 완료(현재 판)) |
| 9-1 | 지연 목표 REST M1 ≤ 봉종가+60 s, WS ≤ 체결+5 s, 트리거→주문 30 s | 테이프 머리/꼬리/소급 `stock-stream/src/tape.rs:210-230, 1210-1300`(CYCLE_BUDGET 50 s, 꼬리 7.5 s, 소급 5 s — 한 바퀴가 분을 넘지 않음); 근접 순 `stock-stream/src/hot_demand.rs:174-203`; 가장 신선한 M1 종가로 거리 `hot_set.rs:457-471`; truth hold `runner.rs:1473-1478, 4387-4479`(30 s); 측정 `composition/latency.rs` | △ 부분 | 상 | 개선됨(근접 우선·테이프 과주행 해소·truth hold·지연 측정). **남은 것**: 실측 없음. 소켓 밖 종목 첫 트리거는 호가 > 30 s 면 DATA_NOT_READY 거절·release → 다음 분 재트리거(호가용 hold 없음 — truth hold 와 비대칭). 확인형(M5 되찾기)은 M5 완료까지 +≤5분. 둘째 키 테이프 기본 꺼짐(아래 테이프 행) |
| 9-1 | 지연 3시각(fact·decided·order) 기록 | `composition/latency.rs:1-107`(JUDGE_LAG·ENTRY_LATENCY, feed_ms·runner_ms·plan_ms); `runner.rs:4712-4780` measure_judge_lags(호출 `:6085`), `:4783-4826` 초안(`:6193`), 커밋 시각 `:6241-6250`; 관측 행 `stock-host/src/runner_observations.rs:121-123, 299-321` | **OK** | 하 | fact = 결정 시각에 알 수 있던 가장 신선한 장중 봉(M1/M5/M15) — 트리거 사실 그 자체가 아닌 근사. 브로커 제출 시각은 OrderRecord(별도). 스타터 lot 주 다리(manage `on_main_trigger` 경로)가 `gathered.entries` 에 들어가 ENTRY_LATENCY 를 받는지 ? (10-13: △) |
| 9-2 | PB-BRK 무장 M1 종가 ≥ E − 0.5 ATR | `stock-data/src/structure/playbook_entry.rs:219-226` | **OK** | 하 | |
| 9-2 | PB-BRK 정의 M1 종가 > E, 확인 없음 | 같은 곳; S04 1.6.1 `can_trigger = "setup_fire"`(toml:197) | **OK** | 하 | 종가 위치는 점수 행 `breakout_close_location`(score_geometry.rs:11)으로 남음. 커널의 `close_location_ppm` 기록은 버려짐(아래 기록만 행) |
| 9-2 | PB-BRK 주문 ⌊E(1+3 %)⌋ 시장성 지정가 | `plan.rs:1634-1643` SetupDraft::limit_rule, `:4418-4430` chase_limit(상한가 클램프 `stock-data` order_price), Breakout 300 bp `stock-strategy/src/registry/policy.rs:866-872`; 상한가 표지 `plan.rs:4432-4453`; 미체결 10 s 취소 `manage.rs:550, 703-708, 12376-12381` | **OK** | 하 | D-5 띠 preflight 검사 10(`stock-execution/src/preflight.rs:50, 240-243, 2013`). WP8: 시장성 지정가가 10 s 안에 안 차면 잔량 `ENTRY_UNFILLED_CANCELLED` |
| 9-2 | PB-BRK-PB 무장 D1 돌파 확정 ∧ 가격 ≤ E+0.5 ATR | `playbook_entry.rs:98-102`(detected_at_ns), `:227-240`; scan `scan.rs:2870`(record.created() = 검출 시각), `:3078-3095` after_breakout, `:3119-3124`; 카드 `plan.rs:3756-3774`(같은 시각·같은 판정 → PB-BRK-PB 표) | **OK** | 중 | 10-13 회귀(ready_at 기점) **해소** — 검색 기점 = 검출 시각, scan·카드·발견·데스크 같은 시각. 남은 것: 부착 뒤 확정은 BRK 시나리오 X/H 그대로(개정 API 없음 = §7-2·§7-3 행). 검출일 당일 D1 봉(ts = 개장 < 검출 = 마감)은 돌파로 안 셈 — 검출일 = 돌파 종가일인 쌍이 생기는지 ? (10-13: △) |
| 9-2 | PB-BRK-PB 정의 M5 띠 터치, 확인 M5 되찾기 | `playbook_entry.rs:239-258` | **OK** | 하 | 되찾기 바닥 = 시나리오 X(부착 전 BRK 시나리오면 베이스 저점) |
| 9-2 | PB-BRK-PB 주문 시장성 지정가 | E = 피벗, Breakout 300 bp(plan.rs:1638-1643); 터치선 E+0.5 ATR(`playbook_entry.rs:239`); 추격 상한 보류 `:294-315` chase_gate | △ 부분 | 중 | 변화 없음: ATR > 6 % 종목은 띠 터치 뒤 되찾기 종가가 E×1.03 위면 발화 보류(`chase_exceeded`) — 그 기록도 결정 행에 안 남음(기록만 행) |
| 9-2 | PB-PULL T4 무장 종가 ≤ E+1 ATR ∧ > X | `playbook_entry.rs:191-194`(X×(1−b)) | **OK** | 하 | |
| 9-2 | PB-PULL T4 정의 E 휴식 지정가, 확인 (C3) 하방 압력 보류 해소 | 판정 `scan.rs:3267-3330` hold_verdict, 슬롯 `:2897-2907`, 보류 마커 `:1943-1948`; S03S 1.2.0 `can_trigger = "setup_fire AND NOT setup_hold"`(toml:178), 프로필 T4 전 쌍(toml:222, entry_hold ON :230) | △ 부분 | 중 | §19 ⑤ 로 프로필이 넓어짐. S03S(C2×2·C3·C4·D1·D2)는 보류 적용. **S06 1.1.0 C6(toml:199, entry_hold ON :207)·S09 1.1.0 D3(toml:202, :210)는 프로필이 entry_hold ON 인데 `can_trigger = "setup_fire"`(S06 :155, S09 :158)** → 보류 판정은 `setup_press` 메모(scan.rs:3687-3693)로만 남고 발화를 막지 않음. 패키지가 선언한 동작과 다름. 컴파일러가 이 조합을 거부하지 않음 (10-13: OK) |
| 9-2 | PB-PULL T4 주문 DAY 지정가 @E | `plan.rs:1638-1643` AtLine(cap 0), `:92-95` 문서(미체결 → WATCH, 다음 세션 재발화) | **OK** | 하 | 휴식 지정가라 WP8 10 s 취소 대상 아님 |
| 9-2 | PB-PULL T3·T5·T6: M5 E 터치 + M5 되찾기, 시장성 | `playbook_entry.rs:195-218`; Pullback 100 bp `policy.rs:876-879` | **OK** | 하 | WP8 10 s 취소 적용 |
| 9-2 | PB-RET: M5 E+50 bp 터치, retest hold, E 휴식 지정가 | `playbook_entry.rs:47, 260-270`; 시장성 아님 `:76-82`; B1/B2 = T4 → AtLine | **OK** | 중 | 스펙=코드. 확인(retest hold) **뒤** E 휴식 지정가라 가격이 다시 E 로 와야 체결 — 설계 점검 대상(10-13 과 같음) |
| 9-2 | PB-REV: M5 E 터치 + 되찾기, 시장성 | `playbook_entry.rs:195-218` Rule::Rev; S10 Recovery 150 bp `policy.rs:873-875` | **OK** | 하 | volume_climax 는 커널 기록뿐(결정 행에 안 실림) |
| 9-2 | PB-MOM: 순위 승격, ORB/VWAP M1, **시장성 지정가 3 %** | 주문 `plan.rs:1560-1575` Prepared::limit_rule(셋업 아님 + 규칙 아키타입 → Setup(Breakout)), `:2463-2470`·`:5249-5257` rule_archetype; `policy.rs:866-872` IntradayMomentumV1 → Breakout; 트리거 상한 `scan.rs:3036-3041`; 스타터 띠 `plan.rs:1577-1607` | **OK** | 하 | 10-13 버그(Family 없음 → ⌊E×1.01⌋) **해소**: 트리거·주문 모두 E×1.03. WP8 10 s 취소. US MOM 발화(SB-65)는 §3 범위 ? (10-13: ⚠ 모순) |
| 9-2 | 기록만(RVOL·종가 위치·스프레드·호가·섹터·고갈) | 점수 행(rvol_tod·breakout_close_location·base_volume_dryup_ratio·섹터 3종); SB-64 기록 행 `score.rs:1262-1302` RECORD_ROWS → `plan.rs:3962-3972, 4095-4114`(값 또는 `score_rec_missing_<id>__<원인>`), 생산자 `score_inputs.rs:206-249`(호가·체결 흐름), `kr_flow.rs:11-13, 64-74`, `sector_index.rs:26, 61`; 스프레드 `plan.rs:4283-4300`; rr `:3230`; 곱수 `:509-513` | △ 부분 | 중 | 점수·SB-64·스프레드·곱수 기록은 있음. **플레이북 커널 기록이 버려짐**: `playbook_entry::Verdict.records`(`chase_exceeded`·`close_location_ppm`·`volume_climax`·`reclaim_invalidated`·`brk_pb`, playbook_entry.rs:122-134, 204-213, 223, 238, 313)를 host 가 읽지 않음 — setup 슬롯 `scan.rs:2880-2888`, mom 슬롯 `:3051-3057` 이 arm/fire 만 씀(stock-host/src 에 해당 라벨 0건). 추격 상한으로 보류된 발화가 결정 행에서 "미발화"와 구별 안 됨 (10-13: OK) |
| 9-2 | 거르개 = 추격·가격제한·VI 60 s·킬·공시 block·세션·broker truth·NOT_READY·<0.35 | `plan.rs:47-73` 게이트 표; 가격제한 클램프 `:4418-4453` + preflight 검사 10; broker truth = truth hold `runner.rs:1473-1478, 4387-4479`(LAPSED/MISSING/RECOVERING 은 30 s 보류 뒤 재판정, 넘으면 거절); 점수 `plan.rs:3083-3129` | **OK** | 하 | 목록 밖 거르개: 호가 신선도 30 s·HEALTHY(NOT_READY 범주), 시장 사건 ≥ 15분, A16 지정, 공시 block 90일, 1주 미만, STOP_TOO_WIDE 8 %·돌파 12 %(⑥, `stock-strategy/src/lifecycle/factory/v2.rs:67`, plan.rs:5611-5621), SESSION_CLOSING 60 s, 종목당 1포지션(HELD/WORKING/TAKEN), 당일 브로커 거절 뒤 `ENTRY_REFUSED_THIS_SESSION`(runner.rs:9639-9656), 아는 행 0 `SCORE_COVERAGE_LOW` |
| 0-4/9 | 결정 h — plan·scan·preflight 에 곱수·AND 잔존 여부 | plan 곱수 기록만 `plan.rs:176-186, 509-513`, 스프레드 기록 `:4283-4300`; 스타터 AND 사슬 제거 `plan.rs:4774-4794, 5352-5370`(등급·출처 = `starter_grade_*`·`starter_source_*` 기록), `runner.rs:10717-10753`; scan 가드 단일 입력(S03S hold 제외) | **OK** | 하 | 진입 본경로 + 스타터 모두 정의 1 + 확인 1. 잔존(문서·명세 허용): S03S hold AND(명세 명시), 불타기 스프레드 보류(§12). 문서 잔재: S04 1.6.1 toml:36 "T2 만 RVOL·거래대금 확인"·:97 "T2 는 … RVOL 확인 없이는 발화 안 함"(현 `[entry]` 와 모순), `unknown_policy = DEGRADE_GRADE`(toml:158-160, 런타임 미해석 scan.rs:97-102), `runner.rs:5553-5554` "20 % ÷ 0.5 %", score.rs:7-9 (10-13: 완료(진입 본경로)) |
| 9-3 | 스타터: T2 돌파 쌍, 계획 1R 의 1/3 | `plan.rs:1790-1806` takes_starter(T2만, MOM 제외), `:4543-4549` plans_starter; ⌈Q/3⌉ `stock-strategy/src/swing_ladder.rs:458-476`; 띠 하나 `plan.rs:1577-1607` starter_band_bp = 러너 사전필터 `runner.rs:10732-10753` = plan_starters `plan.rs:4877-4899`; 정의 = 카드 ≥ 0.35(`:5315-5320`) + 띠, 확인 = 소켓 체결 `runner.rs:10708-10716`; 시나리오·계좌당 1개 `:10665-10666`; 돌파 = 스타터 lot 주 다리 `manage.rs:4181-4206`, `runner.rs:10505` | **OK** | 중 | 10-13 의 AND 사슬(레거시 등급 A ∧ 출처 ∧ 띠)·띠 100/300 불일치 **해소**(5a 결정 h). 레거시 §3-3 등급은 기록용으로 여전히 매 틱 계산(runner.rs:10717-10726). S04 1.6.1 T2 쌍만 도달 (10-13: ⚠ 모순) |
| 9-3/9-4 | 스타터 HOT 칸 `STARTER_ENTRY` | KR·US 모두: `hot_set.rs:18, 225-227, 442-446`, `runner.rs:7286-7299` demand_hints(starter = plans_starter ∧ takes_starter), `stock-feed/src/alloc.rs:22-31, 138-150`(rank 4) | △ 부분 | 중 | 10-13 의 "US 만" **해소**. **새 잔여**: SCENARIO_READY 인 T2 후보 **전부**가 거리 무관 rank 4 — 할당기는 순위 먼저·긴급도 나중(alloc.rs:22-23)이라 띠 밖 먼 T2 가 E 근처 PULL·RET·REV 후보(rank 5)를 40칸에서 밀어냄 → §9-4 근접 순과 충돌. 실측 없음 (10-13: △) |
| 9-4 | 칸 배정 보유>주문대기>진입대기>STARTER>근접>화면 | `alloc.rs:22-31, 138-150` DemandReason::rank (+ SETUP_WATCH 7) | **OK** | 하 | |
| 9-4 | 근접(가격−E 거리) 순 HOT 우선순위 | `hot_demand.rs:160-203` urgency = tier → 근접(ATR 천분율) → 자본 순위, 히스테리시스 0.05 ATR; 거리 = 가장 신선한 M1 종가 `hot_set.rs:457-499`; 테이프도 같은 순서 `stock-stream/src/collector.rs:2443` tape_targets | **OK** | 중 | 10-13 의 "2단 띠·같은 띠 안 자본 순위가 거리보다 먼저" **해소**(연속 근접 우선). 같은 rank 안에서만 작동 — rank 4 STARTER 과다 점유는 위 행 |
| 9-4 | 테이프 수용량 ≈400종목/분 | `tape.rs:210-230, 1210-1300`(머리 → 꼬리(덜 최근 순) → 첫 접촉 소급, 슬롯 표지 HEAD/TAIL/TAIL_WAIT); 둘째 키 테이프 `collector.rs:719-722, 1418-1420`(`--tape-keys`, 기본 1); 지연 원인 `lane_cause.rs`, `stock-stream/src/placement.rs:12-13` tape_age_ms | △ 부분 | 중 | 과주행은 해소(머리 매분·꼬리 몇 분마다). 키 하나면 머리 ≈ 37.5 s × 8 calls/s ≈ 300 + 꼬리 ≈ 60 — **계산값, 실측 아님**. `--tape-keys 2` 는 rust/·scripts/ 어디서도 설정 안 함, 운영 stockctl.toml ? (10-13: △) |

#### §8·§9 남은 구현 (재대조 2026-10-14, de)

| # | 행 § | 내용 | 파일/함수 | 크기 | 선행 | 결정 필요 |
|---|---|---|---|---|---|---|
| 1 | 8 (D·④) | 감시 목록 표지를 why_not 마커에서 분리: 시나리오 수명 동안 유지되는 watch 표지(후보 기록 또는 ScanRuntime 집합, 재기동 보존), 중간 wait 에도 보존, 모든 종결 경로(분류 만료·X 무효·close_candidate·타이머)에 `watch:DROPPED`, 재발화 시 `watch_promoted_on_rescore`; 스타터 문턱 미달도 행 하나 | `scan.rs` entry_intent(:3683)·apply(:1446, :1491-1502)·Invalidate(:1504-1517)·watch_dropped(:1542); `runner.rs` :9830-9875; 시험 tests/scan.rs:1866 에 중간 wait 경로 추가 | M | 없음 | 아니오 |
| 2 | 8 (coverage) | ~~명세·결정 원장 정합~~ — 명세 §8 은 고침(리드 6e D10: 최신 결정 = 코드), 원장은 리드. 남은 것: 코드 문서 잔재(score.rs:7-9, 96-99, 1427-1431, 1440-1441; plan.rs:3077)의 "coverage < 0.5 is B" 문구 정리 | `score.rs`·`plan.rs` 문서 주석 | S | 없음 | 아니오(D10 결정됨) |
| 3 | 8 (배분) | 같은 틱의 트리거와 스타터를 한 등급 순서·한 중재로 | `runner.rs` plan_entries(:9702-9965) — `plan()`·`plan_starters` 요청 합쳐 arbitrate 한 번, 또는 plan_starters 를 트리거와 같은 정렬 키로 선행 | M | 없음 | 아니오 |
| 4 | 8 (재보정) | 재보정 실행부: n ≥ 100 셀의 제안 가중치(이동 상한 적용) 산출, `recalibration:` trial 행 기록기, 행별 확신도 표 코드화, 적용 = 새 SCORE_RULE + 패키지 판 | `surface_http/runtime/measure.rs`(:621-652) + 새 CLI/모듈, `score.rs` | M | Shadow 전방 n ≥ 100 셀 | 아니오 |
| 5 | 8 (US catalyst) | US `catalyst_today` 생산: SEC 8-K(sec·수신 영수증, SB-54 입력 재사용) 당일 중요 8-K → 1/0, 영수증이 그날을 못 덮으면 원인 코드 | `disclosure.rs` catalyst(:561-570, applies 분기), `runner.rs` :8515-8535, `score_geometry.rs` catalyst_today(:246-261) | M | 없음(SB-54 sec·receipts 는 미리보기에 있음) | 리드([U] 부호 규칙 — 8-K 항목만으로 양/음 판정 불가, "중요 8-K 존재 = 1" 로 둘지) |
| 6 | 9-1 (지연) | 호가 보류: 첫 트리거가 호가 30 s 초과·비 HEALTHY 로만 거절되면 truth hold 처럼 TRIGGERED 유지, pending_book 응답 뒤 재판정(상한 [U]), 넘으면 기존 거절 | `runner.rs` hold_for_truth(:4387-4479) 일반화, `plan.rs` 호가 게이트 코드 | M | 없음 | 아니오 |
| 7 | 9-2 (BRK-PB 주문) | BRK-PB 추격 상한 기준을 터치선(E + 0.5 ATR)으로 옮기거나 ATR 비례로 — scan chase_bp·plan limit_rule·스타터 띠 같이 | `plan.rs` SetupDraft::limit_rule(:1638-1643)/Prepared, `scan.rs` playbook_verdict chase_bp(:3155-3160), `playbook_entry.rs` chase_gate | S | 없음 | 리드: "BRK-PB 시장성 지정가 상한 = 피벗×1.03 유지 vs (E + 0.5 ATR)×1.03" |
| 8 | 9-2 (PULL T4 확인) | S06 1.2.0·S09 1.2.0 `can_trigger = "setup_fire AND NOT setup_hold"` + 컴파일러 검사(프로필 entry_hold ON 이면 가드가 setup_hold 를 읽어야 함) + 배포 세트·setup_priority 표 키·step o 기본 함께 | `strategies/packages/S06_*/1.2.0`, `S09_*/1.2.0`, `stock-strategy` 컴파일 검사(policy_params 프로필), `strategies/capital/setup_priority.v1.json`, `scripts/ops/deploy/*` | S | 없음 | 아니오 (패키지 toml 주석·본문 변경이 패키지 해시에 들어가는지는 미확인 — 새 판으로 처리) |
| 9 | 9-2 (기록만) | `playbook_entry::Verdict.records` 를 결정 행에: 발화 = draft.notes, 보류(`chase_exceeded`) = 대기 행 condition/마커 | `scan.rs` setup 슬롯(:2861-2888)·mom 슬롯(:3049-3057)·entry_intent(:3683-3694)·marked_wait | M | 없음 | 아니오 |
| 10 | 9-3/9-4 (STARTER_ENTRY) | STARTER_ENTRY 를 starter_band_bp 안(또는 1 ATR 안) T2 후보로 한정, 밖은 ENTRY_NEAR_CANDIDATE | `runner.rs` demand_hints(:7286-7299), `hot_set.rs`(:442-446) | S | 없음 | 리드(한정 기준 띠 vs 1 ATR) |
| 11 | 9-4 (테이프) · 9-1 | 둘째 키 테이프 `--tape-keys 2` 를 배포 [collector] 인자에 넣고, 첫 Shadow 세션에서 JUDGE_LAG·ENTRY_LATENCY·tape_slot/tape_age_ms 집계로 수용량·지연 실측 | `scripts/ops/deploy`(stockctl.toml [collector] 템플릿), 운영 stockctl.toml | S | 설치 | 아니오(키 사용은 결정 e 로 승인됨) |

집계(40행): OK 29 / △ 10 / ✗ 0 / ⚠ 1 / ? 0  — §8: OK 10·△ 4·⚠ 1, §9: OK 19·△ 6

### §10 사이징·자본

> 재대조 2026-10-14 (de, §10·§11·§14 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터 적음; 파일 이름만 쓴 `plan.rs`·`manage.rs`·`runner.rs` = `stock-host/src/composition/`). 코드 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)". 10-13 표의 ref(rel/c2/d5/cxl) 구분은 이 판에서 사라짐 — 전부 17b74ddd4 안.

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 10 | 수량 = ⌊base × risk_bp ÷ (10⁴ × (지정가 − H))⌋ | 단일 `plan.rs:3238`(`risk_budget` `:505`, `risk` `:3200`); 균등 사다리 `:3387`; 프로필 `:3524` size_profile_ladder; 스타터 `:5458`·`:5726`; 호출 `size` `:3055` ← `plan()` ← `runner.rs:9759` | **OK** | 하 | **base 의 뜻이 바뀜**: 이제 NAV(현금 + 예약 + 보유 평가액) — 아래 capital_base 행. 수량 1 미만 = `CapitalDeny`(`:3239-3244`) |
| 10 | 지정가 = 최악 체결가(1R 초과 금지) | `plan.rs:3169-3200`(`chase_limit` `:4420` → `limit.raw() > stop` 확인 → `risk = limit − stop`) | **OK** | 하 | 사다리 첫 주문은 E 휴식(`size_setup_ladder` head.price `:3486`) |
| 10 | risk_bp = 50 bp × 등급 단계 | `RISK_BUDGETS` `plan.rs:468`(`NAV_RISK_0P5PCT_V1` = 50) + `tiered(card, base)` `:4053` → `size_tiered` `:3141` | **OK** | 하 | A ×1.25 · B ×1 · C ×0.75(§8 표). D 는 진입 없음(`below_threshold` `:3083`) |
| 10 | 사다리 = L(NAV 4 %) × 등급, Σqᵢ(pᵢ−H) ≤ L | 프로필 `plan.rs:3142-3154` → `size_profile_ladder` `:3524`(`tiered(card, profile.loss_ppm())`); 균등 `:3155-3157` → `size_setup_ladder` `:3328`(`:3387` 1R = 50 bp × 단계); 선언 `strategies/packages/S03S…/1.2.0/strategy.toml:222-231`(PB-PULL T4 6쌍), `S06…/1.1.0:199-208`(C6), `S09…/1.1.0:202-`(D3), 배포 세트 `scripts/ops/deploy/deploy-20261006.ps1:226-228` | △ 부분 | 중 | **KR 은 해소, US 는 아님**: 프로필(4 % × 등급)이 KR 의 C2×2·C3·C4·D1·D2(S03S 1.2.0)·C6·D3 에 걸림. 그러나 `ladder_profile_markets = ["KR"]` 전부(`toml:223`·`:200`·`:203`) → **US 의 C4·D2·D3 는 균등 사다리 1R = 0.5 % × 단계**(KR 과 위험 예산 8배 차). 정민님 10-14 04:4x "KR 에 있는 건 US 에도 같은 깊이, 비대칭은 묻지 말고 메운다" → US 확대는 결정 질문이 아니라 채울 항목. **다른 절 교차 영향**: 프로필이 C2×2·D1(T4)에도 걸려 이 쌍들이 이제 사다리로 사이징 — §7-1 "나머지 단일"·§7-2 표(7절 담당이 판정) (10-13: △) |
| 10 | 감액 곱수(RR·등급·변동성·국면·과열·MacroDial·낙폭·연패) = 기록만 | `recorded_mult` `plan.rs:511`, 단일 `:3219-3235`, 사다리 `:3426-3436`; 문서 `:176-233`(`SIZE_MULT_RECORDED_ONLY` `:497`); 낙폭·연패 `None` `:1138-1140` | **OK** | 하 | 어느 곱수도 `risk_budget`(`:505`)에 안 들어감. 스프레드 > 50 bp·RR < 1.5 도 기록만(`:3246`, `RR_BELOW_FLOOR` `:501`) |
| 10 | 종목당 30 % 전 종목 | `NOTIONAL_CAP_PPM = 300_000` `plan.rs:532` → `PlanPolicy::v1` `:630`(`per_instrument_ppm`) → 단일 `:3274`, 사다리 `:3361`, 스타터 `:5486`·`:5727`; 불타기 `manage.rs:11917-11923`(프로필 lot 은 프로필 cap, 나머지 `per_instrument_cap_ppm`), 값 공급 `runner.rs:11865` | **OK** | 중 | 10-13 의 "rel 200_000" 불일치 **해소**(통합 후 300_000). 배포 설정이 덮어쓰지 않음(상수). 문서 잔재 1곳: `runner.rs:5554` "20 % ÷ 0.5 % = 40" (10-13: 완료(tonight base 포함)) |
| 10 | ADV 1 % | 단일 `plan.rs:3254-3272`(`ADV_PARTICIPATION_BP` `:521`), 사다리 `:3371-3384`, 스타터 `:5470`; 불타기 `manage.rs:11925-11930`(`adv_cap_qty`/`adv_absent`) | **OK** | 하 | ADV 없으면 클립 안 함 + `adv_absent`(`:5942-5944`) |
| 10 | 호가단위·가격제한 | 틱: `chase_limit` `plan.rs:4420`(틱 내림 + 상한가 클램프 `upper_limit` `:4484`); 띠: `runner.rs:7803` `price_band`(`kr_price_band` `stock-data/src/order_price.rs:219`) → 진입 `plan.rs:6030`, 관리 매도 `manage.rs:6699`, 불타기·다리·주 진입 `emit_add` `:10976`(호출 `:11264`·`:11564`·`:12015`) → `stock-host/src/service/durable/chain.rs:1034` `with_price_band` → preflight 검사 10 `stock-execution/src/preflight.rs:2007-2037` | **OK** | 중 | 10-13 의 "관리 매도·불타기는 띠 미전달" **해소**(D-5-BAND-MANAGE). 띠 모름 = 거부 없음 + `price_band_unknown:<cause>`(`plan.rs:4433-4448`, `manage.rs:4643-4654`). **보호 청산은 띠 검사 제외**(`preflight.rs:2015`) — 설계. US = 고정 상하한 없음(`NO_FIXED_LIMIT`). 하한가 고착 매도는 IN-0064 쪽(§11) (10-13: 완료(d5 통합 시)) |
| 10 | 현금 = 현금 − hard_reserved | `runner.rs:3171-3207` `spent`(이번 틱에 이미 계획한 매수를 현금→예약으로 옮김), 스냅샷 `plan.rs:763-770`, 호출 `runner.rs:9759`·`:10854` | **OK** | 하 | 한 틱 안 계좌별 누적(다른 계좌 현금 안 건드림). capital_base 는 이동으로 안 변함(현금 + 예약 합) |
| 10 | 손절폭 넓다고 수량 줄이지 않음 | 위험 예산 식만(`plan.rs:3238`); 폭 상한은 거절(`x_width_refusal`/8 %) | **OK** | 하 | 폭 상한 초과는 감액이 아니라 `STOP_TOO_WIDE` 거절(§7 소관) |
| 10 | 2·3차 다리 몫 미리 빼지 않음, 체결 때 가능한 수량만 | `plan.rs:131-132`(v1.15-b rule 3), 프로필 `cash: None` `:3608`; 다리 무장 때 `manage.rs` `cash_short`(`:12211`, 호출 `:11934` 부근)·조건부 청구 | **OK** | 하 | |
| 10 | 셋업별 동시 보유 상한 없음 | `plan.rs:148-155`·`:2285` `setup_cap_reached` 기록만(`DEFAULT_SETUP_CAP` `:1346`) | **OK** | 하 | 거절 경로 없음 — 표지만 |
| 10 | heat·일손실·상관 = 표시만 | 섹터·미결 한도 1,000,000 ppm 비구속 `plan.rs:630`; 표시: 낙폭 통계 `surface_http/runtime/attribution/kernel.rs:1806,1880`, `review.rs` | △ 부분 | 하 | **차단 없음은 확인**(낙폭·연패 `None` `plan.rs:1138`). 표시는 회고용 낙폭만 — 일손실·상관·heat 의 라이브 표시/경고 생산자는 못 찾음(§14 와 같은 공백) (10-13: OK) |
| 10 | KR·US 독립, Shadow 명목 ₩2,000만·$15,000, 모의 1억 | 계좌별 `PlanAccount`(`plan.rs:648`)·`AccountKey`, `spent` 계좌별 `runner.rs:3171`; 값 예시 `stock-host/src/shadow_config.rs:48,51`(설정 문서 예시 20,000,000 / 150,000,000@4) | △ 부분 | 하 | 구조는 독립. **금액은 배포 설정(트리 밖)이라 이번에도 못 읽음 → ?** |
| 10 | 용량 지표(ADV·호가 깊이에 깎인 비율) | `adv_cap_qty`·`ladder_order_capped`·`ladder_notional_capped` 기록(`plan.rs:3684`·`:5942`) — 비율 집계·호가 깊이 없음 | △ 부분 | 하 | 스펙 인정 공백. 집계 생산자·읽기 모델 없음 |
| 10 | capital_base 원가 기준 | `PlanAccount::from_view_marked` `plan.rs:721`(보유별 평가액 = 수량 × 마크, 마크 없으면 원가 + `CAPITAL_BASE_AT_COST:<종목>` `:754`); 마크 `runner.rs:8615` `marked_holdings`(정규장 = 최신 체결, 그 밖 = 공식 종가, 더 새로운 체결이면 그것); 호출 `runner.rs:9759`·`:10045`·`:10260`·`:10854`, 불타기 `:3041`·`:11864`; 데스크 `surface_http/runtime/truth.rs:282-284` | **OK** | 중 | 10-13 ✗ → **해소**. 스펙 문구 "capital_base 원가 기준" 은 이제 틀림 → "capital_base = 현금 + 예약 + 보유 평가액(NAV), 마크 없는 종목만 원가·표지". **남은 것**: (a) 오래된 장중 마크는 처리 안 함(`plan.rs:687-688` 문서 — §14 15분 stale 이 신규 위험을 막는다는 전제), (b) `PlanAccount::from_view`(전부 원가, `plan.rs:708`)의 호출처는 plan.rs 밖에 없음(Grep) — 반사실·데스크 계획도 `from_view_marked` 라 원가 base 와 갈라지는 곳 없음; (c) 평가이익이 base 를 키워 수량이 늘고 평가손이 줄임 — 의도(NAV 기준)이나 정민님 확인 문구 없음 (10-13: ✗ 공백) |

집계(16행): OK 12 · △ 4 · ✗ 0 · ⚠ 0 · ? 0  — 10-13 같은 16행: OK 10 · 완료(브랜치·tonight base) 2 · △ 3 · ✗ 1 · ⚠ 0 · ? 0 (KR·US 금액 값은 △ 비고에 ? 병기)

#### §10·§11·§14 남은 구현 (재대조 2026-10-14, de)

| # | 행 § | 내용 | 파일/함수 | 크기 | 선행 | 결정 필요 |
|---|---|---|---|---|---|---|
| 1 | 10 사다리 | US 에도 프로필 사다리(1:2:2, L = NAV 4 % × 등급)를 걸어 KR 과 위험 예산 8배 차를 없앰 — 새 패키지 판(또는 판 개정)에서 `ladder_profile_markets` 에 US 포함. 새 판이면 `setup_priority.v1.json` 의 `pm` 키·배포 세트·`l2_candidates` 키·`include_bytes!` 시험 기대값을 함께 | `strategies/packages/S03S_SWING_PULLBACK_BUY/…/strategy.toml:222-231`, `S06…/1.1.0:199-208`, `S09…/1.1.0:202-`; `strategies/capital/setup_priority.v1.json`; `scripts/ops/deploy/package-set.ps1`·`deploy-20261006.ps1:226-228`; (코드: `plan.rs` `size_tiered` `:3142` 는 시장 조건이 이미 `profile_for` 에 있어 변경 없음) | M | — (KR Shadow 실측 뒤 US 라는 옛 리드 결정 7 은 10-14 04:4x 지시로 대체됨) | 아니오 — 정민님 10-14 04:4x "KR 에 있는 것은 US 에도 같은 깊이, 비대칭은 묻지 말고 메운다". US 의 [U] 값(손절폭 상한 30 %·다리 TTL 20세션·알림 구간)은 Shadow 로 조정 |
| 2 | 10·11·14 문서 | 스펙·코드 문서 정정 묶음: (a) §7-1/§7-2 "나머지 단일"·"C3 만 프로필" → KR PB-PULL T4 전 쌍이 프로필(C2×2·D1 포함) (b) §10 `capital_base` = 현금 + 예약 + 보유 평가액(원가 폴백 표지 `CAPITAL_BASE_AT_COST`), 사다리 L 문구에 KR/US 구분(1번 뒤 통일) (c) §11 258·259줄 "지금 없음" 삭제(§18 #21·#22 닫기) + IN-0064 를 "거절된 보호 매도" 로 좁힘 + 데스크 KILL_RELEASE "킬 뒤엔 가능" (d) §14 해제 메커니즘(OS 인증 사람 명령·`RESUME_NEW_RISK` 별도)·범위 킬 한 줄 (e) 코드 문서 잔재 `runner.rs:5554` "20 % ÷ 0.5 % = 40" | `plan/impl/TRADING-PIPELINE.md` §7·§10·§11·§14·§18, `composition/runner.rs:5554` | S | — | 아니오 |
| 3 | 10 heat·일손실·상관 / 14 손실 한도 | 라이브 일손실(실현 + 평가)·낙폭·섹터 heat·상관을 읽는 표시 읽기 모델 + 데스크 칸(차단 없음 유지). 경고는 임계가 정해지면 같은 읽기 모델에서 `raise_fault` | `surface_http/runtime/`(새 reader; 입력 `composition/nav_history.rs`·`runtime/attribution/kernel.rs` 낙폭), `observability.rs`(경고 시) | M | NAV 시계열(있음) | 예 — "일손실·낙폭 경고를 몇 % 부터 띄울지(표시만이면 임계 없이 값만 보여줌)" |
| 4 | 10 용량 지표 | ADV·호가 깊이에 깎인 비율 집계(진입별 `adv_cap_qty`/`ladder_order_capped`/`ladder_notional_capped` 기록을 읽어 비율) + 호가 깊이(5호가 합) 기록 | `surface_http/runtime/measure.rs`(집계 읽기), `composition/plan.rs:3684,5942`(기록 쪽은 있음) | M | 5호가 합 읽기 소비자(현재 0) | 아니오 |
| 5 | 10 KR·US 금액 | 배포 설정 값 확인: Shadow `opening_cash` KR ₩20,000,000·US $15,000, 모의 1억 — 운영 PC 파일 읽기(코드 변경 아님; 값이 다르면 정민님께 보고) | `C:\stock\deploy\shadow_config.json`, `C:\stock\etc\deploy.toml`(리드가 확인) | S | — | 아니오 |
| 6 | 11 토스 S5 | 실계좌 토스 주문 venue(Live 승격 게이트 뒤) — 별도 계획 항목 | 새 venue crate(`stock-broker-toss` 가칭) + `stock-execution` 사전검사·킬·멱등 재사용, `PLAN/LIVE.md` | L | Live 승격 게이트(`plan/LIVE.md`) | 예 — "토스 주문 API 활성화·Live 승격 승인(AGENTS §2)" |
| 7 | 11 신규(모의 truth 보류) | 모의 배치도 truth 낡음 거절을 보류·재판정하도록 `hold_for_truth` 를 계좌 종류와 무관하게 — 먼저 Shadow 가 보류 뒤 진입한 trigger 가 모의로 재주입되는 경로가 있는지 확인(없으면 모의 진입 누락) | `composition/runner.rs` `paper_entries` `:10308`·`hold_for_truth` `:4404`·분기 `:9812-9828` | S–M | 재주입 경로 확인(S) | 아니오 |
| 8 | 14 stale 30분 호출 | 허가의 `needs_operator`(또는 `STALE_ESCALATION` 보류가 계속될 때)를 사람 경보로 — `raise_fault` 새 핑거프린트(예 `execd.market_stale`) + 읽기 함수 | `observability.rs`(상수 + 읽기), `local.rs:1088` 근처 텔레메트리 루프, `execution.rs:229-241` 저장분 | S–M | — | 아니오 (스펙이 이미 "30분 호출") |
| 9 | 11 WP8·IN-0064 점검 | 첫 1시간 점검표에 `ENTRY_UNFILLED_CANCELLED` 취소 지연(발주→취소 요청)·`FAILED_TO_EXECUTE_PROTECTION` 건수 행 추가 — 10 s 하한 실측 | `scripts/ops/shadow_first_hour.ps1`(§5.4 행 추가) | S | — | 아니오 |

집계(48행: §10 16 · §11 23 · §14 9): **OK 40 · △ 7 · ✗ 1 · ⚠ 0 · ? 0** — 10-13 같은 41행: OK 29 · 완료/OK(브랜치·미빌드) 4 · △ 4 · ✗ 3 · ? 1; 지금 같은 41행: OK 34 · △ 6 · ✗ 1; 신규 7행(§11): OK 6 · △ 1. 남은 구현 9건(결정 필요 2건).

### 통합·기타 (판정 집계 밖)

| 항목 | 근거 | 판정 | 영향 | 비고 |
|---|---|---|---|---|
| 병합 기준 정합 | "tonight base" a0f02e424 ← bb7d76462 ← 4cb712d1d 는 c2 를 **20f3c507a 까지만** 포함(30 % 280347471·PM 1R·스윙 트레일·BRK-PB 표 채점 16c882d93 은 포함). c2-preinstall 은 그 뒤 6커밋(55704f7f2 실패 돌파, 19ba3a5b1 거래량 배수, 3800ffae0 US_8K, 355933e9e 등급 순서, 973b810e1 D 근거, 2663a5c11 BRK-PB 단계) | 위험 | 상 | d5 의 `plan.rs::after_breakout` 은 ready_at 판(16c882d93). 3-way 병합이면 c2 판이 이기지만 같은 파일 인접 구역(upper_limit_record ↔ card/threshold, `size_starter*`)을 양쪽이 바꿈 → 통합 후 `after_breakout`·`below_threshold`·`price_band` 셋이 모두 남았는지 확인 필요. 2663a5c11 은 위 BRK-PB 회귀를 들여오므로 stock-data 수정과 같이 들어가야 함 |
| af 행동 변화 | 46d737da0 CONFLUENCE PER_TF 폭, cea5095fc 매물대 읽기 | 조건부 | 중 | X 띠 규칙·다리·`next_resistance_r` 입력이 바뀜(커밋 메시지 "a behaviour change"). "리드 승인 시" 묶음 |
| 02-preinstall·sb50cxl·ec-sb52 | diff 확인 | 영향 없음 | — | §7–§10 수량·트리거·점수 불변 |

---

### 판단 지연 경로 — "지지선 닿은 뒤 언제 판정되나" (코드 사실 + 계산, 실측 아님)

1. **봉의 출처**: 러너의 KR 분봉 레인은 수집기 REST 분봉 테이프(`bars_rest`)만 읽음(`stock-stream/src/tape.rs:14-25`, the lanes read it alone). 소켓 S1 은 체결가(mark)와 호가용.
2. **테이프 순서**: 수요(보유>주문>진입대기>STARTER>근접>화면) 순, 같은 순위 안은 tier→1 ATR 띠→자본 순위→거리(`collector.rs:2288-2341`). 클라이언트당 8 calls/s(`rest.rs:53`). 분이 끝난 뒤 1 s settle(`tape.rs:188`).
3. **러너 도착**: LakeWriter 커밋 5 s 주기 → tail probe 1 s(`lake_tail.rs:121-131`) → 루프 50 ms(`local.rs:27`).
4. **판정**: scan 이 그 분봉 view 에서 가격 조건 판정(PB-BRK: M1 종가 > E, PB-PULL T4: 무장 즉시 E 휴식 지정가). 확인형(PULL T3/5/6·BRK-PB·RET·REV)은 **M5 완료**가 필요.
5. **사이징 가능 조건**: 호가 ≤ 30 s(`quote_max_age_ns`). 소켓 밖 종목은 M15 경계 REST 호가뿐 → 첫 트리거 `DATA_NOT_READY` → PENDING_ENTRY 로 바뀌어 pending_book 이 수 초 간격 호가 폴(`tape.rs:131-135`) → **다음 분** 재트리거.
6. **합계(추정)**: 소켓 보유 + 테이프 상단 ≈ 분 종료 후 수 초~십수 초. 소켓 밖 ≈ 1~2분. 확인형은 +최대 5분. 수요 1,691 이면 테이프 한 바퀴 ≈ 3.5분(1,691 ÷ 480) — 꼬리 종목은 분봉 자체가 늦음. US 는 M15(최대 15분).
7. 이 경로의 시각을 숫자로 남기는 지연 지표는 없음(§9-1 지연 3시각 행).

### 스펙 오류(코드 사실과 다른 명세 문구)

- §7-2 PB-BRK-PB "E = 돌파 띠 상단" → 코드 E = 피벗, 띠 상단(E+0.5 ATR)은 트리거 터치선(`playbook/mod.rs:106` 문서도 같은 오류).
- §7-1 X "D1 종가" 확인 → 코드는 KR 종가 단일가 창 최신 체결가 / US 15:55 ET 체결가.
- §7-1·§10 "사다리 = NAV 4 % × 등급" → C3 프로필만. C4·D2·D3 균등 사다리는 1R 0.5 %.
- §7-1 "체결 뒤 시간 규칙 없음" → 미체결 다리에 Horizon/20세션 만료.
- §8 "셋업·모멘텀 구분 없음" → 등급·점수까지만, 동점 처리는 셋업 우선.
- §9-3 스타터 조건 누락 → 실제는 레거시 등급 A·소스·소켓 체결·근접 밴드 AND.
- §9-4·§18-1 #3 "근접 우선순위 확인 필요/공백" → 이미 구현(거친 2단 + 자본 순위 우선).
- §9-2 PB-MOM "시장성 지정가 3 %" → 코드 주문은 Family 규칙(대개 1 %). 이것은 코드 버그 쪽.

### 문서화 안 된 코드 동작(영향 있는 것)

- PB-MOM 주문 상한 Family 의존(위).
- BRK-PB 트리거 커널의 ready_at 기준(위).
- 실패 돌파 청산의 세션 한정·재량 경로(위).
- 다리는 1 % 근접 때 발주(상시 휴식 아님), 미체결 다리 만료.
- TTL 기점 = 후보 생성.
- coverage < 0.5 → B 로 0.35 문턱 무력화 가능.
- 스타터 근접 밴드: 러너(Family 100 bp) 대 plan(셋업 300 bp) 불일치.
- D 거절 근거가 문자열 직렬화.

### 판정 집계 (§7–§10 표 행, 통합·기타 제외)

| 절 | 완료 | 부분 | 공백 | 모순 | 계 |
|---|---|---|---|---|---|
| §7 | 21 | 5 | 2 | 3 | 31 |
| §8 | 12 | 1 | 2 | 0 | 15 |
| §9 (결정 h 행 포함) | 17 | 6 | 0 | 2 | 25 |
| §10 | 12 | 3 | 1 | 0 | 16 |
| 계 | 62 | 15 | 5 | 5 | 87 |

"완료(tonight base 포함)"·"완료(d5 통합 시)"·"완료(현재 판)" 은 완료로 셈 — 해당 브랜치가 실제로 들어가야 완료다. rel 단독 기준이면 30 % 상한·가격띠는 부분.

### 영향 순 상위 공백 8

1. **PB-MOM 주문 지정가가 트리거 추격폭보다 좁음**(§9-2, 모순·상): 트리거 E×1.03, 지정가 Family 규칙 ⌊E×1.01⌋ — 배포 세트엔 Family 생산자가 없어 무조건. S11 진입이 시장 아래 휴식·실패 체결. `plan.rs:2899-2901` 대 `scan.rs:2973-2975` (c2).
2. **BRK-PB 라우팅 회귀**(§7-2/§9-2, 모순·상): c2 2663a5c11·16c882d93 은 감지 시각으로 BrkPb 를 고르지만 `playbook_entry.rs:228-238` 은 ready_at 이후 D1 만 돌파로 인정 → AfterBreakout 시나리오는 구조상 무장 불가, 개장 뒤 부착된 First 시나리오는 rel 보다 나빠짐. 오늘 설치 후보의 주력 돌파 플레이북 회귀이고 고칠 곳이 한 줄(검색 기점)이라 구조 공백보다 앞에 둠.
3. **존 기준 시나리오 개정 없음**(§7-3, 공백·상): 부착 뒤 개정 불가(`SCENARIO_ALREADY_ATTACHED`, scan.rs:551·594) — 승자 키우기와 BRK-PB 의 올바른 X/H 모두 막힘.
4. **판단 지연 경로**(§9-1, 부분·상): 소켓 밖 첫 트리거 호가 30 s 거부 → 1~2분, 확인형 +5분, 수요 1,691 시 테이프 한 바퀴 ≈3.5분(계산). 지연 지표 없음. US 는 M15(SB-47 러너 미포함).
5. **c2 후반 6커밋 통합 의존**(통합, 상): 30 % 는 tonight base 에 이미 포함. 실패 돌파·등급 순서·D 근거·거래량 배수·US_8K·BRK-PB 단계는 20f3c507a 뒤라 tonight base·d5 에 없음 — 병합 후 공존 확인 필요.
6. **스타터 AND 사슬**(§9-3, 모순·중): 레거시 등급 A·소스·소켓 체결·근접 밴드(밴드 값도 두 곳 불일치) — 결정 h·단일 점수와 충돌, 칸 우선순위는 US 만.
7. **실패 돌파 청산이 진입 세션 한정**(§7-2/§13, 부분·중): M1 390봉 보관 → 다음 날 실패는 X 종가 확인·H 까지 감. 재량 경로라 호가 불량·stale 시 보류.
8. **0.35 문턱 무력화 가능 + 사다리 위험 불일치**(§8·§10, 중): coverage<0.5 → B 로 점수 무관 진입; 사다리 L=4 % 는 C3 만, C4·D2·D3 는 0.5 %.

다음 순위: 미체결 다리 시간 만료(§7-1), PB-RET 확인 뒤 E 휴식 체결 가능성(§9-2), BRK-PB E 정의·고 ATR 추격 상한(§7-2), 지연 지표 부재(§9-1).

### 남은 불확실성

- 실데이터·Shadow 로그를 보지 않음: coverage 분포, 테이프 실제 사이클 길이, 첫 트리거 호가 거부 빈도는 미측정.
- REST 테이프가 키 2개에 어떻게 나뉘는지, 수요가 한도를 넘을 때의 사이클 처리 미확인.
- 러너 재기동 때 과거 세션 M1(REST 테이프) 재생 여부 미확인 → 실패 돌파 창 추정에 영향.
- MOM 종목에 다른 패키지 발굴로 F02 Family 가 붙어 있으면 300 bp 가 됨(드묾 추정) — Family 사실 분포 미확인.
- S11 US 발굴 경로(discovery.rs:1529 US 분기 존재) 미추적.
- 배포 설정(자본 금액, quote_max_age 실제 값)은 읽지 않음.
- 병합 실제 충돌 여부는 시험 병합 없이 diff 범위로만 판단.

---

# §11–§17 실행·보유관리·청산·킬·데스크·측정·KR/US

> 정본 = `plan/impl/TRADING-PIPELINE.md` v1(374줄, 전부 읽음). 코드 = 설치 후보 `C:\t\33-int` HEAD `ada257c59`(이하 **rel**) + 오늘 밤 대기 브랜치(`git show <ref>:<path>`로 읽음).
> 편집·cargo·env·data 읽기 없음. 실행한 검증 없음 — 판정은 모두 **코드 정적 읽기**다.

### 0. 참조 표기와 빌드 상태

| 약칭 | ref | 머리 | 빌드 상태(커밋 문구 기준) |
|---|---|---|---|
| rel | `ada257c59` (C:\t\33-int) | release 2026-10-13 | 설치 후보 |
| c2 | `c2-preinstall` | `2663a5c11` (rel 위 13커밋) | **fmt only, unbuilt** (0a848c287·4ff2f4a6d·55704f7f2·2663a5c11 등 문구) |
| d5 | `wk/2a-d5band` | `69ee1728b` (cxl·02pre·c2 일부를 품은 미리보기 병합 위) | 문구에 빌드 표기 없음 — 미확인 |
| cxl | `wk/2a-sb50cxl` | `04c769787` | "Unbuilt here" (66ee0b851) |
| ec | `wk/ec-sb52` | `352f94bf7` (SB-52 5/n) | 미확인 |
| st | `wk/02-starter` | `7fc51d7bb` (SB-47 STARTER_ENTRY 칸 순위) | 미확인 |
| 02pre | `wk/02-preinstall` | `7d42243a9` (SB-62b) | "Rust unbuilt" |
| af | `wk/af-preinstall` (지시의 `af-preinstall` 은 이 이름으로만 존재) | `b89e5a5c3` (CONFLUENCE·매물대, §5 범위) | 미확인 |

판정 어휘: **완료** · **완료(브랜치·미빌드)** = 대기 브랜치에만 있고 빌드 안 됨 · **부분** · **공백** · **모순**(스펙과 코드가 서로 다른 것을 말함 — 어느 쪽이 틀렸는지 비고에 적음) · **미확인**(이번에 확인 못 함, 개수에 따로 셈).
줄 번호: rel 은 `C:\t\33-int\...`, c2 는 `git show c2-preinstall:rust/stock-host/src/composition/manage.rs` 기준(rel 대비 약 +110줄 밀림).

---

### §11 사전검사·주문·실행

> 재대조 2026-10-14 (de, §10·§11·§14 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터; `execution/…`·`service/…`·`shadow_config.rs`·`local.rs`·`observability.rs` = `stock-host/src/`, `plan.rs`·`manage.rs`·`runner.rs` = `stock-host/src/composition/`). 코드 정적 읽기만. 10-13 표의 ref(rel/c2/d5/cxl/ec/st/02pre/af) 구분은 사라짐 — "(브랜치·미빌드)" 였던 행은 17b74ddd4 안에 들어와 있어 일반 OK. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)". 표 끝 "11 (신규)" 7행은 10-13 이후 들어왔거나 스펙 §11 이 새로 적은 것.

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 11 | broker write = execd 단독, 러너 = OrderIntent 만 | 러너 쪽 송신은 `ExecutionPlan`(OrderIntent 묶음)만: `plan.rs:6020`·`manage.rs:6689`(매도)·`:10962`(매수·다리); Grep: `composition/` 안 `stock_broker_kis` 참조 0, 브로커 crate 사용처 = `execution/{kis_venue,shadow_adapter,storage}.rs`·`cutover.rs`·`shadow_config.rs`(전부 execd 쪽) + `bin/kis-paper-one-name.rs`; execd 송신 직전 재검사 `execution/kill_source.rs:5-12` | **OK** | 상 | 별도 도구 `kis-paper-one-name`(`execution/paper_one_name.rs:1-6`)은 feature `kis-paper-order` 전용·릴리스 제외(`tests/paper_one_name_boundary.rs`) — 같은 preflight·킬을 재사용하는 모의 1주 시험 도구. 확인 범위 = Grep(rust/ 한정) 브로커 crate 참조 위치 + 송신 지점 3곳 |
| 11 | 데스크·LLM·스캐너 권한 0 | `surface_http/desk_pattern.rs:4`("display only, no order, no candidate"); 사람 명령 `stock-runtime/src/human.rs:316-360` `effect()`: 위험 증가 `Add`·`NewEntry`·`LiveEnable` 은 거절("risk-increasing and unsupported commands are disabled"), 킬 활성/해제·재개·드레인·정지만; 시험 `stock-host/tests/surface_command.rs:648`(킬 없을 때 KILL_RELEASE allowed=false)·`:975`(킬 뒤 true) | **OK** | 상 | 10-13 비고("데스크 KILL_RELEASE allowed=false")는 **불완전**: 킬이 걸린 뒤엔 데스크가 해제 명령(위험 증가 5축 증거 + OS 인증 actor)을 보낼 수 있음 — 주문 권한은 아님. **LLM**: LLM 관련 Rust 파일(`report/*`·`surface_http/{company_report,semantic,briefing,outlook,session_briefs,analysis/*}`)에 `ExecutionPlan`·`StrategyIntent`·`OrderIntent`·`open_entry`·`HumanCommand`·`drive_execution` 참조 0(Grep), Python 쪽 주문 문자열은 문서 속 `kis_minute.py:33` 하나뿐, 관리 모듈 문서가 "LLM 해석 채널은 입력이 아님"(`manage.rs:379`) — 정적 Grep 범위이며 실행 증명 아님 |
| 11 | preflight: 계좌 truth·세션·종목 상태·호가단위·매수가능·포지션 revision·호가 신선도 | `stock-execution/src/preflight.rs:31-55`(13검사 고정 순서), 호출 `service/durable/chain.rs:990-1060`(`preflight_answer` → `preflight_with_paper`·`with_price_band` `:1034`), Shadow `execution/shadow_adapter.rs:1491-1560`(`market_inputs`), 모의 `execution/kis_venue.rs:3193-3265`(`PaperPreflight`) | **OK** | 상 | 모름 = 거부(fail-closed), 보호 청산은 `Warn::ProtectiveOverride` 로 통과. 검사 10 `TICK_LOT` 이 가격띠 포함(`:50`) |
| 11 | preflight 가격띠(D-5: 지정가가 상·하한 밖이면 거부, 보호·시장가 제외) | `stock-execution/src/preflight.rs:2007-2037` `check_daily_limit`(`DenyReason::PriceOutsideDailyLimit` `:243`; 보호 청산·시장가·다른 scale 은 통과 `:2015-2019`); `stock-data/src/order_price.rs:219` `kr_price_band`; 계산 `runner.rs:7803` `price_band`; 진입 `plan.rs:6030`, 관리 매도 `manage.rs:6699`, 불타기·다리·주 진입 `emit_add` `:10976` | **OK** | 중 | 10-13 의 "관리 쪽 매도·불타기·다리는 띠를 안 실음" **해소**(D-5-BAND-MANAGE: 호출 3곳 모두 `band_of`). 띠 모름 = 거부 없음 + `price_band_unknown:<cause>` 기록. US 는 고정 상하한 없음(`NO_FIXED_LIMIT`). 보호 매도는 띠 검사 면제라 하한가 밖 가격으로도 나감 — 설계 (10-13: OK(브랜치·미빌드)) |
| 11 | idempotency(같은 결정 두 번 주문 금지) | `stock-execution/src/idempotency.rs:47-111,190`(`IdempotencyKey`·`for_replay`); 영속 `service/durable/chain.rs:126,153,206`(`idempotency_keys` 표); 단일 `engine_delivery_seq` `manage.rs:111-118` | **OK** | 상 | |
| 11 | venue: Shadow 반사실 체결 | `execution/shadow_adapter.rs:2427` `impl ExecutionAdapter for ShadowExecutionAdapter`(2702줄); 구동 `execution/driver.rs` `ExecdDriver::tick` | **OK** | 상 | |
| 11 | venue: PAPER = KIS 모의 | `execution/kis_venue.rs:956` `KisPaperVenue`·`:2805` `impl BrokerAdapter`·`:3193` `PaperPreflight`; 조립 `shadow_config.rs:2727-2762` `with_papers` → `driver.rs:1060` `with_paper_venue`; 전송 = `HostService::drive_broker_execution`(driver 문서 `:109-118`) | **OK** | 상 | 코드 경로 확인(정적). 모의 venue 는 `permits_paper_credentials` 일 때만 열림, 아니면 DISABLED + Shadow 계속(`local.rs:664-673`) — 가동 여부는 코드가 아니라 운영 단계 |
| 11 | venue: 실계좌 = 토스 S5 | 없음 — 토스 쪽은 읽기 전용(`surface_http/account_toss.rs`: 보유·손익 조회만) | ✗ 공백 | 하(지금) | 계획상 미구현·승인 경계(`PLAN/LIVE.md` 게이트 + 정민님 승인). 대조 대상 아님 |
| 11 | 주문 FSM INTENT→PREFLIGHT→SUBMITTED→ACK→PARTIAL→FILLED/CANCELLED/REJECTED/UNKNOWN_RECOVERY(+PENDING_CANCEL), UNKNOWN 재전송 금지 | `stock-domain/src/execution.rs:73-96`(11단어; `PendingCancel` `:114`·`UnknownRecovery` `:153`), preflight 검사 4 `RECONCILE_STATE`; 모의 보낼 수 있는 상태 `execution/driver.rs:998-1006` | **OK** | 상 | UNKNOWN_RECOVERY 의 취소 1회 예외는 SB-50-CXL 행 |
| 11 | 모의 = Shadow 와 같은 결정, 대회 종목(코스피200·코스닥150)만 | `execution/kis_venue.rs:355-358` `HANTOO_MTB_2026`(201 + 150)·`:378-440` `ContestUniverse`·`:483` `load_contest_universe`; 러너 `runner.rs:10308` `paper_entries`(같은 드래프트를 모의 계좌 뷰로 따로 계획) | **OK** | 중 | 모의 거울은 truth 보류가 없음 — 아래 "11 (신규)" 마지막 행 |
| 11 | 전송 스위치 = deploy.toml `[[paper]] submit`, env 무시 | `shadow_config.rs:849-880,959-965,1240-1247`(`KIS_PAPER_SUBMIT` 무시 경고 + `submit` 이 결정) | **OK** | 중 | 켜는 것은 운영 단계(코드 아님) |
| 11 | 정지: 보호 매도 살린 채, 취소 보낸 매수만 60 s 대기 | `service/drain_left.rs:39` `DRAIN_CANCEL_WINDOW_NS`, `service.rs:649,2333`(창 판정), 러너 `manage.rs:3822` `on_drain` ← `runner.rs:11240`(draining 틱마다); 남은 주문 `drain_left.rs:49,127-132` `DRAIN_CANCEL_TIMEOUT` 경보 문구·`:217-240` `DRAIN_LEFT_ADOPTED:n/m` | **OK** | 상 | 보호 매도는 건드리지 않음(`on_drain` 문서 `manage.rs:3811-3821`) |
| 11 | 재부팅 뒤 미체결 UNKNOWN → 일별주문 대조(5초) | Shadow `execution/driver.rs:339,346` `RECONCILE_INTERVAL_NS` 5 s·유효 15 s; 모의 `execution/kis_venue.rs:151` `DAILY_CCLD_REFRESH_NS` 5 s·`:1541` `check_working`·`:2176` `match_unknown` ← `driver.rs:2093`; 설정 `shadow_config.rs:326,861,965` `refresh_every_ms` | **OK** | 중 | 10-13 "driver 대조 루프 본문은 안 읽음" → 이번에 읽음: `driver.rs:1752-1830`(시장별 예산·커서)·`:2067-2093`. TRUTH_LAPSED 묶음은 아래 "11 (신규)" 행 |
| 11 | SB-50: 상태 모르는 매수 → 추가 매수만 막고 매도는 확정분까지 | `manage.rs:792` `UnknownBuy`·`:10578-10600` `add_gate`(`has_unknown_buy`)·`:11394`(재무장 금지); 모의 모르는 매도 에스컬레이션 `execution/kis_venue.rs:156-170,2176-2260`(`SELL_UNKNOWN_ESCALATED` 1분) | **OK** | 상 | 매도 허용분은 내구 장부 상한(`execution/runtime.rs` 매도 입장 — `LEDGER_BEHIND`) |
| 11 | SB-50-CXL: 청산 매도와 같은 틱에 미확인 다리 취소 | `manage.rs:2364-2376` `OrderTrack::at_venue`(UnknownRecovery 포함); `service/durable/tick.rs:1293-1310` 입장; `service/durable/chain.rs:110-119,1382-1392,2037,2537` 한 번만 보내는 `SENDING` 표지; `execution/driver.rs:998` | **OK** | 상 | execd 가 한 번 보내고 답은 적용 안 함(증거만). 17b74ddd4 안으로 들어옴 (10-13: OK(브랜치·미빌드)) |
| 11 | (스펙 누락→스펙 §11 에 올라옴) 시장성 지정가 미체결 잔량 N=10 s 뒤 취소 — STR-32 WP8 | `manage.rs:708` `ENTRY_UNFILLED_CANCEL_NS` 10 s; 기록 `:7350`(E 위로 쫓는 진입)·`:11576`(주 진입 발주); 판정 `:12376-12393` `resting_withdrawals` ← `on_clock` `:3707` ← `runner.rs:11204`(러너 틱마다); 취소 사유 `CancelReason::EntryUnfilledCancelled` `:1267`; 시험 `stock-host/tests/starter_ladder.rs:1543` | **OK** | 중 | 10-13 ✗ → **해소**. 부분 체결분은 lot 으로 남고 잔량만 취소(문서 `:550`). 10 s 는 하한 — 실제 취소 지연 = 러너 틱 주기 + execd 왕복(첫 1시간 실측으로 확인 필요, 미측정). 사다리 다리·불타기는 대상 아님(다리는 자체 만료). 스펙 §11 258줄 "지금 없음" 문구는 낡음 (10-13: ✗ 공백) |
| 11 (신규) | 보호 청산 물리적 불가(VI 단일가·상하한 고착) = FAILED_TO_EXECUTE_PROTECTION 기록 + 해제 첫 틱 재시도 (IN-0064) | `manage.rs:2549-2570` `ProtectionLock`(Halted·ViSinglePrice·LowerLimitLock); 락 판정 `:6214-6234` `context()`; 기록 `:6802-6870` `back_off`(락별 1회 `FailedToExecuteProtection` `:6840-6862`); 해제 `:6784-6797` `backoff_holds`(`context.lock.is_none()`); 호출 `:8137` | **OK** | 중 | 스펙 §11 259줄 "지금 없음" 낡음. **범위**: 기록은 보호 매도가 **거절**됐을 때만(사전검사·브로커 거절). 하한가 고착 매도가 접수 뒤 대기하는 경우는 거절이 아니므로 기록 없음(재시도도 불필요) — 스펙 문구를 "거절된 보호 매도"로 좁힐 것 |
| 11 (신규) | 재발행 백오프 축(D-7: 거절 원인 축이 풀리면 백오프 즉시 종료) | `manage.rs:2456-2500` `RefusalAxis`·`refusal_axis`; `:2504-2540` `same_for`·`releases`; `:6784` `backoff_holds`; 위반 `Breach` → `ProtectiveSellGateBreach` 에스컬레이션 `:6864-6880` | **OK** | 중 | 킬·모드 승인·매수가능은 보호 매도를 막지 않는다는 계약 위반을 사건으로 기록. `Stale`·`Breach`·`Other` 축은 날짜 바뀜/배수 대기만 |
| 11 (신규) | SB-48 3(b) 재시작이 남긴 UNKNOWN 주문을 브로커 잔고로 증명 / 못 하면 사람에게 | `execution/kis_venue.rs:176` `BALANCE_UNPROVEN`·`:2397-2500` `balance_verdict`(증명 조건 8개) ← `:2214` `match_unknown` ← `execution/driver.rs:2093`; 상태 `kis_venue.rs:2675,2747` → 파일 쓰기 `shadow_config.rs:4278-4283` `paper_venue_status.json` → 경보 `observability.rs:758-796` `paper_manual_intervention` ← `local.rs:1101-1111` | **OK** | 상 | 잔고가 증거가 아니면(알림 채널 불연속·다른 주문 진행·잔고 낡음) 기존 대기, 증거인데 설명 못 하면 `BALANCE_UNPROVEN` 즉시 사람 몫. 경보 소비자 = 텔레메트리 루프(핑거프린트 `execd.paper_manual_intervention`) |
| 11 (신규) | 드라이버 정지 경보 (execd 틱이 연속 실패) | `service.rs:363-380` `DriverStall`(연속 실패 수·시간으로 `stalled`) → 건강 파일 `snapshot.driver_stall` → `observability.rs:729-753` `execd_driver_stall` → `local.rs:1088-1097` `raise_fault(EXECD_DRIVER_STALLED)`; 스택 표시 `supervisor/stack.rs:325` | **OK** | 상 | 10-13 08:16~14:48 "execd 가 매 틱 실패, KR 진입 전부 TRUTH_LAPSED" 사건의 재발 방지 3종 중 하나(나머지 둘 = 아래 행) |
| 11 (신규) | 진입 truth 낡음(TRUTH_LAPSED) 묶음: 갱신 프레임 분할·시장별 대조 예산·러너 보류 | 분할: `service/durable/chain.rs:43-70` `renewal_batch`(64 KiB 프레임 안)·`:511-555` `send_renewals`(반분 재시도 최대 17 프레임, 못 가는 건 폐기 + 보고 → `driver.rs:1588`); 대조 순서: `driver.rs:354-376` `ReconcileTier`(Entry→Held→PendingOrder→Ready→Rest)·`:383` 틱당 16·`:351` 개장 10분 전 진입·`:1780-1821` 시장별 예산·커서; 러너: `runner.rs:1473-1478` `TRUTH_HOLD_NS` 30 s·`:4404` `hold_for_truth` | **OK** | 상 | **Shadow 배치만** 보류(`runner.rs:9828`). 보류가 30 s 넘으면 거절 행 + 해제(옛 동작). 모의 배치는 아래 마지막 행 |
| 11 (신규) | ⑦ 연장 세션 주문: 보호·손절은 연장 세션에서도, 모의는 불가 | `execution/extended_hours.rs:1-60` 창(KRX 애프터 16–20시·US 프리·애프터)·`window_at`; `execution/shadow_adapter.rs:1515-1520,1602-1616`(창 안에서만 열림·마감 = 창 끝); 관리 `manage.rs:10148` `ext_step`·`:10265-10290`(모의 `ExtSessionOrderUnsupported`·창 밖 보류); 게이트 `runner.rs:11877` `extended_orders: read.is_shadow()` | **OK** | 중 | Shadow 계좌만 연장 세션에 주문(반사실). 모의 = 다음 정규장 폴백, KR NXT = 미지원(`extended_hours.rs:17-19`). §13 표와 같은 사실 |
| 11 (신규) | 모의 배치의 truth 낡음 보류 재판정 | Shadow 분기만 `hold_for_truth`(`runner.rs:9828`); 모의 분기 `:9812` → `paper_entries` `:10308-10335` 는 `NO_TRADE` 노트만 남김 | △ 부분 | 하 | 모의 계좌는 같은 드래프트를 자기 뷰로 따로 계획(`runner.rs:9759` 계좌별 `plan()`)하는데 보류는 Shadow 에만 있음 → Shadow 가 보류(후보 TRIGGERED 유지)하는 동안 모의는 매 틱 재계획되나, Shadow 가 진입해 드래프트가 사라질 때(`CandidateMove::Ordered`) 모의 truth 가 낡은 틱이었다면 모의는 그 trigger 로 영영 진입하지 않음(정적 읽기, 실측 아님). 계좌별 truth 는 별개 |

집계(23행): OK 21 · △ 1 · ✗ 1 · ⚠ 0 · ? 0  — 10-13 같은 16행: OK 12 · OK(브랜치·미빌드) 2 · ✗ 2 · △ 0 · ⚠ 0 · ? 0; 17b74ddd4 기준 같은 16행: OK 15 · ✗ 1 · 신규 7행: OK 6 · △ 1. (데스크·LLM 행의 LLM 부분은 ? 로 비고에 병기, 개수는 OK 로 셈)

### §12 보유 관리 — 존 기준 시나리오 재생성

> 재대조 2026-10-14 (de, b6·c2 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터 적음). 코드 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)".

#### 12-1 상태 기계 표

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 (필요한 것) |
|---|---|---|---|---|---|
| 12-1 | 진입 직후: 계획 다리 유지, 손절 H 고정 | `manage.rs:7166-7168,7273`(open_lot: stop = 시나리오 H, `initial_stop` 고정), `:7198-7238`(PlannedLadder), `pm.rs:472-476`(스윙 트레일은 다리 다 찬 뒤만), ①·③.42 플레이북 lot 꺼짐(`manage.rs:9915-9916`, `policies/mod.rs:1019-1025`), 스타터 본진입 뒤에도 X-모델 다리 유지(`manage.rs:11613-11614`) | **OK** | 상 | 진입 직후 손절을 움직이는 것은 설계된 것만: 핵심 무효화 상향 B2·R2·M2(`manage.rs:5730-5741`, 정민님 ⑨)와 존 거부 상향(아래 거부 행 ⚠). 10-13 단서(①·③.42 가 X 종가 확인 전 청산)는 플레이북 lot 에서 해소 (10-13: OK(브랜치·미빌드)) |
| 12-1 | 다리 남음 + X 위 하락 = 정상 눌림, 다리 체결, 스윙 트레일 금지 | PULL: `pm.rs:184`(`breakeven_after_all_legs: true`) + `:472`(트레일 다리 대기). BRK: `pm.rs:195`(false) → 1R 본절, 그 아래 다리 `LADDER_UNDER_STOP` 폐기(`manage.rs:11198-11225`, stop·평단 기록). 보유 뒤 다리 시간 만료 없음(`:11162-11171`) | **OK** | 중 | 스펙 §12-1 표(274줄)가 "BRK = 다리 무관, 아래 다리 회수"를 적게 고쳐져 코드와 일치. 단 X 위 하락이 아니라 저항 접근 뒤 되밀림이면 존 거부가 다리 남은 채 조임(거부 행) (10-13: △ 부분) |
| 12-1 | +1R(다리 다 참) → 본절(평단+왕복), R = 고정 H 기준 | `manage.rs:5018-5030`(R = 평단 − `initial_stop`, playbook_risk), `pm.rs:181-215`(PULL 1R·다리 대기 / BRK 1R / MOM 없음), `:462-467`(평단 + `breakeven_cost_bps` 30 = 패키지 `ladder_breakeven_cost_bps`) | **OK** | 중 | 스펙 §12-1(274줄)이 플레이북 구분을 적도록 고쳐짐 — '다리 다 참'은 PULL 만. 존 돌파 H′ 는 `initial_stop` 을 안 움직여 1R·3R 문턱 불변 (10-13: △ 부분) |
| 12-1 | 위 저항 존 접근(존 ± 0.3 ATR, M15): 다음 revision 준비(돌파형/거부형) | 존 기계 `manage.rs:5210-5213`(`ZONE_APPROACH_ATR_PPM` = 0.3 D1 ATR), `zone_res1` `:5302-5340`(CONFLUENCE `res1_lo/hi/id/strength`, 첫 체결 뒤 게시분만, `res1_intraday_only` 제외), `zone_decide` `:5393-5402`(종가 ≥ 하단 − 0.3 ATR → Watch), 호출 `bar_step` `:9735-9785`, 생산자 `derive.rs:4250,4317-4355`(res<k>_* 키, 강도 scale 3) | **OK** | 상 | 감시는 트리거 TF 종가로 시작(S04 류 M15, S08·S11 M1). 감시 시작은 테이프 링크 없음 — 사이드카 `ZoneMemory.watch`·데스크 `zone.watch`(`surface_http/runtime.rs:1009-1080`)만. 존 판정이 읽은 CONFLUENCE 사실 id 가 read 에 안 들어감(근거 기록 행) (10-13: ✗ 공백) |
| 12-1 | 저항 돌파(M15 종가 > 존 상단, M5 확인) → 불타기(직전 × 0.5, 30 %), 새 X = 넘은 존 하단, 새 H = X − 쿠션, stop ≥ 직전 | `zone_decide` `:5365-5373`(감시 중 새 M15 봉 종가 > 상단 ∧ 세션 RVOL ≥ `anticipatory_rvol_min` 1.5 = Breakout), `zone_step` `:5500-5531`: rev + 1, X′ = max(X, ⌊하단 × (1 − b)⌋) → `entry_structure_lo` 에 씀, H′ = X′ − 진입 쿠션 → `PM_ZONE_BREAKOUT` 상향 제안, 남은 다리 회수 `LEGS_WITHDRAWN_ON_ZONE_BREAKOUT`(`:5749-5771`), 불타기 요청 `PM_ADD_ZONE_BREAKOUT`(`:5560-5575`); M5 종가 > 상단은 기록만(`zone_m5_close_over_hi`). 추가 = `ladder.rs:232-244`(stop ≥ 평단·× 0.5·1R 안 투영 stop) → `pyramid_step` `manage.rs:11871-12039`(종목 30 %·ADV·현금·`add_gate`) | △ 부분 | 상 | 확인 = RVOL 하나(스펙 276줄이 결정 h 로 "M5 → RVOL, M5 기록만"으로 바뀜 — 목표 문구의 'M5 확인'은 옛 문구). **불타기가 돌파 바에 못 나감**: walk_ladder 가 상향을 먼저 내고 반환(`policies/mod.rs:1038-1047`) → 돌파 바엔 H′ 상향이 늘 먼저, 불타기는 빨라야 다음 M15 봉이고 그 뒤에도 더 높은 상향(M15 스윙 저점 등)이 나오는 바마다 다시 밀림, 그사이 종가 ≤ 넘은 존 하단이면 요청 소멸(`:5560-5575`). stop < 평단이면 대기. on_bar 경유 통합 시험 없음(단위 시험 `manage.rs:13746-13863`만) (10-13: ✗ 공백) |
| 12-1 | 저항 거부(M15 종가 < 존 하단 − 버퍼) → 트레일을 M15 스윙 저점으로 조임 | `zone_decide` `:5374-5378`(감시 중 새 M15 종가 < 하단 × (1 − b) = Reject), `zone_step` `:5532-5551`: 강도 ≥ 4.159(`ZONE_TP_MIN_STRENGTH_MILLI` `:5412`) ∧ 종가 > 평단 → 전량 익절 `PM_TP_ZONE_REJECT`(`bar_step` `:9768-9784` → `early_exit` 재량 열), 강한 존 ∧ 평단 아래 → 아무것도 안 함, 약한 존·강도 없음 → 첫 체결 뒤 최신 확정 M15 스윙 저점으로 `PM_ZONE_REJECT` 상향 | ⚠ 모순 | 상 | 정민님 ①(강한 저항 거부 = 전량 익절)은 반영. 남은 모순 셋: (a) **다리 남은 채 작동** — 스펙 281줄 "존 기계 시작 = 모든 다리 체결 ∨ res1 돌파"와 달리 거부 분기에 다리 조건 없음 → 약한 존 거부가 M15 스윙 저점으로 조여 남은 다리를 `LADDER_UNDER_STOP` 로 지움('다리 남음 = 스윙 트레일 금지'와 충돌), 강한 존이면 다리 계획째 전량 매도. (b) **터치 요건 없음** — 감시는 하단 − 0.3 ATR 접근만으로 시작, 다음 새 M15 종가 < 하단 × (1 − b) 면 존에 한 번도 닿지 않아도 거부(단위 시험 `:13759,13785-13796`: 하단 10,500, 10,450 에서 감시 → 10,400 거부). 정민님 원문 "저항선 닿고 하락"·17:0x 적용문 "(존 터치 뒤 …)"과 리드 6e 01:3x 확정 "존 터치가 아니라 감시 중 존의 확인된 거부"가 서로 다름. (c) **익절이 게이트에 보류되면 사라짐** — 거부 때 `watch` 를 지운 뒤(`:5533`) `early_exit` 가 TRUTH_NOT_FRESH·STALE·QUOTE·EXIT_WORKING 등으로 보류하면(`:12771-12792`) 다음 바에 재시도 없음(EXIT_BY_AVG 의 `x_exit` 같은 결정 보존 없음) (10-13: △ 부분) |
| 12-1 | 새 지지(넘은 옛 저항) 되돌림 + M5 되찾기 → 재진입 불타기(BRK-PB 형) | `zone_decide` `:5381-5392`(넘은 존·미재시험, M5 저가가 상단 + 0.3 ATR 도달 뒤 `confirm::reclaim` 이 최신 봉에서 확정 = Retest), `band_reclaim` `:5776-5794`, M5 = M1 레인 롤업(`:5461-5465`), `zone_step` `:5552-5557` → `PM_ADD_ZONE_RETEST` 요청 | **OK** | 상 | 넘은 존당 1회. M1 레인 필요(KR = price_tf M1 패키지, US = SB-47 소켓 롤업 종목만 — 없으면 원인 표지 없이 미발화). 다음 저항을 감시 중이면 감시 분기가 먼저 반환해 재시험을 못 봄(`:5365-5380`). 불타기 실행은 돌파 행과 같은 '상향 우선' 지연을 받음(같은 바에 변형 상향이 있을 때) (10-13: ✗ 공백) |
| 12-1 | 구조 진행 +3R → D1 EMA10(BRK)/EMA21(PULL) | `pm.rs:186-187`(PULL `switch_r_ppm: None` = 본절 서는 순간 EMA21), `:197-198`(BRK 3R → EMA10), `:451-471` | **OK** | 중 | 스펙 §12-1(279줄)이 STR-32 §2 대로 고쳐짐("EMA21(PULL, 1R 본절 즉시)") → 일치. 존·무효화 상향이 더 높으면 그것이 대신 제안됨(`manage.rs:5576-5583,5730-5741`) (10-13: ⚠ 모순(스펙 오류)) |
| 12-1 | 새 지지 이탈(D1 종가 < X) → EXIT_BY_AVG | 존 돌파가 X′ 를 `entry_structure_lo` 에 씀(`manage.rs:5516`), 종가 판정이 그 값을 읽음(`close_confirm_step` `:12988-13009` → `x_confirm_step` `:13190`, `exit_by_avg` `:13124-13130`) | **OK** | 상 | X 는 올리기만(max). 진입 X 원본은 사이드카에서 덮여 사라짐(시나리오 핀·테이프에만) — 귀속에서 '진입 X 대비'가 필요하면 따로 보관(하) (10-13: △ 부분) |
| 12-1 | 손절선 raise-only | `policies/mod.rs:1038-1047`(제안 < 현재가 ∧ 정렬 뒤 > 현 stop 일 때만), reducer 불변식, 존·무효화 제안도 같은 문(`manage.rs:5576-5583,5730-5741`) | **OK** | 상 | |
| 12-1 | 계획 밖 물타기 금지 | `ladder.rs:240-242`(플레이북 불타기 stop ≥ 평단), `:202-204`(구조 불타기), 다리는 계획분만·X10 바닥 = 현재 X(`manage.rs:11226-11254`) | **OK** | 상 | |
| 12-1 | 보유 시간 청산·고정 익절 없음 | 배포 패키지 `exit_policy.priority_order`(TIME_STOP·TP 없음, 예 `strategies/packages/S04_SWING_BREAKOUT/1.6.1/strategy.toml:245-254`), `walk_ladder` `policies/mod.rs:1007-1097`, 보유 뒤 다리 시간 만료 없음(`manage.rs:11162-11171`) | **OK** | 상 | `PM_TP_ZONE_REJECT` 는 고정선이 아니라 강한 저항 거부 사건(§19 ①). ③.42 는 플레이북 lot 에서 꺼짐 |
| 12-1 | 존이 바뀔 때마다 근거(존·근거·사유 PM_*) 기록, 데스크 "손절 상향 사유" | 상향 PM 링크 `pm_reason_<code>`·`pm_level` + 존 상향이면 `zone_rev/zone_lo/zone_hi/zone_x/zone_m5_close_over_hi`(`manage.rs:10061-10103`), 코드 12종 `pm.rs:395-408`, 데스크 근거 `surface_http/runtime/evidence.rs:712-757`, 보유 행 `scenario_revision_now`·`zone{rev,x,h,support,watch,last,…}`(`surface_http/runtime.rs:1009-1080`) | △ 부분 | 중 | 상향이 실제로 나간 사건만 테이프에 남음: 감시 시작, 상향 없는 돌파(H′ ≤ 현 stop), 평단 아래 강한 거부, 재시험은 사이드카 마지막 상태로만(이력 없음). `SCENARIO_REVISION` 링크 없음(12-D 8). 존 판정이 읽은 CONFLUENCE 사실 id 를 read 에 안 넣음(`:9756` read = 트리거 봉·스윙 사실) → 재생 지문에 존 근거 빠짐. 불타기 사유 표지가 접두를 두 번 붙임(`:11994` `pm_add_` + 코드 `PM_ADD_*` → `pm_add_pm_add_zone_breakout`), 데스크 reader 없음(grep 0) |

#### 12-2 현재 서술 대조

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 12-2 | 플레이북별 추가 트리거(MOM 신고가, BRK 눌림 되찾기) — "오늘 묶음 목표(c2 item 5)" | `manage.rs:5089-5124`(PULL `pullback_high_break` `:5175-5194` + RVOL, MOM `new_high_close` `:5198-5208` + RVOL, BRK `breakout_pullback_reclaim` `:5801-5818`), `policies/mod.rs:1070-1076` → `ladder.rs:232-244` → `pyramid_step`; 표지 `pm_add_<code>`(`manage.rs:11992-11997`) | △ 부분 | 상 | 코드·러너 경로 있음. 남은 것: BRK 되찾기는 `breakout` 표지가 있는 PB-BRK(·BRK-PB) lot 만(`manage.rs:7337-7347`) → 같은 PM-BRK 변형인 PB-RET·PB-EVT·지지 개정 lot 은 변형 불타기 없음(존 불타기만). MOM 은 본절이 없어 stop ≥ 평단을 M3 트레일·존 상향으로만 넘음. 존 불타기와 같은 '상향 우선' 지연 (10-13: ✗ 공백) |
| 12-2 | 불타기 상한 — 스펙 상태기계는 존마다 불타기 | `pm.rs:188,199,210`(`max_adds: 3` 전 변형, `PM_RULE` `.4` `:65`), 변형·존 불타기가 같은 `adds_taken` 을 셈(`manage.rs:5491,5561`), reducer 상한 3 | **OK** | 상 | 스펙 281줄 "존 불타기 최대 3회"와 일치(변형 불타기 포함 합계 3회). 스펙 표기 `PM_RULE .3` → 지금 `.4`(⑨ 추가) (10-13: ⚠ 모순) |
| 12-2 | PB-MOM 마감 뒤 "그날 구조 저점을 H 로" 스윙 관리(STR-32 §2) | `manage.rs:5031-5038`(첫 세션 다음 날부터 트레일 TF 만 M3 → M15), `pm.rs:146-151,203-215` | △ 부분 | 중 | H 재설정 없음 그대로. `pm.rs:28-30` 모듈 문서는 "the day's structure low as its hard stop"이라 적음 — 코드에 없는 동작(문서 오류). S11 데이터 계약에 M15 가 없어 M15 봉은 활성 세트 레인 용량(`runner.rs:3533-3541`)에 기댐 — S11 단독 종목 공급은 ? 미확인 |
| 12-2 | PB-EVT → PM-BRK(pm.rs `variant_of(Evt)=Brk`) | `rust/stock-strategy/src/playbook/mod.rs:136-151`(`EVT_PLAYBOOK_PM_PACKAGES` S07·S08 1.1.0), `manage.rs:2268-2272`(load → `playbooks`), 배포 세트에 S07·S08 @1.1.0 | **OK** | 중 | 1.0.0 lot 은 V4 사다리 유지(새 trial). EVT lot 은 변형 불타기 없음(위 행)·핵심 무효화 E2(F2 만) (10-13: ⚠ 모순) |
| 12-2 | US 보유 관리 같은 깊이(§0-4) | `manage.rs:9708-9713`(SB-75: 플레이북 lot 이면 US 도 ⑥.5 켬), US VI = `NotApplicable`(`runner.rs:1250`)라 `add_gate` 통과, 연장 세션 US_PRE/US_AFTER(`manage.rs:10121-10128`), 존 기계·무효화·PM 변형은 시장 구분 없음 | △ 부분 | 상 | 남은 차이: US block 공시 청산 없음(`composition/disclosure.rs:40-44,67-70` KR 전용). M1 의존 판정(존 재시험 M5·실패 돌파 돌파봉 `manage.rs:5854`·MOM M3)은 SB-47 소켓 롤업 종목만 — 소켓 밖 US 종목은 원인 표지 없이 미판정 (10-13: ⚠ 모순) |
| 12-2 | 존 기준 시나리오 재생성 없음(스펙 자인) | 존 기계 = host `zone_decide`/`zone_step`(`manage.rs:5210-5586`), 사이드카 `ManageMemory.zone`(`:2738-2744`), ⑥.6 칸은 여전히 `RESCENARIO_NOT_READY`(`policies/mod.rs:30,48-52,115-122,943`), 시험이 'RESCENARIO 는 rung 아님' 고정(`manage.rs:13723-13726`) | △ 부분 | 상 | 개정 = X·H 상향 + 다리 회수 + 불타기 요청까지. 남은 것: 스펙 §7-3 의 '새 E·새 다리'는 안 만듦(개정 뒤 계획 다리 0), 개정 이력이 테이프 `SCENARIO_REVISION` 사슬로 안 남음, 거부 행 ⚠. 스펙 §12-2(288줄 "재생성 없음")·`manage.rs:567-570` 모듈 문서("⑥.6 re-scenario NOT_READY")가 현재와 다름 (10-13: ✗ 공백) |

**12-2 현재 서술(코드 기준, 스펙 §12-2 286–288줄을 대신할 문단).** 배포 9패키지 전부 플레이북 PM. PM 변형: 본절 1R(R = 평단 − `initial_stop`, 고정 H). PULL 은 다리 다 찬 뒤 본절·M15 스윙 트레일, 본절 서는 순간 D1 EMA21. BRK 는 다리 무관 1R 본절(아래 다리 `LADDER_UNDER_STOP`)·M15 트레일(다리 다 찬 뒤)·3R 부터 EMA10. MOM 은 본절 없음, 첫 세션 M3 → 다음 날부터 M15 트레일(H 재설정 없음). 불타기 = 변형 트리거(PULL 눌림 고점 돌파 + RVOL, BRK 돌파 띠 되찾기 — PB-BRK lot 만, MOM 신고가 + RVOL) + 존 불타기(돌파·재시험), 변형·존 합계 3회(PM_RULE .4), stop ≥ 평단, 직전 × 0.5, 종목 30 %, 1R 안, KR·US 모두(SB-75, 플레이북 lot). 존 기계(SB-74 B, host): 첫 체결 뒤 게시된 CONFLUENCE res1 에 0.3 D1 ATR 안 접근 = 감시 → 돌파(새 M15 종가 > 상단 + 세션 RVOL ≥ 1.5) = 개정 rev + 1·X′ = 존 하단 × (1 − b)·H′ = X′ − 진입 쿠션·남은 다리 회수·불타기 요청 / 거부(새 M15 종가 < 하단 × (1 − b)) = 강한 존(≥ 4.159) 평단 위 전량 익절·약한 존 M15 스윙 저점 조임 / 재시험(M5 되찾기) = 불타기 요청. 핵심 무효화(⑨, 플레이북별 상향·다리 회수·기록)가 ①·③.42 를 대체. 연장 세션 이탈(⑦) 청산. 개정은 사이드카와 상향 PM 링크 숫자로만 남고, ⑥.6 칸·`SCENARIO_REVISION` 사슬·개정 뒤 새 다리는 없다.

#### 12-D 최소 구현 설계 — 보유 중 존 단위 시나리오 개정 (현재 코드 기준으로 고침)

**상태: 핵심 경로 구현됨(SB-74 B, `manage.rs:5210-5586` + `bar_step` `:9735-9785`).** 아래는 10-13 설계 9항 각각이 코드에서 어떻게 됐는지와 남은 차이다.

1. **커널** — 설계: ⑥.6 칸(stock-position) 순수 함수. 코드: host 안 `zone_decide`(순수, `:5354-5403`) + `zone_step`(상태·효과, `:5445-5586`). 정책 평가 **앞에서** PM 변형의 상향 제안(`PlaybookStop.proposal`)과 불타기 트리거(`add_trigger`)를 덮어쓰는 방식이라 ⑥.6 칸은 그대로 `NOT_READY`. 출력 = Watch/Breakout/Reject/Retest(설계의 Approach/Break/Reject/Reclaim). 거래량은 돌파의 확인 하나(RVOL ≥ `anticipatory_rvol_min`, 결정 h 와 스펙 276줄), M5 는 기록만. walk 순서는 **상향 우선**(`policies/mod.rs:1038-1047`) — 설계가 열어 둔 '상향과 추가를 한 결정으로'는 채택 안 됨 → 돌파 불타기는 다음 바 이후(12-1 돌파 행).
2. **입력(PIT)** — `zone_res1`: CONFLUENCE `res1` 하나, `occurred_at_ns > 첫 체결`·`available ≤ now`·actionable 품질, `res1_intraday_only` 제외(`:5302-5340`). M15 = `readable_bars`(`:5822-5838`), M5 = M1 레인 5분 롤업. 차이: (a) 사실 event id 를 read 에 넣지 않음(설계 2 위반 — 재생 지문에 존 근거 없음), (b) M5·M1 이 없을 때 `UNJUDGEABLE` 원인 기록 없이 조용히 미발화.
3. **사이드카** — `ZoneMemory{rev, cushion, watch, broken, retested, pending_add, adds_at_pending, last_m15_end_ns, last, m5_close_over_hi}`(`:5215-5244`), `serde(default, skip_serializing_if)` + `deny_unknown_fields`, 되돌림 주의 문서(`:2738-2744`). 설계대로.
4. **X·H** — 설계: 원본 보존 + `current_x()`. 코드: `entry_structure_lo` 를 X′ 로 **덮어씀**(`:5516`) → X 를 읽는 모든 곳(종가 판정 `:12988`, `invalid_step` 의 `x` `:5688`, X10 바닥 `:11231-11234`, 데스크 `x`)이 자동으로 새 X. X 는 max 로 올리기만. 진입 X 원본은 사이드카에서 사라짐. H′ = `Rule::StructureBreakeven` + 사유 `PM_ZONE_BREAKOUT`, 쿠션 = 진입 때 X − H(`:5476`).
5. **R 기준** — `initial_stop` 불변, PM 1R·3R 문턱이 거기 고정(`:5018-5030`). 설계대로.
6. **다리** — 설계: 개정은 다리 다 찬 뒤 또는 다리 없는 lot 에서만. 스펙(281줄, 리드 승인): 시작 = 다리 다 참 ∨ res1 돌파(돌파 때 다리 회수). 코드: 돌파는 다리를 회수하고 시작(일치), **거부는 다리 조건 없이 작동**(12-1 거부 행 ⚠ a).
7. **불타기 상한** — 사건당 요청 하나(`pending_add` + `adds_at_pending`, 요청 뒤 추가 1회 또는 종가 ≤ 넘은 존 하단이면 소멸), 합계 3(PM_RULE .3 → .4). 크기 × 0.5, 종목 30 %(`pyramid_step` `:11910-11924`), 투영 stop = new_avg − 1R/new_qty. US 는 SB-75 로 플레이북 lot 불타기 켬(`:9708-9713`).
8. **사슬** — 개정 번호는 사이드카 `ZoneMemory.rev`(진입 핀 rev 에서 + 1)와 상향 PM 링크 숫자 `zone_rev` 에만. `SCENARIO_REVISION` 링크·parent 사슬 없음. `CandidateRegistry`·`PositionPin` 무변경(설계대로). 데스크 = `scenario_revision_now`·`scenario_revision_now_basis`(ZONE_MACHINE/ENTRY_PIN)·`zone{…}`(`surface_http/runtime.rs:1009-1080`).
9. **재생·측정** — 재시작 = 사이드카 복원으로 같은 결정(단, read 에 CONFLUENCE 가 없어 지문이 근거를 못 묶음). 반사실 arm 은 존 기계를 그리지 않음(`counterfactual.rs:82-84`, `playbook_pm_daily_only` 표지). 귀속은 `PM_TP_ZONE_REJECT` 를 `ExitByAvgTakeProfit` 로 묶음(`surface_http/runtime/attribution/kernel.rs:508`) — 측정 범위라 표시만.

**남은 구현 단위(12-D)** — (B) 1–6·11–12 와 같은 항목:

| 단위 | 내용 | 위치 | 규모 |
|---|---|---|---|
| D-1 | 거부 분기를 '다리 다 참 ∨ 넘은 존 있음'일 때만(스펙 281줄), 그 전엔 기록만 | `zone_step` Reject 분기 `:5532-5551`, 다리 판정은 `playbook_stop` `:5061-5067` 재사용 | S |
| D-2 | 거부 자격 = 감시 뒤 존 터치(M15 고가 ≥ 하단) 있었음 — `ZoneMemory.touched`(serde default) | `zone_decide`·`ZoneMemory` | S |
| D-3 | 강한 거부 익절 결정 보존 + 재시도(보류 중 종가 ≤ 평단이면 취소) | `zone_step`·`bar_step` `:9768-9784`·`mark_step` | S–M |
| D-4 | 돌파 바에 상향 + 불타기 한 결정(또는 존 요청이 있으면 변형 상향보다 불타기 먼저) — reducer 이벤트 순서 시험으로 정함 | `policies/mod.rs` `walk_ladder` `:1038-1096`, `manage.rs` `bar_step` `:9943-9970` | M |
| D-5 | 존 사건마다 테이프 링크(상향 없어도), read 에 CONFLUENCE 사실 id, `SCENARIO_REVISION`(Strengthened/Weakened, parent = 직전) | `zone_step`, `zone_res1`(사실 반환), 테이프 `pm_link` | M |
| D-6 | 개정 뒤 새 다리(넘은 존 ~ 새 X 사이 계획 다리) — 스펙 §7-3 '새 다리' | `zone_step` + reducer rung 추가 이벤트(stock-position) | L |
| D-7 | M1/M5 없음 = 원인 표지(`lane_cause` 재사용) | `zone_step` | S |
| D-8 | 재시험 판정을 다음 존 감시보다 먼저(또는 둘 다) | `zone_decide` `:5365-5392` | S |
| D-9 | on_bar 경유 통합 시험(돌파 → H′ → 불타기, 강한 거부 익절·보류 재시도, 재시험, 재시작 결정성) | `rust/stock-host/tests/manage.rs` | M |

### §13 청산

> 재대조 2026-10-14 (de, b6·c2 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터 적음). 코드 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)".

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 13 | ① 손절선 터치(H 또는 올라간 손절선) = 즉시 보호 청산 | `mark_step` `manage.rs:10364-10522`(③), 게이트 표 `:139-157`(킬·A11·VI 가 막지 않음) | **OK** | 상 | 연장 세션은 별도 규칙(stop − 0.3 ATR, ⑦) — 정규장 stop 을 연장 체결가로 읽지 않음(`:10145-10147`) |
| 13 | ② X 종가 확인 이탈 → EXIT_BY_AVG | `close_confirm_step` `:12973-13010`, `x_confirm_step` `:13144-13218`, `exit_by_avg` `:13124-13130`; KR = 동시호가 창, US = 정규장 종료 5분 전(`:12840-12870`) | **OK** | 상 | X = 존 돌파 뒤 새 X(12-1). 재량 청산이라 DRAINING·TRUTH_NOT_FRESH·30분 stale·QUOTE 에 보류되나 `x_exit` 로 결정 보존·재시도(`:13155-13157,13281-`) |
| 13 | ③ 실패 돌파(PB-BRK: M15 종가 < 피벗 − 버퍼 ∧ 돌파 봉 저가 이탈) | `bar_step` `:9868-9901`(보호 열, `ExitReason::Protective`), `freeze_breakout` `:5842-5860`(돌파 봉을 사이드카에 고정 → 진입 세션 뒤에도 판정), `failed_breakout` `:5889-5931`(M15 6세션 레인 `runner.rs:13038`) | **OK** | 상 | 10-13 비고의 '재량 경로·주석 오류'와 §18 #23 '진입 세션만'은 해소. BRK-PB 진입 lot 제외(의도). US 는 돌파 봉을 M1 레인에서 찾음 — 소켓 밖 US 종목은 NotHeld → 실패 돌파 없음(12-2 US 행) (10-13: OK(브랜치·미빌드)) |
| 13 | ④ 사건(block 공시) | KR: `on_disclosure` `manage.rs:3916`(보호, AUTO, ADVERSE_DISCLOSURE). US: 없음(`composition/disclosure.rs:40-44,67-70`) | △ 부분 | 중 | US 8-K 는 no_news 점수(SB-54 `us_news_window` `disclosure.rs:419-560`)에만 쓰임 → (B) 9 |
| 13 | 보호 청산 KR 시장가 / US 시장성 지정가 −30 bp | `manage.rs:313-322`(전량 MARKET), `execution/shadow_adapter.rs:239,1866-1877`(US −30 bp); 연장 세션 = KR 시간외 최유리·US 체결가 아래 지정가(`manage.rs:10133-10136`) | **OK** | 중 | US 모의 venue 없음(§17) |
| 13 | 킬·정지·VI·가격띠·UNKNOWN 이 보호 청산을 막지 않음 | 게이트 표 `:139-157`, 가격띠 보호 제외 `rust/stock-execution/src/preflight.rs:2007-2023`, D-7 축: 킬·모드·매수가능 거부는 결함으로 `PROTECTIVE_SELL_GATE_BREACH`(`manage.rs:6867-6880`), 재발행 백오프(`:178-212`) | **OK** | 상 | 예외(의도) `LOT_CONTRADICTION` 동결 그대로. 실패 돌파도 이제 보호 열 |
| 13 | 물리적 불가(VI 단일가·상하한 고착) → `FAILED_TO_EXECUTE_PROTECTION` 기록 | `ProtectionLock`(정지·VI 단일가·KR 하한가) `manage.rs:2546-2568`, 발행 때 잠금 기록 `:6220-6233`, 잠금 아래 거부 → 잠금당 1회 기록 `:6839-6866`, 해제 시 백오프 조기 종료(`:185-189`), 게이트 표 `:155`; 시험 `rust/stock-host/tests/manage.rs:3627` | **OK** | 중 | 거래소가 VI 중 주문을 받으므로(`shadow_adapter.rs:1629-1637`) VI 는 거부가 없어 기록도 없음 — 정상. 하한가·정지 = venue 거부(INSTRUMENT_HALTED) → 기록 (10-13: ✗ 공백) |
| 13 | 폐지: TP1/TP2·time-stop·60일·0.75R 본절·giveback | 배포 패키지 priority_order(예 S04 1.6.1 `strategy.toml:245-254`), `walk_ladder` `policies/mod.rs:1007-1097`(TP·시간 rung 없음) | **OK** | 중 | |
| 13 | "청산은 네 가지" | 플레이북 lot(배포 전부): ① `manage.rs:9915-9916`·③.42 `policies/mod.rs:1019-1025` 꺼짐 → 정민님 ⑨ 핵심 무효화(`invalid_step` `manage.rs:5611-5744`, `composition/invalid.rs:76-306`, 표 `pm.rs:32-54` — 청산 아님: 상향·다리 회수·기록)로 대체. 코드의 청산 = ① H ② X ③ 실패 돌파 ④ KR 공시 + `PM_TP_ZONE_REJECT`(`manage.rs:9768-9784`, §19 ①) + `AFTER_H_BREACH`(`ext_step` `:10148-10362`, §19 ⑦); 비플레이북 US lot `TARGET_REACHED`(`:9830-9862`), 옛 V4 lot ①·③.42 유지 | ⚠ 모순 | 중 | **명세 쪽 오류**: 스펙 §13 294–295줄이 아직 "네 가지 + ⑤⑥ 남길지 §19-9" — 결정 ①⑦⑨ 반영 문구(⑤⑥ 는 플레이북 lot 에서 꺼짐, 존 거부 익절·연장 세션 이탈 추가)로 고쳐야 함. 코드는 결정대로 (10-13 영향 상) |
| 13 | 미결(부분 익절선·뉴스·애프터 H 이탈 SB-67·US 8-K 청산 SB-54) | ① 고정 익절 없음 + 강한 저항 거부 전량 익절(구현, 12-1 거부 행 ⚠) · ② 뉴스 = 데스크만(관리 입력 없음, 결정대로) · ⑦ `ext_step` `manage.rs:10148-10362` + 러너 `runner.rs:11143-11197`(Shadow 계좌 = 그 세션에 매도, 모의 = `EXT_SESSION_ORDER_UNSUPPORTED` 보류 → 다음 정규장 개장 폴백, KR NXT = `NXT_NOT_SUPPORTED` 보류), 시험 `tests/manage.rs:2251,2278,2322` · US 8-K 청산 = 없음 | △ 부분 | 중 | 남은 것: US 8-K 청산(결정 필요), KR NXT 이탈 미반영(수집 안 함, `composition/extended_tape.rs:10-12`), 모의 개장 폴백은 가격 회복과 무관하게 전량 보호 매도(`manage.rs:10294-10316` 마감 시한 무장) (10-13: ✗ 공백) |

#### §12·§13·§17 남은 구현 (재대조 2026-10-14, de)

| # | 행 § | 내용 | 파일/함수 | 크기 | 선행 | 결정 필요 |
|---|---|---|---|---|---|---|
| 1 | 12-1 거부 · 12-D D-1 | 거부 분기를 '모든 다리 체결 ∨ 넘은 존 있음'일 때만 작동(스펙 281줄), 그 전엔 거부를 기록만 | `manage.rs` `zone_step` Reject 분기 `:5532-5551`(다리 판정 `playbook_stop` `:5061-5067` 재사용) | S | — | 예 — "다리가 남은 lot 도 강한 저항 거부면 전량 익절할지(지금 코드는 함), 기록만 할지" |
| 2 | 12-1 거부 · D-2 | 거부 자격 = 감시 뒤 존 터치(M15 고가 ≥ 존 하단) — `ZoneMemory.touched`(serde default) | `zone_decide` `:5354-5403`, `ZoneMemory` `:5215-5244` | S | — | 예 — "거부 = 존에 닿은 뒤 하락(정민님 원문)인가, 하단 − 0.3 ATR 감시 구간 진입 뒤 하락(리드 6e 01:3x)인가" |
| 3 | 12-1 거부 · D-3 | 강한 거부 익절 결정을 사이드카에 보존하고 보류되면 다음 바·가격마다 재시도(보류 중 종가 ≤ 평단이면 취소) | `zone_step`, `bar_step` `:9768-9784`, `mark_step` | S–M | 1·2 | 아니오 |
| 4 | 12-1 돌파 · 12-2 추가 트리거 · D-4 | 존 돌파 불타기를 돌파 바에 — 상향과 추가를 한 결정으로(또는 존 요청이 있으면 불타기를 변형 상향보다 먼저), reducer 이벤트 순서 시험으로 확정 | `policies/mod.rs` `walk_ladder` `:1038-1096`, `manage.rs` `bar_step` `:9943-9970` | M | — | 아니오(리드 확인: 같은 바 상향 + 추가 순서) |
| 5 | 12-1 근거 기록 · D-5 | 존 사건마다 테이프 링크(상향 없어도: 감시·돌파·거부·재시험), read 에 CONFLUENCE 사실 id, `SCENARIO_REVISION`(Strengthened/Weakened, parent = 직전) 사슬, `pm_add_` 이중 접두 정리 + 데스크 reader | `zone_step`, `zone_res1`(사실 반환), `pyramid_step` `:11992-11997`, `surface_http/runtime/evidence.rs` | M | — | 아니오 |
| 6 | 12-2 재생성 · D-6 | 개정 뒤 새 다리(넘은 존 ~ 새 X 사이 계획 다리)로 스펙 §7-3 '새 E·새 다리' 완성 — 지금은 불타기 요청 하나뿐 | `zone_step` + stock-position reducer 의 rung 추가 이벤트 | L | 1·5 | 예 — "보유 중 개정에서 계획 다리(물타기)를 다시 깔지, 불타기만 할지" |
| 7 | 12-2 추가 트리거 | PM-BRK 변형 불타기를 PB-RET·PB-EVT·지지 개정 lot 에도 — 플레이북별 되찾기 기준선(RET = 레벨, EVT = 갭/ORH, 지지 개정 = 지지 띠) | `playbook_stop` `:5097-5117`, `open_lot` breakout 표지 `:7337-7347` | M | — | 예(리드) — "RET·EVT 의 '눌림 되찾기' 기준선을 무엇으로" |
| 8 | 12-2 PB-MOM | 첫 세션 마감 뒤 H = 그날 구조 저점(raise-only 제안) + `pm.rs:28-30` 문서 정정 + S11 종목 M15 레인 공급 확인 | `playbook_stop` `:5031-5043`, `pm.rs` | S | — | 아니오(STR-32 §2 기정) |
| 9 | 12-2 US · §13 ④ · §17 8-K | US block 8-K 보유 청산 — SB-54 SEC 사실로 US `ExitTrigger` 규칙 + `on_disclosure` US 경로 | `composition/disclosure.rs`(`applies` `:67-70`), `stock_strategy::disclosure`, `manage.rs` `on_disclosure` `:3916` | M–L | SB-54 영수증 완결 | 예 — "보유 청산 대상 8-K 항목(예 1.03 파산·3.01 상폐 통지·4.02 재무제표 신뢰 철회 등)" |
| 10 | 12-2 US · 12-1 되찾기 | M1 레인 없는 종목의 원인 표지(존 재시험·실패 돌파 돌파봉·MOM M3) | `zone_step`, `freeze_breakout` `:5842-5860`, `playbook_stop` | S | — | 아니오 |
| 11 | 12-1 되찾기 · D-8 | 넘은 존 재시험 판정을 다음 존 감시보다 먼저(또는 둘 다) | `zone_decide` `:5365-5392` | S | — | 아니오 |
| 12 | 12-D · D-9 | on_bar 경유 통합 시험: 돌파 → H′ → 불타기, 강한 거부 익절·보류 재시도, 재시험 불타기, 사이드카 재시작 결정성, US 플레이북 lot 불타기 | `rust/stock-host/tests/manage.rs` | M | 1–5 | 아니오 |
| 13 | §13 미결 · §17 모의 | 모의 계좌 시간외 이탈 → 다음 개장 폴백이 회복 여부와 무관하게 전량 매도 — 개장 첫 가격에서 stop 대비 재판정할지 | `ext_step` `manage.rs:10294-10316` | S | — | 예 — "모의 계좌: 시간외 이탈 뒤 다음 날 시가가 손절선 위로 회복해도 팔지" |
| 14 | §13 미결 | KR NXT 연장 세션 이탈 — 지금 `NXT_NOT_SUPPORTED` 보류(분봉 미수집) | `composition/extended_tape.rs`, `ext_step` `:10225-10240` | M | NXT 분봉 수집 | 예 — "NXT 프리/애프터 이탈도 손절 대상으로 볼지" |
| 15 | 문서·명세 | 스펙 §12-2 286–288줄(위 '현재 서술'로), §12-1 281줄 PM_RULE .3 → .4, §13 294–295줄(청산 종류), §17 표(US 불타기 켬, X 판정 시각·연장 세션 행), §18-2 US 불타기 문장; `manage.rs:567-570` 모듈 문서, `policies/mod.rs:30,48-52`(⑥.6 서술), `pm.rs:28-30` | 문서 | S | — | 아니오 |

집계(재판정 33행, 범위 밖 4행 제외): **OK 22 · △ 8 · ✗ 1 · ⚠ 2 · ? 0** — 10-13 같은 33행: OK 9 · OK(브랜치·미빌드) 2 · △ 8 · ✗ 8 · ⚠ 6 · ? 0. 남은 구현 15건(결정 필요 8건).

### §14 킬·리스크·복구

> 재대조 2026-10-14 (de, §10·§11·§14 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(축약은 §11 머리와 같음; `stock-domain/…`·`stock-runtime/…`·`stock-surface/…`·`stock-execution/…` 는 crate 이름부터). 코드 정적 읽기만. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)".

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 14 | 킬: 계좌·범위별 | 저장: `stock-domain/migrations/kill_scopes.sql`(세대 24; `stock-domain/src/sqlite.rs:206-210,271`); 명령: `stock-surface/src/command.rs:222,252` `KILL_SCOPE_ACTIVATE`(위험 감소)·`KILL_SCOPE_RELEASE`(위험 증가) → `stock-runtime/src/human.rs:196,324-352` → 적용 `service/durable/control.rs:301,336-337`; 읽기 `control.rs:42-58` `engaged_scopes` → `service/durable/runner.rs:121-125`(읽기 실패 = 계좌 킬과 같은 판독 불가); CLI `bin/stockctl.rs:105-108,196-210` `--strategy`/`--instrument`(둘 다 불가); 적용: 계획 `plan.rs:797-805` `scope_block`(호출 `:2828` 진입·`:4901` 스타터, `KILL_SCOPE_ENGAGED`), 관리 `manage.rs:3757-3800` `on_kill_scoped`(범위 lot 의 대기 매수 취소 `KillScopeRestingBuy`) ← `runner.rs:11220`, execd `execution/kill_source.rs:81-95,204-222` `kill_scoped` ← `execution/shadow_adapter.rs:1504`·모의 `kis_venue.rs:3228-3240`(전략 id·종목으로 대조) | **OK** | 하 | 10-13 △("범위별 킬 못 찾음") → **해소**. 계정 킬이 걸려 있으면 그것이 먼저, 범위 킬은 해당 전략(`STRATEGY:<id>`) 또는 종목(`INSTRUMENT:<id>`)의 신규 위험만 막고 보호 청산·수집은 계속(`for_order(risk_increasing)` `kill_source.rs:59`). 종목 단위 A11 은 별개. 한계: 한 번에 범위 하나, 전략 id 는 계획의 전략 id(관리 lot 은 `management_owner_strategy`) (10-13: △ 부분) |
| 14 | 킬은 신규 진입만 막음, 보호 청산·수집 계속 | 사전검사 검사 1 `stock-execution/src/preflight.rs:50`·`execution/kill_source.rs:52-67`(판독 불가 + 신규 = 보류, 보호 = 통과); 러너 `manage.rs:3740` `on_kill`(걸린 매수 취소 `:55,158-160`)·`:12477` `kill_step`; 계획 `plan.rs:808-815` `block` | **OK** | 상 | |
| 14 | 정민님만 해제 | `stock-surface/src/command.rs:213,222` `KILL_RELEASE`·`KILL_SCOPE_RELEASE` = `RiskIncreasing`; `stock-runtime/src/human.rs:338-340,347-350`(5축 증거 + 현재 revision, 움직였으면 `STALE_COMMAND`); 증거 `human.rs`(host) `:490-530` `release_evidence`(상태 새로고침·기대 revision·확인·승인); actor = OS 파이프 상대의 SID `human_ipc.rs:86-105`(`AuthMethod::WindowsSid`, `bind_peer`); 데스크 문도 같은 파이프: 데스크 서버가 `stock-human` 을 거쳐 보내며 파이프는 배포의 운영자 SID(`--runtime-sid`)만 수락(`surface_http/command.rs:14-28,142-151`); 해제 쓰기 경로 = `control.rs:336-345` 하나(`UPDATE kill_switch`·`kill_scopes` 의 다른 쓰기 없음, Grep) | **OK** | 중 | 10-13 ? → 확인. **메커니즘**: 자동 해제 경로는 없고, 해제는 사람 명령(데스크 명령 경로 또는 `stockctl release --confirm --expected-revision`) — 두 문 모두 운영자 SID 파이프로 수렴. 코드는 "정민님"이라는 이름 허용 목록이 아니라 **운영자 SID 로 인증된 사람**(= 이 PC 에서 데스크 서버·stockctl 을 쓸 수 있는 사람)을 구분 — 단일 사용자 PC 전제. 데스크 HTTP 쪽 토큰 취급은 이번에 안 읽음. **킬 해제는 신규 일시정지를 풀지 않음** → `RESUME_NEW_RISK` 를 따로 한 번 더(시험 `surface_command.rs:949-990`) (10-13: ? 미확인) |
| 14 | fail-safe(판독 불가 = 활성) | `execution/kill_source.rs:14-25,52-67`(`Unreadable` → 신규 보류·보호 통과, `KILL_SOURCE_UNREADABLE` 경보 `driver.rs:1596-1600`); 계획 쪽 `service/durable/control.rs:36-40` `kill_view` 오류 = `Unreadable`+일시정지, 범위 읽기 오류 = `Unreadable` `service/durable/runner.rs:121-125` | **OK** | 상 | "킬"이 아니라 "신규 보류"지만 신규 위험 효과는 같음 |
| 14 | 손실 한도(일손실·DD·heat·연패·상관) = 표시·경고만 | 차단 경로 없음: 낙폭·연패 입력 `None` `plan.rs:1138-1140`, 섹터·미결 한도 비구속 `plan.rs:630`; 표시: 회고 낙폭 `surface_http/runtime/attribution/kernel.rs:1806,1880`·`review.rs`·NAV 시계열 `composition/nav_history.rs:10-29` | △ 부분 | 하 | **차단 없음은 확인**(OK 부분). 일손실·heat·상관의 **라이브 표시·경고 생산자는 못 찾음**(회고용 낙폭만) — 스펙 "표시·경고·회고" 중 경고가 비어 있음 (10-13: OK) |
| 14 | stale 5분 경고·15분 신규·불타기 정지·30분 호출, 보호 무접촉 | 5/15/30분 `stock-execution/src/preflight.rs:877-881`·판정 `:1841-1910` `check_market_freshness`(5분 `StaleWarn`, 15분 신규·불타기 `adds_risk()` 거절, 30분 `OperatorEscalation` 경고 + 신규 거절·보호 통과); 관리 `manage.rs:6204-6212`(30분 = `StaleEscalation` 재량 청산 보류), `:604` `ENTRY_BLOCK_TIER_NS` | △ 부분 | 하 | 15분·불타기 정지·보호 무접촉은 확인. **30분 "호출"**: 허가에 `needs_operator`(`preflight.rs:465`)가 실려 `execution.rs:229-241` 에 저장되지만 **읽는 곳 없음**(Grep) → 사람을 부르는 경보 소비자 없음. SLA 지표(`stock-runtime/src/sla.rs` `SlaMetric`)에도 시장 stale 지표 없음. 관리 쪽 `STALE_ESCALATION` 은 계수만 되는 보류(`runner.rs:1363` 에스컬레이션 증거 4종에 안 들어감). 30분 stale 이면 EXIT_BY_AVG·실패 돌파·① 같은 **재량 청산도 보류**(스펙은 보호만 언급) (10-13: OK) |
| 14 | 복구: Reconciliation FSM, 브로커 truth 대조 뒤 재개 | `stock-execution/src/reconcile.rs`(1742줄); 구동 `execution/driver.rs:1752-1830`(시장별 예산·`ReconcileTier`), `service/durable/chain.rs:43-70,511-555`(갱신 프레임 분할); 러너 `runner.rs:4404` `hold_for_truth`; 관리 `manage.rs:208-222` | **OK** | 상 | TRUTH_LAPSED 묶음·드라이버 정지 경보·모의 잔고 대조 `BALANCE_UNPROVEN` 은 §11 "11 (신규)" 행. 운영 점검 `scripts/ops/shadow_first_hour.ps1`(D-6 첫 1시간, 읽기 전용 명령 하나)이 §5.4 판정표를 실행 — 코드 계약이 아니라 점검 도구 |
| 14 | 같은 결정 두 번 주문 금지(멱등키) | `stock-execution/src/idempotency.rs:47-111,190`; `service/durable/chain.rs:126,153` | **OK** | 상 | |
| 14 | 정지 시 보호 매도 유지 + `execd_drain_left.json`, `DRAIN_LEFT_ADOPTED` | `service/drain_left.rs:1-55,217-240`; 구동 `service.rs:2333`·`manage.rs:3822` `on_drain` | **OK** | 상 | |

집계(9행): OK 7 · △ 2 · ✗ 0 · ⚠ 0 · ? 0  — 10-13 같은 9행: OK 7 · △ 1 · ? 1 (범위 킬 △ → OK, 정민님만 해제 ? → OK, 손실 한도 OK → △, stale OK → △)

### §15 감시·데스크 표시

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
> 2026-10-14 재대조(84 = ec): 기준 통합 머리 **8e3f47243**(wk/33-tonight-base, 미빌드분은 "OK(미빌드)"), 읽기 전용. 1차 행 판정은 sonnet 탐색이 329724895 에서 읽은 줄 번호, 84 가 그 뒤 커밋(capture·구간 축)을 반영.

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 15 | 데스크 = read-only 투영 | `surface_http/*` GET 전용(`server.rs` 라우트), `desk_pattern.rs` 모듈 문서 | **OK** | 상 | 변동 없음 |
| 15 | 7페이지 | `ui/desk/src/lib/nav.ts:6` `PAGE_IDS` = brief·auto·discover·analysis·account·system·atlas(서브탭 33) | **OK** | 하 | (전: ? 미확인) |
| 15 | “모름·없음” 금지 → 원인(SB-52 5종) | 계약 `surface_http/blank.rs`(`CODES` 5종·`reasonless_nulls`·`intern_reasons`), 금지어 가드 `tests/no_vague_blank.rs`(전 crate src + JSON 골든, ALLOW 비어 있음), SB-52 1/n–22/n(ec, 마지막 aa6b28123: refdata 시장판·FINRA), 모델별 골든 시험의 `reasonless_nulls` 단언 | △ 부분 | 중 | 진전 큼. 남은 것: 모든 모델 골든에 `reasonless_nulls` 단언이 걸렸는지 전수 미확인 · 리뷰 G 백엔드 필드(G-04·16·19·22·25) · 원천 없는 칸 화면 정리(SB-52 원장 메모) |
| 15 | 종목분석 = 러너와 같은 커널(DESK_PATTERN) | `desk_pattern.rs:14,205-232`: 러너의 `STRUCTURE.CONFLUENCE` 사실이 HEALTHY 면 `RUNNER_CONFLUENCE` 로 같은 띠 X(SB-55). 없을 때만 `LevelInput::Absent` + `LEVEL_FACT_NOT_PUBLISHED`·`_NOT_HEALTHY:<q>`·`_UNREADABLE:<why>` | △ 부분 | 중 | (전 비고 "러너 CONFLUENCE 가 안 남음 → 항상 Absent" 는 틀림.) 남은 차이 = 러너가 confluence 를 만들지 않는 종목(후보 밖·첫 패스 전)은 셋업 X 폴백, PB-EVT `UNSUPPORTED_PLAYBOOK`(`:341`) |
| 15 | E·X·H·다리 표시 | `symbol_plan.rs`(rows·ladder rows·if_active, `zone_id`·lo/hi·from 블록 — 없으면 `blank::not_applicable`) | **OK** | 중 | 러너 후보 기준(변동 없음) |
| 15 | 손절 상향 사유 | 쓰기 `composition/manage.rs:10062-10077` `pm_reason_<code>` 표지 → 읽기 `runtime/evidence.rs:719` `insert_last_raise`(`last_raise{code, decided_at, link_id, level, zone{rev,lo,hi,x,m5_close_over_hi}}`, 없으면 `last_raise_blank_reason`), 호출 `runtime.rs:3686`·`review.rs:1247`, 데스크 `data/runtime.ts` | **OK(미빌드)** | 중 | c0523cff4. 이 표지 이전에 연 lot·손으로 바꾼 stop 은 사유 없음 = UNJUDGEABLE(`evidence.rs:1090`) |
| 15 | 점수 카드(지표별 기여·원인) | 서버 `runtime/evidence.rs:452` `insert_score_card`(최신 `CAPITAL_DECISION` 링크 → `per_indicator[{group,id,raw,f,weight,status,state,cause,cause_number}]`·score·coverage·grade·cap) 호출 `runtime.rs:3595,3687`; 데스크 `data/scoreCard.ts` → `pages/auto/scoreCard.ts` → `DecisionPath.svelte` → `RuntimeDrawer.svelte:161` | **OK(미빌드)** | 중 | 자본 결정 뒤 각인이라 비후보 종목엔 행별 카드 없음(종목분석 `symbol_plan.rs` 카드는 별도 경로). 결정 링크에 진입 순간 RVOL·VI·fact 값이 없음(`evidence.rs gaps()`) = 러너 쪽 공백 |
| 15 | 현재 시나리오 revision 표시 | `runtime.rs:1012-1064` `scenario_revision_now` = 존 기계 revision(없으면 진입 핀) + `scenario_revision_now_basis`(`ZONE_MACHINE`·`ENTRY_PIN`), 원천 `manage.rs:3121` `ManageMemory::zone()`, 데스크 `runtime.ts:457-459` | **OK(미빌드)** | 중 | (전: ✗ 공백) |
| 15 | 데스크 실시간 수요 ⑩ (§19 ⑩) | 데스크 `expose` → 서버 `surface_http/live.rs:400` `ui_demand.v2`(WATCH·SEARCH·EXPOSED) → 수집기 `stock-stream/src/live/demand.rs:67-69`, `collector.rs:1266`; 분봉 차트 = `bars_rest`(c4f3d5e18) | **OK(미빌드)** | 중 | (신규 행) 수집기가 실제로 그 종목 분봉을 쌓는지는 설치 뒤 실누적 확인 |
| 15 | 뉴스 늦은 기사 v1 (§19 ②) | `surface_http/analysis/chart/news_late.rs:437`(`LATE_ARTICLE`·`AHEAD_OF_REACTION`, 규칙 news-late.2026-10-13.1), 데스크 `data/briefing.ts:1540-1559` | **OK(미빌드)** | 하 | (신규 행) 사실 표지, 판정 아님 |
| 15 | 24시간 감시·커맨더센터 5묶음 | — | ? 미확인 | 하 | 범위 밖 |

### §16 측정·재보정

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 16 | 시장별 NAV 주간 수익률(목표 주 10–30 % 대비) | `surface_http/runtime/measure.rs` `weekly_returns`·`band_of`·`TARGET_BAND_PCT`(흐름 보정 `valuation_nav − cumulative_flow`, 앞 주 마지막 마감 점 → 이 주 마지막 점, 비용 후), `GET /api/v1/runtime/measure`(`server.rs`), 데스크 `pages/auto/MeasurePanel.svelte`(복기·검증 탭 요약 바로 아래), 골든 `runtime_measure_kr/us` | **OK(미빌드)** | 상 | (전: ✗.) 러너가 기록한 세션 마감 점만 — 한 주 통째로 점이 없으면 다음 주 수익 없음(`NO_PRIOR_WEEK_POINT`), 계약 `limits[]` 에 명시 |
| 16 | R 기대값·승률·손익비 | `measure.rs` `r_stats`(n·승률·평균 R·손익비·기대 R, 주별·전체, 1R 없는 lot 은 세되 평균하지 않음; `NO_R`·`NO_CLOSED_LOT`·`NO_LOSS`/`NO_WIN`) | **OK(미빌드)** | 중 | (전: △.) 닫힌 SWING lot 만(1R 이 SWING 에만 있음) |
| 16 | 최대 승자 기여 | `measure.rs` `winner_shares`(상위 1·3 lot 이 닫힌 lot 순실현에서 차지하는 %, 누적·주별) | **OK(미빌드)** | 중 | (전: ✗.) 실현만 |
| 16 | 놓친 급등주 포착률 | 생산자 `stock-analysis capture`(`rust/stock-analysis/src/capture.rs`, `mover_capture.v1`, 8f) + 집계 `measure.rs` `capture_block`/`CaptureCounts`(`read_range` 26주: 분모 = runner_seen 급등 종목, 후보·진입 대기·포착(ENTRY 또는 HELD) 비율, 미진입 원인 상위 5, 최신 세션 급등 종목) + 데스크 MeasurePanel '급등주 포착'(914879b6a·cf47242ab) | **OK(미빌드)** | 상 | (전: ✗.) 생산자 예약 작업(`scripts/ops/data_jobs/mover_capture.py`, 권장 KR 19:10·US 08:10 KST) 등록은 운영 파일 미확인 — 리드 몫 |
| 16 | 플레이북·등급·국면·섹터 열기·52주·존 hold 구간별 R | `measure.rs` `AXES`(playbook·grade·regime·zone 기준 = 개시 `CAPITAL_DECISION` 링크 one-hot 표지) + `INTERVAL_AXES`/`interval_of`(sector_heat = `score_f_sector_hot_count` 3구간 · high52w = `score_raw_high52w_nearness` 4구간 · zone_hold = 존 hold 상태 또는 f 4구간, 값 없으면 `MISSING_<원인>`) — 구간 축은 wk/ec-sb52 d25439465(통합 대기) | **OK(미빌드)** | 중 | (전: △.) 표지 전 lot 은 `AXIS_NOT_STAMPED`. 패키지·검출기·청산 종류 축은 `runtime/attribution/kernel.rs`(복기 귀인) 그대로 |
| 16 | “진입했다면”(D·추격 초과·폭 상한 거절) 반사실 | No-Trade 라벨러 `composition/valuation.rs:59-85`(D1 만, 시나리오 rev1, stop/target/기한, **수수료 전**), c2 `973b810e1`(D 거절 근거), 반사실 arm `counterfactual.rs:1-75` | △ 부분 | 중 | 라벨러는 관리(PM) 없이 stop/target 만 → 실제 관리와 다른 R. arm 의 관리 = V4 사다리(플레이북 PM 변형 아님) |
| 16 | 재보정 n ≥ 100, 이동 상한, 탐색 횟수 | 읽기 모델 `measure.rs` recalibration(`status: LOCKED`, (playbook, regime) 셀별 1R 있는 닫힌 lot 수·`eligible = n ≥ RECALIBRATION_MIN_N(100)`, `RECALIBRATION_STEP_CAPS` 강 ±0.02·중 ±0.04·약 ±0.08, `trial_registry` 의 `recalibration:` 탐색 수) | △ 부분 | 중 | 재보정 실행 코드 없음. 행별 확신도(강·중·약)가 코드 표가 아니라 문헌 문서 표(`step_caps_source`) — n ≥ 100 셀이 생겨도 어느 행에 어떤 상한인지 기계가 모름 |
| 16 | 규칙 변경 = 새 rule 판 | `PM_RULE`(pm.rs), `DESK_PATTERN_RULE`, score rule 판, `MEASURE_RULE`(measure.rs), `CAPTURE_RULE`(capture.rs) | **OK** | 중 | |
| 16 | 용량 지표(ADV·호가 깊이에 깎인 비율) | `measure.rs` capacity(주별 ADV 묶임 비율 `qty == adv_cap_qty`, 결정 시각 `BOOK.DEPTH` 5·10단 매도 잔량 대비 주문 수량 중앙값, 원인별 결정 수; `ADV_ABSENT`·`BOOK_DEPTH_*`) | △ 부분 | 하 | (전 "비율 집계 없음" 은 틀림.) 기록 전용 — 호가 깊이로 사이징을 깎지는 않음(사이징 변경은 §10 몫) |

### §17 KR·US 차이

> 재대조 2026-10-14 (de, b6·c2 몫): 코드 = 통합 미리보기 `17b74ddd4`(읽기 전용 트리 `C:\t\de-audit`), 줄 번호는 그 기준(`rust/` 아래는 crate 이름부터 적음). 코드 정적 읽기만 — cargo·실행 없음. 판정이 바뀐 행은 비고 끝에 "(10-13: 이전 판정)".

| § | 목표 항목 | 현재 구현 (file:line, 17b74ddd4) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 17 | 판단 TF: US S1→M1/M5(SB-47) | §9-1 의 US 행(같은 재대조): 상수 제거, US 도 price_tf/confirm_tf, M1 = 소켓 체결(S1) 롤업 `stock-host/src/deploy.rs:28-36,1919-1927` | **OK** | 상 | 소켓 밖 US 종목은 M1 없음 = 진입·존 재시험·실패 돌파·MOM M3 미판정(원인 표지 없음 — §12·§13 남은 구현 10). 7개 패키지 머리 주석이 낡음(§9-1 행) (10-13: △ 부분) |
| 17 | US 공시 8-K(block·catalyst·no_news) | 보유 청산(block): 없음 — 공시 청산 KR 전용(`composition/disclosure.rs:40-44,67-70`). no_news 점수: `us_news_window` `disclosure.rs:419-560`(범위 밖) | ✗ 공백 | 상 | 청산 몫만 판정. catalyst·no_news·진입 block 은 §6·§8 대조 몫 → (B) 9 · **정민님 10-14 04:4x D5 = 넣음(미장도 같은 깊이)** → 8f 구현 중 |
| 17 | RS 벤치마크 KOSDAQ 종목 = KOSDAQ | §6 KOSDAQ 행의 RS 근거와 같음 | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 §17 338행 정정. US RS 기준 = SPY 하나(board_benchmarks US 없음) · (10-13: SB-56 지정 ref 밖) |
| 17 | 사다리 프로필 C3 KR 만, US 단일 8 % | `S03S 1.2.0 strategy.toml:217` `ladder_profile_markets = ["KR"]` | **OK** | 하 | |
| 17 | 장중 발굴 US(US_UP·US_AMOUNT) | 수집 `deploy.rs:288` `COLLECTOR_RANK_LISTS = [VOLUME, FLUCT, US_UP, US_AMOUNT]`, `[collector] ranks` 가 비었는데 S11 이 있으면 `S11_RANKS_NOT_CONFIGURED` 로 배포 거부(`deploy.rs:3019-3040`); 소비 `composition/score_inputs.rs:13`(US `intraday_rank` = `US_UP`)·`ranks.rs`; 패키지 `strategies/packages/S11_INTRADAY_MOMENTUM/1.0.0` | △ 부분 | 중 | (전: ? 미확인 — 2026-10-14 84 재대조.) 배선은 있음. 실 deploy.toml 의 US 세트·`[collector] ranks` 는 운영 파일 미확인 |
| 17 | 모의 = KR 대회 계좌만 | `execution/kis_venue.rs:342-367`(HANTOO_MTB_2026 201 + 150), `shadow_config.rs:922-926`(모의 계좌 = KR 만), 모의 lot 연장 세션 주문 없음 `runner.rs:11877`(`extended_orders: read.is_shadow()`) → `manage.rs:10271-10279` | **OK** | 하 | 모의 lot 은 Shadow 와 같은 결정, 후보 이동은 Shadow 몫(`manage.rs:13209-13216`). 시간외 이탈은 다음 개장 폴백 → (B) 13 |
| 17 | (스펙 누락) US 불타기 꺼짐 | `manage.rs:9708-9713`(SB-75: 플레이북 lot 이면 US 도 켬, 비플레이북 US lot 은 꺼짐 유지) | **OK** | 상 | 스펙 §17 표 "지금 꺼짐(manage.rs:8165)"·§18-2 "US 불타기 꺼짐(지금)" 갱신 필요 (10-13: ⚠ 모순) |
| 17 | (스펙 누락) X 종가 판정 시각 KR = 동시호가 직전 체결, US = 15:55 ET 근사 | `manage.rs:12840-12870`(창·US 5분 전), `:13158-13177`(US 하루 1회), `:13234-13269`(US 판독 불가 = X_CONFIRM_NOT_READY) | **OK** | 하 | 스펙 §13 ②(294줄)에 들어감. §17 표에는 여전히 행 없음 (10-13: △ 부분) |

---

### 스펙 오류·누락 (코드 사실 대비)

1. §12-1 "+3R → EMA21(PULL)": STR-32 §2 는 PULL 을 본절 뒤 바로 EMA21 로 전환, 코드도 그대로(pm.rs `switch_r_ppm: None`). 스펙이 틀림.
2. §12-1 "+1R(다리 다 참) 본절": PULL 만 다리 대기, BRK 는 1R 즉시(스타터 다리 폐기), MOM 은 본절 없음. 스펙이 플레이북 구분을 빠뜨림.
3. §12-2 "플레이북별 추가 트리거 오늘 묶음": c2-preinstall 에 없음(`AddTrigger` 소비자 0).
4. §13 "청산은 네 가지": ① 선제손절·③.42 역신호가 모든 V4 lot 에 살아 있음 — 장중 M15 로 X 아래에서 자름.
5. §12·§17: US 불타기 꺼짐 누락.
6. §7-2·§12: PB-EVT → PM-BRK 는 V1 공장 핀 때문에 도달 불가.
7. §7-3 "CandidateRegistry revision API": 진입 전(SB-74, WATCH)은 맞지만, 보유 lot 의 개정은 lot 쪽(사이드카 + 테이프 SCENARIO_REVISION)이 코드 구조와 맞음 — 후보 기록은 lot 을 관리하지 않음.
8. §12-1 "저항 돌파 + 거래량": 결정 h(정의 1 + 확인 1)와 충돌 가능 — 거래량을 확인 조건으로 쓰는지 명시 필요.
9. §11: STR-32 WP8 "시장성 지정가 잔량 10 s 뒤 취소"가 스펙에도 코드에도 없음.
10. §13 ②: 코드 = 동시호가 직전 체결가(KR)/15:55 ET(US) 근사 — 스펙은 "D1 종가".
11. (코드 주석 오류) c2 bar_step 실패 돌파 주석 "protective path" — 실제는 재량 `early_exit`.

### 영향 순 상위 공백 8

1. **§12 존 기준 개정 없음** — X/H 진입 때 동결(`entry_structure_lo`), 관리가 CONFLUENCE 를 읽지 않음, 시나리오 revision 1 고정. 승자를 존마다 키우는 핵심 엔진이 비어 있음.
2. **§12-2 플레이북별 추가 트리거 미배선** — `AddTrigger` 소비자 0. 불타기는 일봉 HL 구조 추가뿐(stop ≥ 평단·1회·KR). 스펙의 "오늘 묶음"은 사실 아님.
3. **§13 ① 선제손절·③.42 역신호** — X 종가 확인 전에 장중 M15 로 자름. 스펙 "청산 네 가지"·"X 위 하락 = 다리 자리"와 모순, 결정 h(RVOL 기록만)와도 충돌.
4. **US 깊이 부족** — US 불타기 꺼짐(`manage.rs:8165`) + US 판단 TF M15(SB-47) + US 8-K 없음(SB-54).
5. **불타기 1회(PM_RULE .2) vs 존마다 불타기** — 정민님/리드 결정 필요(새 trial).
6. **PM-BRK 1R 본절이 스타터 다리를 폐기 / PB-EVT 가 PM-BRK 에 도달 불가**(V1 공장 핀).
7. **§16 목표 판정 숫자 없음** — 주간 NAV 수익률·놓친 급등주 포착률·최대 승자 기여.
8. **§11 시장성 지정가 잔량이 하루 종일 대기** — STR-32 WP8 의 10 s 취소 없음, 트리거가 확인하지 않은 눌림에서 체결 가능.

### 판정 개수 (이 문서 표 기준)

| 판정 | 개수 |
|---|---|
| 완료 | 32 |
| 완료(브랜치·미빌드) | 4 |
| 부분 | 19 |
| 공백 | 15 |
| 모순 | 6 |
| 미확인 | 4 |
| 합계 | 80 행 |

### 확인 범위·남은 불확실성

- 실행 검증 없음. c2·cxl·02pre 는 커밋 문구상 미빌드 → "완료(브랜치·미빌드)"는 컴파일·시험 통과를 뜻하지 않음.
- 지정 ref 밖이라 안 본 것: c2-sb47·c2-sb54·c2-sb56·wk/af-sb54 등(§17 US 행에 영향). `af-preinstall` 은 `wk/af-preinstall` 로 읽음(§5 범위라 §11–17 판정에 쓰지 않음).
- 안 읽은 것: deploy.toml(시장별 배포 세트), UI 라우트, KILL_RELEASE 발행 권한, execd 대조 루프 본문, 데스크 점수 카드의 score.rs 행 노출.
- 도달성 판단 근거: 패키지 핀(`strategies/packages/*/strategy.toml` — S04 1.6.0·S03S 1.2.0·S04R 1.1.0·S06 1.1.0·S09 1.1.0·S10 1.1.0 = V2 공장 + V4/V5 → PM 변형 적용, S07·S08 = V1 공장 → PM 변형 미적용, S11 = V2 + IntradayMomentum → PM-MOM), `manage.rs::load`(:2101-2175).
