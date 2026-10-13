# TRADING-PIPELINE 코드 대조표 (1:1)

> 목표 명세 `plan/impl/TRADING-PIPELINE.md` 의 항목마다 지금 코드가 무엇을 하는지 줄 단위로 대조한 표. 요약·우선순위·담당은 그 문서 §18, 정민님 결정은 §19.
>
> - 대조일 2026-10-13 저녁, 읽기 전용(cargo·env·data 접근 없음). 실행으로 확인한 것은 없다 — **OK = 코드 존재 + 배포 패키지 도달 + 호출 경로까지 읽어서 확인**, 가동 실적·지연은 실측 아님.
> - 기준 코드: rel/20261013(ada257c59) + 그날 작업 브랜치(c2-preinstall·wk/af-preinstall·wk/02-preinstall·wk/02-starter·wk/2a-sb50cxl·wk/2a-d5band·wk/ec-sb52). 목록 밖 브랜치(wk/af-tiers·c2-sb47·c2-sb54·af-sb54·c2-sb56·wk/af-sb43)에만 있는 기능은 공백으로 셌다 — 통합(33) 뒤 재대조에서 바뀐다.
> - 표지: **OK** = 구현됨 · **OK**(브랜치·미빌드) = 작업 브랜치에만 있고 아직 빌드 안 됨 · △ 부분 · ✗ 공백 · ⚠ 모순(명세와 코드가 다름, 어느 쪽이 틀렸는지 비고) · ? 미확인.
> - 대조 뒤 담당자 정정: §12-2 '플레이북별 추가 트리거 소비자 0'은 c2 가 d87761984(오늘 묶음)에 이미 연결했다고 답함(manage.rs playbook_stop → propose_playbook_add). 대조가 그 이전 코드를 읽은 것으로 보이며 재대조에서 확인한다.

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
- 판정: 완료 / 부분 / 공백 / 모순(명세와 코드가 서로 다른 사실을 말함 — 대개 명세 정정 대상). 영향: 상/중/하(수익·정확성).

---

### §1 데이터 수집

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §1-1 | KR D1 = KRX Open API, 08:15 아침 연쇄, 늦으면 09:20 | `scripts/ops/bin/kr-morning-chain.cmd:1-60`(rel) → `ingest_daily.py --provider krx`(보드 전체). 예약 `STOCK Ingest D1 KR morning` 08:15(+09:20 재시도, 체인 주석). 미발행 = 종료 5 | **OK** | 상 | 체인 뒤 단계: 1b regular_session_values → setup_facts → screen_inputs → market_context → analysis_universe → core_screen → daily_values |
| §1-1 | US D1 = KIS HHDFS76240000, 07:15 잠정 / 20:20 확정 | `python/stockbot_io/providers/us/kis_daily.py`(rel). 예약: `Ingest D1 US` 07:00 · `US atlas` 07:15 · `US retry` 08:00 · `US final` 20:20 | **OK** | 중 | **명세 시각 부정확**: 러너 유니버스 수집은 07:00(애프터 도중, 거래량 r0), 07:15 는 아틀라스 |
| §1-1 | 정규장 거래량(regular_session_values.v1) → 셋업 커널 거래량 | derive.rs:147-159: 평균 거래량·돌파 거래량비·ZONES·CONFLUENCE 도 정규장 레인, 모르면 `volume_basis=DAILY[:REGULAR_VOLUME_UNKNOWN]`; 셋업만 미판정(derive.rs:111,516). 반영 유예 120 s(`regular_session_values.rs:33`). 생산 kr-morning-chain.cmd:14,44 · minute-kr-daily.cmd:12 | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 주봉 존 거래량은 공식 거래량 그대로(derive.rs:156-159). **KR/US 비대칭**: 생산자 KR 전용, US 레인은 `volume_basis=DAILY`(애프터 포함, derive.rs:155) · (10-13: **셋업만** 정규장. `FEATURE.avg_volume_20`·돌파 거래량비·ZONES 는 공식 일봉 거래량(애프터 포함) 그대로(derive.rs:110-112 "moving them is a later item"). 2026-09-14 이후 세션에만 대체. 정규장 값 채택 = 적재 + 15분(`stock-lake` daily_values.rs:58 DAILY_VALUE_ADMISSION_DELAY_NS) → 08:15 체인이면 S 의 셋업 판정 ≈08:35 이후, 09:20 재시도 경로면 ≈09:40(장중) — 명세 "늦으면 09:20" 에 +15분 빠짐) |
| §1-1 | KR M1 = KIS WS(HOT) + REST 매분 테이프 → 진입 가격·확인·PM | `rust/stock-stream/src/tape.rs:1-25,113-136`(rel): HOT 전 종목 FHKST03010200 매분 → `bars_rest`; S1 은 WS. 러너 레인 = 테이프 하나 | △ 부분 | 상 | 테이프는 **첫 키만**(collector.rs:74-78, 1372-1373). 용량 문제는 §1 '판단 지연 0' 행. 실 deploy.toml 의 `OHLCV.M1` 표(레인 원천 M1) 미확인 |
| §1-1 | US S1 = KIS WS 키별 40칸 → US M1 롤업(SB-47) | WS 40칸×키(collector.rs:11, 67-73, rel), stream_coverage(rel). US M1 롤업은 c2-sb47(목록 밖) | △ 부분 | 상 | US 판단 = M15 단일(`US_PRICE_LANE_IS_TRIGGER_TF`, S04 1.6.0 머리말). 02s STARTER_ENTRY 는 칸 순서만 |
| §1-1 | 호가 10단계(WS H0STASP0 / REST 15분) → 스프레드·피벗 매도잔량 기록 → 호가 사실 | lake `quotes.v2` = 최우선 호가 + 상위 5단 잔량 합(`stock-stream/README.md` quotes 행, rel). REST 호가 = M15 경계 + 진입 대기 종목 수 초 간격(tape.rs:113-136, pending_book). 러너: 호가 없음/30 s 초과 = `DATA_NOT_READY`(plan.rs:61), 스프레드 > 50 bp = 기록만(plan.rs:66,3757-3763) | △ 부분 | 중 | **명세 오류**: 저장은 10단계가 아니라 1단 + 5단 합(10단계는 데스크 live). 피벗 매도잔량 사실 없음. 호가가 진입 **필수 입력**인 점 명세 소비 칸에 없음 |
| §1-1 | 순위 KR·US 매분 → rank_snap → S11·intraday_rank·sector_hot_count | `stock-stream/src/ranks.rs:1-45,78,93-105`(rel): KR VOLUME·FLUCT 보드(0001/1001)별 30줄, US_UP·US_AMOUNT; 러너 `composition/ranks.rs:47` 150 s 지나면 stale; 소비 `score_inputs.rs` intraday_rank·sector_hot_count, `discovery.rs` INTRADAY_MOMENTUM_V1 | **OK** | 중 | 수집 켜짐 = `deploy.rs:201,2039` `[collector] ranks` — **실 deploy.toml 미확인**(example 에 없음). 보드별 30위까지만 보임. 순위 폴은 둘째 키(collector.rs:1406-1425). US 목록은 시장 필터로 US 창에서만 폴(1407-1414) — US MOM 실제 발화는 미확인(명세 SB-65) |
| §1-1 | VI 10초 폴 → 진입 보류 X-3, 다리 | `stock-stream/src/vi.rs:10-15,85-87,158-168`(rel): FHKST01010100, 10 s 또는 ⌈대상/4⌉ s 로 늘어남, 4콜/s; 러너 VI 30 s 초과 = `VI_UNKNOWN` → `DATA_NOT_READY`(plan.rs 표 3행) | △ 부분 | 상 | **용량**: VI 대상 = 보유·주문·진입 대기·시나리오 준비 후보 전부. 대상 > ~120 이면 주기 > 30 s → 근접 순 뒤쪽 후보는 **첫 트리거 틱이** VI_UNKNOWN 으로 DATA_NOT_READY. 거절 뒤 그 후보는 PENDING_ENTRY 로 올라 소켓·pending_book·VI 앞줄을 받고 다음 분 재트리거(hot_set.rs "Pending entries") → 놓침이 아니라 ≈1분 진입 지연(판단 지연 0 위반). 다리(사다리)의 VI 보류는 미확인 |
| §1-1 | KR 공시 = DART 목록 전 종목 + 보유·HOT 300초 폴 | `composition/disclosure.rs:11-36`(rel), 예약 `STOCK Data runner_inputs disclosures_kr` 07:00부터 5분 반복 12시간(hot_demand 대상), `ACC inputs KR` 19:30(전 종목 목록) | **OK** | 상 | 폴 = 07:00–19:00 KST. 폴 침묵은 A11 창 '깨끗' 증명 아님(정직) |
| §1-1 | US 공시 = SEC 8-K + 영수증(SB-54) → catalyst·no_news·청산 | 수집: 예약 `runner_inputs disclosures_us` 18:00부터 5분 반복 14시간. 판단: `disclosure.rs:38-44` US = `NotApplicable`; c2 3800ffae0 catalyst = `US_8K_NOT_WIRED` | ✗ 공백 | 상 | 수집만, 판단 연결 0. SB-54 는 목록 밖 브랜치 |
| §1-1 | KR 수급(외국인·기관·개인, 공매도, 신용) → 점수 기록 행·flow 축(SB-64) | 기록 행 9개 `composition/kr_flow.rs:1-26,84-95,429-458` → 러너 `runner.rs:4040,6394-6406,7913-7920` → `score.rs:1261-1302` RECORD_ROWS → `plan.rs:3963-3972,4095-4113`(score_rec_*). 신용 원천 `stock-stream --credit-daily`(`bin/stock-stream.rs:73,828-841`) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 보유 관리 flow 축 소비자 없음(manage.rs 검색 0). `--credit-daily` 예약이 저장소에 없음 · (10-13: 명세 '장후'와 달리 장중 4회도 수집 중(문서 밖)) |
| §1-1 | 프로그램 매매 KR → 기록 행 | `kr_flow.rs:72-75,102-104,543-566` program_rows; `runner_inputs.rs:202` FLOW_SETS; 생산 `scripts/ops/data_jobs/symbol_features.py:13,50`(kr_flow 20:30) | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 값 = 직전 세션 일별(장중 아님 — 명세 정정). `kr_flow.rs:72-77` 주석 낡음 |
| §1-1 | 업종지수 장중 KR(KIS 46) → 섹터 열기 원천(SB-64) | 수집 `stock-stream/src/sector_index.rs:1-20`(46 업종 + 0001/1001, 60 s, 둘째 키 `collector.rs:1490-1505`) → `quotes.rs:119,192,293` → `runner.rs:9231-9238` → 기록 행 `runner.rs:7898-7912`; 오늘 섹터 수익 `runner.rs:7919-7945`·`sector_index.rs:432-480` | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 섹터 열기 4입력 중 3개가 지수, `sector_hot_count`·`sector_leader_rank` 는 구성원 기준(`score_inputs.rs:28-34`). `score_inputs.rs:47-49` 주석 낡음 · (10-13: 명세 일치(목표)) |
| §1-1 | 섹터 ETF US 11종 **실시간** → 섹터 열기·국면 | 일봉 `scripts/ops/bin/us-daily-final.cmd:10,25`(reference_etfs 20:20) → RS 2행 `derive_sector.rs:14-24`; 장중 SPDR 11 + SPY·QQQ 60 s `sector_index.rs:22-27,89` → `runner.rs:7919-7945`; 섹터 국면 기록만(`derive_sector.rs:35-45`) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 쪽 낡음(§1 64행 '일 1회·실시간 아님'). US 폴은 US 창 REST 테이프가 켜져야 돎(`collector.rs:1900-1903`, 실 deploy.toml 미확인) · (10-13: **명세 오류**: 판단 경로는 섹터 ETF 를 쓰지 않음, 실시간 아님) |
| §1-1 | 지수 D1 KR·US, 확정 18:30(KR) → RS·국면·폭 | ingest_benchmarks.py:107-120 `KR_INDEX_FINAL_HOUR=(18,30)`, 415-418 18:30 전 실행 거부; ingest_daily.py:32-34,575-586(KOSDAQ 보드 지수 605-610). 개정 = 창 재수집·값 다르면 revision+1 | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** **KR/US 비대칭**: 18:30 커서 KR 전용, US 는 07:15 잠정/20:20 확정 재관측(us-daily-final.cmd) · (10-13: KOSDAQ 기준지수 없음(SB-56, c2-sb56 목록 밖). SB-66(2a-idxfix)은 데스크 캐시 쪽) |
| §1-1 | 재무·펀더멘털 → 관측 태그(가중 0) | 수집 ingest_fundamentals.py·dart_fundamentals.py·sec_fsds.py·stock-analysis piotroski.rs; 점수표에 재무 행 없음 | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 깊이 미검증(관측 태그 소비처 미추적) · (10-13: 깊이 미검증) |
| §1-1 | 기업행위 → 수정주가·포지션 재기준 | manage.rs:804-817,970-972 `CORPORATE_ACTION_REFUSED/PENDING/SUSPECTED`; 가격 기준 뷰 derive.rs(재독 안 함) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · (10-13: factor 없는 행위 = 레인 절단 → 셋업 미판정(§3 모순 행)) |
| §1-1 | 매물대 = lake M1 + 크레온 5분, 일 1회 빌드 → 레벨 근거 E2 | 리더 VolumeProfileBook(volume_profiles.rs:315), derive.rs:1520 from_lake, runner.rs:6381 refresh, 60세션(derive.rs:622); 생산자 래퍼 끝 minute-kr-daily.cmd:16(`--last-sessions 3`)·minute-us.cmd:15 | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 예약 작업 정의는 저장소에 없음(data_requirements.py:179 이름만) — `C:\stock\bin` 배포 확인 필요. M1 적재 종목만(KR 상위 4,000, US 500) 밖은 `vp_evidence=NOT_READY`. **KR/US 비대칭**: US 500 vs KR 4,000, KR 만 크레온 M5 · (10-13: **일 1회 빌드 생산자 없음**(1회성 백필만) → 백필 뒤 새 세션 프로필이 안 쌓여 창이 낡음. 크레온 = 상폐 없음(생존편향, source_revision 기록)) |
| §1-1 | 애프터마켓 분봉 KR(bars_ext) → AFTER_H_BREACH(SB-67) | 판단 소비 = `bars_rest_ext`(수집기 REST, 보유 한정): extended_tape.rs:1-25, runner.rs:8581-8601, manage.rs:10135-10150 `AFTER_H_BREACH`(손절 − 0.3 D1-ATR). `bars_ext` 는 데스크 차트만(chart.rs:190,3204) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** NXT 미수집(`NXT_NOT_COLLECTED/SUPPORTED`), 모의 계좌 확장 주문 미지원, 비보유 종목 확장 분봉 미사용. **KR/US 비대칭**: KR 16:00–20:00 J 만, US 프리·애프터; KR 15:40–16:00·NXT 안 읽음 · (10-13: 데이터셋 이름 명세 부정확) |
| §1-2 | PIT: 완료봉·available_at·occurred≤available≤ingested≤decision, DART 무시각 = 다음 세션, 정정 = revision | 이전 근거 유지 + extended_tape.rs:15-16(ingested_at_ns 이전 행만) | **OK** | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 호가·순위·VI 재독 안 함 |
| §1-2 | NO_TRADE ≠ MISSING, 1초·1분 공백 원인 | coverage.rs:44-47 S1(WS)만 NO_TRADE/NOT_WS_SUBSCRIBED/FEED_MISSING; 러너 lane_cause.rs:149 `WS_SLOT_FULL:<limit>` | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** KR REST M1 무거래 분은 행·원인 없음(`tape_age` 만). **KR/US 비대칭**: US 는 stream_coverage 초 단위 원인, KR 은 없음 · (10-13: S1(WS)만. **WS_SLOT_FULL 코드 없음**(구독 안 됨과 합쳐짐). REST M1 테이프의 무거래 분은 행 없음(원인 행 없음)) |
| §1-2 | 지수 일봉 확정값만 판단 입력(SB-66) | §1-1 지수 행과 같은 근거(ingest_benchmarks.py:107-120,415-418; ingest_daily.py:575-586) | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** **KR/US 비대칭**: 위 지수 행과 같음 · (10-13: 명세 내부 불일치: §1-2 는 규칙으로, §1-3 은 공백으로 적음. 판단 경로는 사실상 확정값, 규칙(18:30 커서·개정 창)은 목록 밖) |
| §1-2 | KR 분봉 시가·종가 단일가 거래량 귀속(SB-43b/43c) | 43b 수집 경로 고침: 백필 kis_minute.py:187-215 `closing_auction_relabel`, 실시간 fetch.rs:315-335 `relabel_closing_auction`; 이미 쌓인 것 move_closing_auction.py(1회성); 43c 크레온 접힘은 매물대 `vp_basis` 원인(derive.rs:606-612) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 시가 단일가(08:30–09:00) → 09:00 봉 귀속 규칙은 코드에서 못 찾음. KR 전용 개념 · (10-13: 매물대·RVOL·종가 위치가 의존) |
| §1-2 | 키 역할: 첫 키 = 판단 테이프, 둘째 키 = 순위·호가·VI·sweep | collector.rs:67-78, 1372-1380, 1406-1425(rel): 첫 키 = REST 테이프; 둘째 키(side_api) = pending-entry 호가·VI·**순위**("The ranking polls ride the second key", 1416)·데스크 live/sweep | **OK** | 하 | 명세와 일치. 수집기 모듈 주석(collector.rs:17-18, 704-708 "on the tape's client")은 낡음 — 코드가 이김 |
| §1 목표 | 판단 지연 0(제때) | tape.rs:1042-1072: 정규장 주기에서 **live 레인은 마감 시각 무시하고 전부** 폴, 첫 접촉만 50 s 예산; 8콜/s(첫 키). HOT 순서 = 근접 순(collector.rs:2283-2299) | △ 부분 | 상 | HOT live 레인 > ~400 이면 한 주기 > 60 s → 전 HOT 종목 M1 이 분 단위로 밀림(뒤쪽 = 근접도 낮은 쪽이지만 그 종목들의 트리거·시나리오·SESSION.ACTIVITY 도 지연). 둘째 키 예산은 테이프에 안 씀 |
| §1 목표 | 수집 데이터는 판단 어딘가에 쓰이거나 이유 기록 | 새 연결: 애프터 분봉(보유 한정), US 8-K no_news(disclosure.rs us_news_window·영수증), 업종지수; 수급 flow 축은 기록 행만 | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** '쓰이지 않음' 표지를 모은 목록 없음. **KR/US 비대칭**: US 8-K 영수증 없으면 `US_8K_COVERAGE_UNSTATED`; US block·청산·촉매는 D5 로 wk/5a-report 진행 중 · (10-13: SB-64·SB-54·SB-67) |

### §2 유니버스

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §2 | KR 시총 ≥ 500억 | `stock-strategy/src/universe.rs:64,67`(rel) GATE_MIN_MARKET_CAP_KRW · KR_UNIVERSE_RULE `kr_universe.cap-500eok.liquidity-10eok-mean20.2026-10-13`; 시총 = KRX 보드, 없으면 KIS 마스터(universe_gate.rs:20) | **OK** | 상 | |
| §2 | KR 20세션 공식 거래대금 평균 ≥ 10억, n≥5 = n 평균 + TURNOVER_MEAN_N:n, n<5 = TURNOVER_HISTORY_SHORT:n | `composition/universe_gate.rs:18-30,219`(rel), universe.rs:69,73,87-89; runner.rs:7720-7790 gate_kr_discoveries(admitted 에 TURNOVER_MEAN_N) | **OK** | 상 | close×volume 안 씀(공식 ACC_TRDVAL) |
| §2 | HARD 제외 = 거래정지·관리·투자위험·경고·정리매매 | universe_gate.rs:5,23(rel) — kr_status 관측; plan.rs 표 3행 A16 DESIGNATION_BLOCK 도 동일 5종 | **OK** | 상 | 관측 없음 = NOT_READY(통과 아님) |
| §2 | ETF·ETN 제외 | 명시 규칙 없음. KR 유니버스 = LAKE_D1(operator.example.toml:51; deploy.rs:1300-1333) = KRX 주식 보드(--provider krx). ETF 가 lake D1 에 안 들어온다는 것은 원천(주식 보드 엔드포인트) 특성에 따른 **추정, 미검증** | △ 부분 | 하 | 명시 제외 규칙 없음. 리츠·인프라펀드·투자회사·외국주·KDR 은 **포함**(f47f2a9eb) — 명세 미언급 |
| §2 | 우선주 포함 | 제외 규칙 없음(LAKE_D1 전 종목) | **OK** | 하 | |
| §2 | 영숫자 신형 코드(0047N0) 수용 | rel 2b05005a8(02 krcode 병합): analysis_request·ledger·review_market; 수집기 구독은 e454e7fb5 | **OK** | 하 | 러너 유니버스·lake 는 이전부터 보유(87종) |
| §2 | US 보통주(NASDAQ·NYSE·AMEX)·시총 ≥ $3억·20세션 ADV ≥ $1,000만 | `stock-strategy/src/us_universe.rs:47-55`(rel), 판본 생산자 `stock-host/src/us_universe.rs:12-20,131`(master 보통주 필터), 게이트 runner.rs:7799-7850 | **OK** | 상 | US 유니버스 = 월 판본 파일(deploy-20261006.ps1:246, 예약 `US universe monthly` 11-01) — 실 deploy.toml 경로 미확인 |
| §2 | US 도 n≥5 규칙(KR 과 같은) | rel: 20세션 전부 공식이어야 함(window.len()==20 ∧ unofficial==0 ∧ missing==0). 02 feceaf29a: us_floors_min, US_GATE_ADV_MIN_SESSIONS=5 | △ 부분 | 중 | 오늘 묶음(02) 들어가면 완료. 빌드 여부 미확인 |
| §2 | 월 판본 생산자와 게이트가 같은 함수 | 02 212b8344c us_liquidity_floor.v2 생산자도 n≥5 | △ 부분 | 중 | 파일은 다음 월 빌드(11-01)부터 적용 → 그 전 신규 상장 US 는 판본 밖 |
| §2 | 보유 종목은 판본에서 빠져도 유지 | deploy.rs:2686-2705(rel) keep_held + 경고 "the §2 gate stands before any new entry" | **OK** | 중 | 두 시장 공통 |
| §2 | 장중 MOM 경로도 같은 게이트 | runner.rs:7636-7690 → gate_kr_discoveries / gate_us_discoveries 가 셋업·MOM 신호 전부 거름(rel) | **OK** | 중 | 단 게이트 전 '러너 유니버스' 사전 필터(§3 S11 행) |
| §2 | 셋업 판정 범위 하한 KR 10억·US $1,000만(lake facts_floor) | `stock-analysis/src/setup_facts.rs:48-58`(rel) | **OK** | 하 | **lake setup_facts 작업·데스크 오버레이만** 적용. 러너 STRUCTURE.SETUPS 는 하한 없이 전 종목 판정 후 §2 게이트 — 두 경로 범위가 다름 |
| §2 공백 | setup_facts 하한 = 종가×거래량(공식 대금 아님, SB-70) | setup_facts.rs:134 turnover20 >= floor (turnover20 산식 미추적) | ✗ 공백 | 하 | 명세 일치, 세부 미검증 |
| §2 공백 | 유니버스 밖 순위 종목의 '왜 밖인지'(SB-59) | runner.rs:7642-7663: 러너 유니버스 밖 순위 종목은 outside_universe 개수만. 게이트 제외는 code+detail 기록(universe_excluded) | △ 부분 | 중 | |
| §2 목표 | 5거래일 안에 나올 수 있는가(참여율 1 %) | plan.rs:66 ADV 1 % 수량 상한 LIQUIDITY_DENY(rel) | **OK** | 중 | 유니버스 게이트가 아니라 사이징에서 |

### §3 발굴

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §3-1 | 완료 D1 마다 러너가 자기 D1 레인(260~310봉)으로 setups::scan → STRUCTURE.SETUPS, 규칙 .7 | derive.rs:67-112, 563-565(rel) SETUPS_WARMUP=260 · SETUPS_WINDOW=310(stock-analysis scan_setups.rs:46,50); SETUP_RULE "scan-setups.2026-10-13.7"(stock-data screen/setups.rs:76) | **OK** | 상 | 260봉 미만·창 절단은 아래 모순 행 |
| §3-1 | 33쌍 − A4(T2) − E2(T3) = 31쌍 | `stock-strategy/src/registry/policy.rs:70-99,500-575`(rel): 배포 규칙 쌍 12+2+7+2+4+1+1+2 = 31 | **OK** | 중 | 스캔은 33쌍 모두 게시(데스크·사실) |
| §3-1 | 후보 = READY ∧ E 의 0.5 ATR 안(추격 상한 안) ∧ 관측 전용 아님 | `stock-strategy/src/candidate_tags.rs:405-407`, `stock-data/src/screen/setups.rs:368-386`(rel) within_reach | **OK** | 중 | **명세 부정확**: 타이밍별. T1/T2/T3/T5 = E 아래 0.5 ATR ∧ E 위 추격 상한(돌파 3 %·눌림 1 %·스프링 1.5 %, setups.rs:300-331), T3 은 종가 ≥ X 추가, T4 = E−0.25 ATR ~ E+0.5 ATR, T6 = 제한 없음. OBSERVE_ONLY = 빈 목록 |
| §3-1 | 같은 종목 여러 쌍 = 쌍마다 후보, 한 종목 한 포지션 | scope D1_SETUP_<SETUP>_<Tn>(policy.rs:70-72); plan.rs 표 3행 INSTRUMENT_HELD/WORKING/TAKEN | **OK** | 중 | |
| §3-1 | 패키지 세트(S04 1.6.0 … S11 1.0.0) | deploy-20261006.ps1:226-228(rel), 각 strategy.toml | **OK** | 중 | S07/S08 = V1 공장, CONFLUENCE·REGIME·BREADTH 미선언. S04 1.6.0 머리말 "리드 46 결정 ③ 국장 전용"은 결정 ③(M1·M5 레인은 KR 만)을 가리키는 것으로 보이나 패키지 범위로 읽힐 소지 |
| §3-2 | 수집기 매분 순위 → rank_snap → 러너 유니버스 게이트 → 후보 OBSERVING → HOT | discovery.rs:131-176(rel), runner.rs:7636-7690, hot_set.rs(ENTRY_NEAR_CANDIDATE) | △ 부분 | 상 | 게이트 **전에** 러너 유니버스(배포 종목 목록, runner.rs:2460-2481) 밖 종목은 버려짐. 보드별 30위 밖은 안 보임. 종목·세션당 후보 1개. 실 deploy [collector] ranks 미확인 |
| §3-2 | 승격 = 하한 통과 하나(결정 h), 등락률·RVOL·섹터는 기록·점수 | discovery.rs:144-150 "Nothing else filters" | **OK** | 중 | |
| §3-2 | MOM 측정 경고 → 촉매 0.25 로 점수에서 거름 | score.rs:897-910 MOM catalyst 250,000 | △ 부분 | 중 | **US 비대칭**: KR 은 당일 공시 없으면 촉매 0 → 0.25 감점, US 는 US_8K_NOT_WIRED 로 분모에서 빠짐 → 같은 조건이면 US 점수가 높게 나옴. 결정 대기(§19-3) |
| §3-3 | 데스크 종목 검색 = 같은 커널 → of_pair → V2 공장 → DESK_PATTERN, 러너 후보 우선 | `stock-host/src/surface_http/desk_pattern.rs:1-40,63,172`(rel) | △ 부분 | 중 | 레벨 = LevelInput::Absent(LEVEL_FACT_MISSING:CONFLUENCE_NOT_IN_RUNNER_FACTS) → X·H 가 러너(띠 규칙)와 다를 수 있음; 판정은 데스크 하한(facts_floor) 적용 → **'봇이 보는 그대로' 아님** |
| §3-3 | 맞는 쌍 없음 = NO_SETUP_MATCH + 가장 가까운 셋업·빠진 조건(SB-69) | desk_pattern.rs:34,230(rel): NO_SETUP_MATCH + 판정 수만 | △ 부분 | 하 | SB-69 부분 없음 |
| §3-4 | 장중 M15 완료봉 '돌파 임박' 재판정 | 없음(D1 마다 1회) | ✗ 공백 | 상 | 명세 일치 |
| §3-4 | HOT 근접 순 우선순위 필요 | `composition/hot_set.rs` 머리말 "Precedence inside a rank"(rel): priority + distance_bp → urgency; 소켓 배분·테이프 순서(collector.rs:2283-2299)·VI 순서(vi.rs:81,509-535) 모두 사용 | △ 부분 | 중 | **명세 정정**(§3-4·§9-4 "필요/확인 필요"): 정렬 자체는 구현됨. 다만 distance_bp 는 패키지 `entry.trigger_tf` 의 최신 완료봉 기준 = KR 셋업 패키지 전부 **M15**(price_tf M1 아님) → 근접 순위가 15분마다만 갱신. OBSERVING 은 거리 없음 → 뒤로 |
| §3-4 | HOT 수용량(테이프 ≈ 400/분, 후보 1,691) | §1 '판단 지연 0' 행 + VI 행 | ✗ 공백 | 상 | 용량 확대(둘째 키 테이프 분담 등)·M1 폴 대상 제한 규칙 없음 |
| §3 목표 | 급등 소형주·신규 상장 놓치지 않기 ↔ 셋업 판정 조건 | derive.rs:34-37,67-95(rel): 260봉 쌓이기 전 STRUCTURE.SETUPS 미게시, 310봉 창 안 가격 절단(factor 없는 행위·KR 가격제한 밖 종가)·20일 넘는 달력 공백 = PRICE_BREAK_OR_GAP_IN_WINDOW 미판정 | ⚠ 모순 | 상 | §2 는 n≥5 신규 상장을 받는데 31쌍 발굴은 상장 ~1년 뒤부터, 감자·유증·장기 정지 종목은 창 지날 때까지 제외 — PB-MOM 만 잡을 수 있음. 명세 어디에도 없음 |

### §4 셋업·패턴 판정

| § | 목표 항목 | 현재 구현 | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| §4 | 셋업 = 기하, t−1 까지 구조, t 는 발화·근접·무효 | stock-data screen/setups.rs 머리말 규칙 .4(rel) "a base … ends on the bar before the judged one" | **OK** | 중 | |
| §4 | READY / WATCH / 판정 불가(MISSING 품질 행 — 0 아님) | setups.rs:158-170 Bucket; derive.rs:411-422 setups_judged=false + setups_unjudged(PRICE_BREAK_OR_GAP_IN_WINDOW · REGULAR_VOLUME_UNKNOWN) | △ 부분 | 중 | 워밍업 미달(<260봉)은 **사실 자체가 없음** — 러너에 종목별 원인 행 없음(데스크만 D1_HISTORY_SHORT:n). '모르는 값 금지' 부분 위반 |
| §4 | A3 bases_v2(.6) + .7 판정 봉 저가 ≤ H 면 셋업 아님 | setups.rs:71-76, 2513-2568(rel) | **OK** | 중 | |
| §4 | 같은 커널을 러너·lake 거울·데스크가 씀 | 러너 derive.rs setups::scan, lake stock-analysis setup-facts, 데스크 scan_with_geometry(chart/setups.rs, desk_pattern.rs) | △ 부분 | 중 | 커널은 같지만 입력이 다름: lake·데스크는 하한(facts_floor) 적용, 러너는 없음; 데스크는 CONFLUENCE 없음 |
| §4 공백 | STRUCTURE.TIERS(M15·H1·D1/W1 정렬) — af 생산자 완료, 점수 소비 다음 판 | 커널 tiers.rs:49 TIERS_RULE, derive_tiers.rs:64 daily_tiers, derive.rs:2537,2677-2693(D1), 3482-3519(M15·H1 완료봉마다); 소비 runner.rs:8490-8555 → score.rs:62-72,315-319; 선언 S04 1.6.1 toml:137 외 | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 점수 한정(진입 차단·보유 관리 소비자 없음, PB-REV·PB-MOM 의도적 제외) · (10-13: **명세 표현 오류**: "af 생산자 완료"는 오늘 세트 밖·미컴파일 브랜치) |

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

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 7-1 | E = 셋업 진입가(T4 틱 아래, 그 외 틱 위) | `stock-strategy/src/lifecycle/factory/v2.rs:583-607` (rel) | **OK** | 하 | MOM 은 앵커 E 틱 위(:635) |
| 7-1 | X 띠 규칙: CONFLUENCE 지지 띠 중 폭 상한 안 가장 깊은 띠 하단 × (1−50 bp), 없으면 셋업 X | `v2.rs:423-426, 677-722` band_x / usable_bands (rel); 입력 `discovery.rs:1280` confluence_bands | **OK** | 중 | BROKEN 제외, `X < lo ∧ hi < E` 엄격. CONFLUENCE 는 anchor=현재가 기준 아래 띠만 게시(derive.rs:26) → 가격 아래 띠만 후보. af(46d737da0 PER_TF 폭·cea5095fc 매물대)가 띠를 바꿔 X·다리가 움직임 — "리드 승인 시" 조건부 |
| 7-1 | X 위 하락 = 정상 눌림(2·3차 다리 자리) | 다리 `manage.rs:9405-9430` (c2) / PULL T4 무장 `close > X(1−b)` `stock-data/src/structure/playbook_entry.rs:192-195` (rel) | **OK** | 하 | |
| 7-1 | H = X − ⌈0.5 ATR⌉ | `v2.rs:463` hard_stop, 패키지 `hard_stop_cushion_atr = 0.5` | **OK** | 하 | MOM 쿠션 ATR = M3 ATR14, 부족 시 D1(`MOM_ATR_D1_FALLBACK`, v2.rs:153-170) |
| 7-1 | 장중 체결가 H 터치 = 즉시 보호 청산 | 진입 전 `setup_x_broken`(트리거 TF 저가 ≤ H) `scan.rs:2826-2832` (c2); 보유 중 ③ `manage.rs:446` 문서 (c2) | **OK** | 하 | 보유 중 H 는 kill·A11·VI 무관(문서) |
| 7-1 | 1R = 계획 평단 − H | 단일 `plan.rs:2934` risk = limit − H (c2); 사다리 Σqᵢ(pᵢ−H) `swing_ladder.rs` (rel); PM `playbook_risk` avg − initial_stop `manage.rs`(c2 0a848c287) | **OK** | 하 | |
| 7-1 | X 는 종가 확인(D1 종가 < X(1−50 bp)) → EXIT_BY_AVG | `manage.rs:448-449` (c2): KR 종가 단일가 창의 최신 체결가, US 15:55 ET 고정 시각 체결가로 판정 | △ 부분 | 중 | **스펙 문구 ≠ 코드 사실**: "D1 종가"가 아니라 마감 근사 체결가(문서화된 근사). 평단 아래 STOP_LOSS / 위 TAKE_PROFIT 분기는 일치 |
| 7-1 | X(논지) vs H(최후 방어선) 구분 | 위 두 행 | **OK** | 하 | |
| 7-1 | 다리 대상 = PB-PULL T4 | 공장은 PULL+T4 전부 다리 계산 `v2.rs:479-489`; 사다리 사이징은 `SETUP_LADDER_PAIRS`(C4·D2·D3) + C3 프로필(KR)만 `plan.rs:1541-1546` (c2), `swing_ladder.rs:809-813` (rel) | △ 부분 | 중 | C2×2·C6·D1(T4)은 다리가 시나리오에 얼어 있으나 쓰이지 않음(단일 진입). §7-2 "나머지 단일"과는 일치 → §7-1 문구가 넓음. 확대는 §19-5 대기 |
| 7-1 | 2·3차 = X~E 사이 가장 강한 띠, 0.5 ATR 간격 | `v2.rs:743-783` pick_legs (rel) | **OK** | 하 | 띠 상단 가격, 동률=깊은 쪽. 띠 없으면 기하 `(E+X)/2`, `X+(E−X)/4` + `ladder_levels_fallback` |
| 7-1 | 금액 1:2:2 | S03S 1.2.0 toml:216-223 (`C3_SMA50_FIRST_TOUCH:T4`, KR, [1,2,2]) | △ 부분 | 중 | C3 KR 한정(§7-2 표와는 일치, §7-1 일반 문구보다 좁음). C4·D2·D3 는 수량 균등 |
| 7-1 | 세 다리 뒤 H 계획손실 = NAV 4 % × 등급 단계 | 프로필 `plan.rs:2873-2884, 3315-3317` (c2) | △ 부분 | 중 | **C3 프로필만**. C4·D2·D3 균등 사다리는 1R = 50 bp × 단계(`plan.rs:3118`) — 같은 "사다리"인데 위험 예산 8배 차 |
| 7-1 | 30 % = 세 다리 합 상한 | 프로필 `plan.rs:3284` (profile 30 %), 균등 `plan.rs:3092` (per_instrument 30 %, c2) | **OK** | 하 | |
| 7-1 | X10: 갭 관통 시 X 위면 더 싼 체결, X 아래면 폐기 | `manage.rs:9405-9430` floor = max(X 고정, stop) (c2; rel 9257) | **OK** | 중 | **문서화 안 된 동작**: 다리는 상시 휴식 주문이 아님 — 가격이 다리 위 `LEG_ARMING_BAND_BP` 100 bp 안에 오거나 관통할 때 그 print 로 발주(manage.rs:680). 보유 lot 은 OPEN_POSITION 최우선 HOT 이라 print 공급 |
| 7-1 | 미체결 TTL 5거래일 | `factory.rs:1344-1358` queue_expiry (rel), scan TTL 단계 4 | **OK** | 하 | 기준 = **후보 생성 시각**(시나리오 부착 아님) → 시나리오가 늦게 붙은 후보는 실효 창이 짧음 |
| 7-1 | 체결 뒤 시간 규칙 없음 | 다리: 균등 사다리 = 시나리오 Horizon(`ladder_horizon_ns`)까지, 프로필 = `leg_ttl_sessions 20` (manage.rs:452 c2, S03S toml:223) | ⚠ 모순 | 중 | 1차 체결 뒤에도 미체결 다리에 시간 만료 존재(균등 사다리는 생성 후 5거래일). ⑧ `bars_held` 언급(§13 범위, 미확인) |
| 7-1 | 종결 사유 7종 | `stock-domain/src/candidate.rs:198-213` | **OK** | 하 | |
| 7-1 | 폭 상한 (E−H) > 8 %E → STOP_TOO_WIDE, C3 프로필 30 % | `v2.rs:397-401, 463-471`; plan `x_width_refusal` anchor=E | **OK** | 중 | BRK-PB 변형은 E−H ≈ 1 ATR + 버퍼 → ATR ≳ 7.5 % 종목은 공장에서 STOP_TOO_WIDE (고변동 돌파 뒤 눌림 차단) — §19-6 보고 대상 |
| 7-1 | stale·도달 범위 = 기록만 | `v2.rs:472-474` | **OK** | 하 | |
| 7-2 | PB-BRK: A1·A2·A3×4·A5·A6·A7·A8·A9, E=피벗, X=띠 규칙 | `playbook/mod.rs:147-158`, S04 1.6.0 `D1_SETUPS_BREAKOUT_V2`(A4 제외) | **OK** | 하 | A5 T2·T3, A8 T3 |
| 7-2 | PB-BRK 실패 돌파 청산(§13 ③) 배선 | rel: 없음. c2 55704f7f2 신설 — `manage.rs:4580-4650` failed_breakout/breakout_failed, 배선 `:8333-8360`, 피벗 고정 `:5930` | △ 부분 | 중 | ① 돌파 봉 = 첫 체결 이전 마지막 M1(피벗 위 종가)인데 **M1 레인은 390봉(≈현 세션)만 보관**(runner.rs `setup_trigger_depths` 문서) → 다음 세션이면 봉을 못 찾아 `false`: 사실상 진입 세션 한정(피벗만 고정, 돌파 봉 저가는 고정 안 됨). ② 경로 = `early_exit` → `Judge::hold(Discretionary)` (`manage.rs:10906, 4840`): draining·truth stale·30분 stale·호가 없음/불량이면 보류(킬은 안 막음). H 가 백스톱. 스펙 §13 의 "보호 청산" 분류와 다름 |
| 7-2 | PB-BRK-PB = D1 종가 돌파 확정 뒤 | 단계 결정 `scan.rs:3039-3048` after_breakout(감지 시각), 공장 단계 `discovery.rs:1224-1249`, 카드 `plan.rs:3472-3490` (c2 2663a5c11·16c882d93); 트리거 커널 `stock-data/src/structure/playbook_entry.rs:228-238` (rel, c2 미변경) | ⚠ 모순 | 상 | **c2 가 만든 회귀**: 라우팅·카드·공장은 감지 시각(`created().occurred_at_ns` = `detected_at_ns`)을 쓰는데, `Rule::BrkPb` 는 돌파 D1 을 `lines.ready_at_ns`(시나리오 부착 시각, `scan.rs:3126-3134`) 이후에서만 찾음. (a) 2663a5c11 이 AfterBreakout 으로 짓는 시나리오는 D1 이 이미 E 위에서 닫힌 **뒤에** 부착되므로 그 봉(ts=개장)을 영영 못 찾음 → 구조상 arm=false. (b) First 단계 시나리오가 돌파일 개장 뒤 부착된 경우(그날 첫 M15 봉 뒤에야 레인이 생기는 종목 등 — 빈도 미측정): rel 은 Rule::Brk 로 M1 종가 > E 에 발화 가능했지만 c2 는 BrkPb 로 보내고 봉을 못 찾아 다음 D1 종가 > E 가 다시 나올 때까지 무장 안 됨(첫 눌림 놓침). 고칠 곳 = stock-data `Rule::BrkPb` 의 검색 기점(감지 시각을 Lines 에 넘기기) |
| 7-2 | PB-BRK-PB E = 돌파 띠 상단 | `v2.rs:583-607` E = 쌍의 피벗 그대로, X = (E−0.5ATR)(1−b) `:427-438`; 터치선 = E+0.5 ATR `playbook_entry.rs:240` | ⚠ 모순 | 중 | 스펙과 `playbook/mod.rs:106`("E = the top of the breakout band") 가 코드와 다름 — **스펙 오류**. 주문 상한 = 피벗 × 1.03 이므로 0.5 ATR > 3 % (ATR > 6 %) 종목은 띠 상단 터치 뒤 되찾기 종가가 E×1.03 위면 `chase_exceeded` 로 발화 보류 |
| 7-2 | BRK-PB 부착 뒤 확정 = 시나리오 개정 API(공백) | `scan.rs:3037-3038` 주석 "keeps the PB-BRK scenario X/H" (c2) | ✗ 공백 | 상 | 정상 흐름(부착 먼저, 돌파 나중)에서는 BRK-PB 진입이 베이스 저점 X·넓은 H 로 사이징 → 1R 분모 큼·수량 작음. 스펙이 인정한 공백 |
| 7-2 | PB-PULL: C1·C2×2·C3·C4·C5·C6·D1·D2·D3·E3·E4, X 띠 규칙 | `mod.rs:135-146`, `v2.rs:424` | **OK** | 하 | E3 T3·T6 둘 다 |
| 7-2 | 사다리 C3 KR 1:2:2, C4·D2·D3 균등, 나머지 단일 | `plan.rs:1541-1546` (c2), `swing_ladder.rs:809-813` | **OK** | 중 | |
| 7-2 | PB-RET B1·B2: E=레벨, X=E(1−b), 점수=BRK-PB 표 | `v2.rs:439-442`, `score.rs:1075` | **OK** | 하 | `plan.rs:3492-3494`·`grade_order` 주석 "PB-RET 카드 없음"은 낡음(실제 BRK-PB 표로 채점·문턱 적용) |
| 7-2 | PB-REV E1: X=스프링 저점 | `v2.rs:443` (셋업 X) | **OK** | 하 | S10 만 도달(E2 발굴 제외) |
| 7-2 | PB-EVT F1·F2·F3: V1 공장, 점수 B 고정 | S07/S08 `policy_refs = V1`; `score.rs:1103` Evt → None → `tiered` 기본값 | **OK** | 하 | 카드 없음 → 0.35 문턱 미적용 |
| 7-2 | PB-MOM: ORB/VWAP, X = M3 스윙 저점 또는 VWAP−30 bp, 세션 만료 | `v2.rs:444-451, 475-478`; `stock-data/src/intraday_momentum.rs:66` 30 bp; `discovery.rs:130-168` | **OK** | 하 | 발굴 문서는 "KR 유니버스로 제한"(discovery.rs:133-136); US 리스트는 폴링됨. US MOM 발화 여부 = SB-65(미확인) |
| 7-3 | 시나리오 개정(revision) — 존 넘을 때 새 E·X·H·다리 | `scan.rs:551, 594, 1041-1063` `SCENARIO_ALREADY_ATTACHED` (rel) | ✗ 공백 | 상 | 스펙 §18-1 1순위와 일치 |

### §8 점수·등급·배분

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 8 | score = Σwf/Σw(아는 행만), coverage | `stock-strategy/src/playbook/score.rs:1302-1381` (rel) | **OK** | 하 | |
| 8 | 모르는 행 = 분모 제외 + 원인 코드 | `score.rs:1318-1330`; `plan.rs:3690-3803` card_record (c2 3800ffae0: `CAUSE_NOT_PASSED`·`KNOWN_WITHOUT_F`) | **OK** | 하 | |
| 8 | 25표·합 10⁶·그룹 ≤ 0.25·rule .6 | `score.rs:85` SCORE_RULE `.2026-10-13.8`, `:38-49` | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** rule .8 — 명세 199행 정정 · (10-13: RET 는 BRK-PB 표 공유, EVT 없음) |
| 8 | Norm::Band 거래량 극단 감점 | `score.rs:111-126` | **OK** | 하 | |
| 8 | 등급 A≥0.75·B≥0.55·C≥0.35·D<0.35 | `score.rs:75-79, 1148-1158` | **OK** | 하 | |
| 8 | 0.35 = 유일한 점수 거르개 | `plan.rs:3067,3083-3127`(본진입), `:5318`(스타터); 아는 행 0 = `SCORE_COVERAGE_LOW` `plan.rs:3100-3115` | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 낡은 주석 `score.rs:96-99`, `plan.rs:3076-3078` · (10-13: **coverage < 0.5 → 무조건 B → 문턱 통과**. 생산자 결손이 많으면 거의 모든 카드가 B(점수 무관) — Shadow 에서 `score_coverage_low` 비율을 먼저 볼 것(실측 안 함). `score.rs:8-9` 머리 문서 "Nothing here gates an entry"는 낡음) |
| 8 | D = 진입 안 함 + "진입했다면" 기록(지표별 근거) | `plan.rs:2829-2860` (c2 973b810e1) | **OK** | 하 | 근거가 policy 행의 condition **문자열**(`evidence name=value`)로 직렬화 — 측정 쪽 파서 필요. 반사실 라벨러는 사유 필터 없이 모든 no-trade 행을 받음(`service/durable/valuation.rs:241-262`, `composition/valuation.rs:1045` refused_plan) → D 거절도 전방 라벨 대상 |
| 8 | coverage < 0.5 = B [리드] | `score.rs:18-25,93-94`: rule .8 에서 강제 B 폐지, COVERAGE_CAP_PPM 기록만 | ⚠ 모순 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 쪽 낡음(200행) — §18-1 #24 완료 · (10-13: 위 0.35 행과 같은 사항) |
| 8 | 위험 단계 A×1.25·B×1·C×0.75 (62/50/37 bp, 5/4/3 %) | `score.rs:90-96, 1260`; `plan.rs:2872-2874, 3663-3667` (c2) | **OK** | 하 | floor 반올림 일치. D×0.5 는 진입 안 하므로 기록만 |
| 8 | 배분: 같은 틱 등급→점수→우선순위 표→진입 키, 셋업·모멘텀 구분 없음 | `plan.rs:1808-1838` grade_order, `:2049-2054`, `:4851-4852`: 등급→점수(없음은 뒤)→진입 키 | ⚠ 모순 | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 쪽 낡음 — '우선순위 표' 단계 없음(리드 L5), 202행 정정 · (10-13: 등급·점수 단계는 구분 없음. 동점 처리 `capital_order` 는 셋업(순위표)→셋업(카탈로그)→기타 순 — 동점이면 셋업이 MOM 보다 앞. 카드 없는 초안(PB-EVT)은 B·점수 없음(B 중 맨 뒤)) |
| 8 | 틱이 다르면 먼저 트리거 | `plan.rs:140-141` 문서 (c2) | **OK** | 하 | |
| 8 | 재보정 n≥100·이동 상한·탐색 기록 | `surface_http/runtime/measure.rs:19,53-57,621-651` LOCKED 골격(셀별 n≥100, 상한 ±0.02/0.04/0.08, trial_registry 횟수) | △ 부분 | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 재보정 실행 작업(가중 이동 → 새 SCORE_RULE 판) 없음 · (10-13: 측정 전 단계라 정상) |
| 8 | 입력 생산자(RS·52주·no_news KR·돌파일 저가·거래량 배수·섹터 열기 3종·국면·폭) | `score_inputs.rs:1-46` (rel); `plan.rs:3575-3595` (c2 19ba3a5b1); runner `catalyst_today` (c2 runner.rs:7083-7158) | **OK** | 하 | KR `catalyst_today` 는 당일 공시가 안 보이면 `POLL_HOT_SET_ONLY`(모름) → 핫셋 밖 MOM 종목은 0.25 행 결손 |
| 8 | US no_news·catalyst = US_8K_NOT_WIRED | catalyst 만 남음(`score_geometry.rs:244-252`), no_news 연결됨 | △ 부분 | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** US catalyst 연결, 명세 204행 정정 · (10-13: 원인 표기 완료, 생산은 SB-54) |
| 8 | tiers·hold(.7) 다음 판 | 생산 `derive.rs:28,465,1436,2678-2688`(TIERS), `:717,4240-4249`(hold); 점수 `score.rs:62-72,317-320`; 소비 `runner.rs:8490-8504`, `plan.rs:3809-3830`; 선언 S04 1.6.1 `strategy.toml:137` 외 | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · (10-13: 스펙 인정) |

### §9 진입 트리거 (TF·정의 1 + 확인 1·지연·스타터·HOT)

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 9-1 | KR 가격 M1·확인 M5(M1 롤업)·관리 M15·구조 D1/W1 | 패키지 `[entry] price_tf/confirm_tf`; `scan.rs:3111-3125` (c2) | **OK** | 하 | S07/S08 은 V1(트리거 TF M15/M1, setup_entry 커널) |
| 9-1 | US = SB-47 전 M15 단일(`US_PRICE_LANE_IS_TRIGGER_TF`) | `playbook_entry.rs:46-50` (rel) = true; `scan.rs:3006-3019, 3113-3115` (c2) | 완료(현재 판) | 상 | 미장 판단 지연 최대 15분. 확인 레인 = 가격 레인(M15): 되찾기 커널은 M15 봉 위에서 돎(별도 M5 확인 없음). SB-47 러너 쪽은 이번 묶음에 없음(02s 는 칸 순위만) |
| 9-1 | 지연 목표 REST M1 ≤ 봉종가+60 s, WS ≤ 체결+5 s, 트리거→주문 30 s | 경로(아래 "판단 지연 경로" 절): 수집기 REST 테이프 8 calls/s(`stock-stream/src/rest.rs:53`) 근접 순 폴링(`collector.rs:2288-2341`) → settle 1 s(`tape.rs:188`) → LakeWriter 커밋 ≤ 5 s → 러너 tail probe 1 s(`lake_tail.rs:131`) → 러너 루프 50 ms(`local.rs:27`) → scan → plan(호가 ≤ 30 s) | △ 부분 | 상 | 상위 근접 종목은 목표 근처 가능(추정). 수요 > ≈480/분이면 한 바퀴 > 1분(1,691 후보 ≈ 3.5분 — **계산값, 실측 아님**). 소켓 밖 종목의 첫 트리거는 호가 30 s 초과로 DATA_NOT_READY → pending_book 수 초 폴 → 다음 분 재트리거 ⇒ 1~2분. 확인형(M5 되찾기)은 M5 완료까지 +최대 5분 |
| 9-1 | 지연 3시각(fact·decided·order) 기록 | fact id 에 occurred_at, 결정 decided_at, 주문 intent 시각 — 지연 전용 숫자 없음 | △ 부분 | 중 | §0-3 "진입 지연" 원인 분해에 쓸 명시 지표(예: decided−available, order−decided) 생산자 없음 |
| 9-2 | PB-BRK 무장 M1 종가 ≥ E − 0.5 ATR | `playbook_entry.rs:220-227` | **OK** | 하 | |
| 9-2 | PB-BRK 정의 M1 종가 > E, 확인 없음 | 같은 곳 | **OK** | 하 | close_location 기록만 |
| 9-2 | PB-BRK 주문 ⌊E(1+3 %)⌋ 시장성 지정가 | `plan.rs:2899-2920` chase_limit (Setup archetype Breakout 300 bp, `plan.rs:558-563`), 상한가 클램프 `:3962-3972` | **OK** | 하 | d5 에서 띠가 preflight 까지 전달 |
| 9-2 | PB-BRK-PB 무장 D1 돌파 확정 ∧ 가격 ≤ E+0.5 ATR | `playbook_entry.rs:228-241` | △ 부분 | 중 | §7-2 BRK-PB ready_at 행과 같은 결함 |
| 9-2 | PB-BRK-PB 정의 M5 띠 터치, 확인 M5 되찾기 | `playbook_entry.rs:242-259` | **OK** | 하 | 되찾기 바닥 = 시나리오 X(부착 전 BRK 시나리오면 베이스 저점) |
| 9-2 | PB-BRK-PB 주문 시장성 지정가 | Breakout 300 bp, E = 피벗 | △ 부분 | 중 | 고 ATR 종목은 `chase_exceeded` 로 발화 보류(§7-2 E 행) |
| 9-2 | PB-PULL T4 무장 종가 ≤ E+1 ATR ∧ > X | `playbook_entry.rs:192-195` (X×(1−b)) | **OK** | 하 | |
| 9-2 | PB-PULL T4 정의 E 휴식 지정가, 확인 (C3) 하방 압력 보류 해소 | `scan.rs:3227-3292` hold_verdict; S03S `can_trigger = "setup_fire AND NOT setup_hold"` | **OK** | 하 | 배포 세트의 유일한 AND(스펙 명시). C3 KR 밖 쌍은 hold 항상 FALSE |
| 9-2 | PB-PULL T4 주문 DAY 지정가 @E | `plan.rs:1451-1456` AtLine cap 0 | **OK** | 하 | 미체결 → WATCH, 다음 세션 재발화 |
| 9-2 | PB-PULL T3·T5·T6: M5 E 터치 + M5 되찾기, 시장성 | `playbook_entry.rs:196-219`; Pullback 100 bp | **OK** | 하 | |
| 9-2 | PB-RET: M5 E+50 bp 터치, retest hold, E 휴식 지정가 | `playbook_entry.rs:261-271` (`RETEST_TOUCH_BP` 50); B1/B2 = T4 → AtLine | **OK** | 중 | 스펙=코드. 다만 확인(되찾기) **뒤** E 휴식 지정가라 가격이 다시 E 로 내려와야 체결 — 설계 점검 대상 |
| 9-2 | PB-REV: M5 E 터치 + 되찾기, 시장성 | `playbook_entry.rs:196-219` Rule::Rev; S10 Recovery 150 bp | **OK** | 하 | volume_climax 기록 |
| 9-2 | PB-MOM: 순위 승격, ORB/VWAP M1, **시장성 지정가 3 %** | 트리거 `scan.rs:2959-2983` chase = IntradayMomentumV1 → Breakout 300 bp (c2); 주문 `plan.rs:2899-2901` setup 없음 → `LimitRule::Family(chase_archetype(family))`, `chase_archetype` `plan.rs:588` (Family 없음/F02 아님 → Pullback 100 bp) | ⚠ 모순 | 상 | **버그(무조건)**: Family 사실은 `DiscoveryKind::Breakout` 패키지가 있을 때만 생산(`discovery.rs:1770-1815`) — 배포 세트에 없음 → 모든 초안 `family = None` → MOM 지정가 ⌊E×1.01⌋. 트리거는 E×1.03 까지 발화 → E×1.01~1.03 구간 발화는 시장 아래 휴식 → 미체결이거나 되밀릴 때만 체결(review C X3 사례 재현). 예외: 복원된 옛 Family 사실이 남은 종목(미확인) |
| 9-2 | 기록만(RVOL·종가 위치·스프레드·호가·섹터·고갈) | `plan.rs:3825-3843` spread_record, `:2961-2963` rr_below_floor, `:2967` recorded_mult (c2) | **OK** | 하 | |
| 9-2 | 거르개 = 추격·가격제한·VI 60 s·킬·공시 block·세션·broker truth·NOT_READY·<0.35 | `plan.rs:47-73` 게이트 표 (c2); d5 preflight 검사 10 `PRICE_OUTSIDE_DAILY_LIMIT` (debe80e9d) | **OK** | 하 | 목록 밖 거르개: 호가 신선도 30 s·호가 not HEALTHY(데이터 NOT_READY 범주), 공시 block 90일 창, A16 지정 종목, 1주 미만 |
| 0-4/9 | 결정 h — plan·scan·preflight 에 곱수·AND 잔존 여부 | plan 곱수 기록만 `plan.rs:178-186, 2954-2967`, macro dial 기록; preflight 1–13 검사(`stock-execution/src/preflight.rs:39-53`)에 곱수·스프레드 없음; scan 가드는 단일 입력(S03S hold 제외) | 완료(진입 본경로) | 하 | 잔존: **스타터 AND 사슬**(아래 행), 불타기 스프레드 보류(`plan.rs:3435-3445` → manage pyramid_gate, §12 소유), 문서 잔재 — S04 1.6.0 toml `SESSION.ACTIVITY` 주석 "T2 는 RVOL 확인 없이는 발화 안 함"(현 `[entry]` 와 모순), `unknown_policy = DEGRADE_GRADE` 문자열(런타임 미해석 scan.rs:97-102), `runner.rs:4717` "20 % ÷ 0.5 %" |
| 9-3 | 스타터: T2 돌파 쌍, 계획 1R 의 1/3 | `takes_starter` `plan.rs:1610-1618` (T2만, MOM 제외); `split_quantities` ⌈Q/3⌉ `swing_ladder.rs:447`; 후보 필터 `runner.rs:9003-9075` (rel); `decide_starter` `swing_ladder.rs:406-440` | ⚠ 모순 | 중 | **스펙에 없는 AND 사슬**: S1 체결(PRINTS, 소켓 보유) 필요 ∧ 레거시 §3-3 후보 등급 A(`candidate_grade.rs` — 스크리너 적중·플레이북 50 컷) ∧ 소스 적격(HIDDEN_GEM/SWING_QUALITY·SEPA·MEGA) ∧ 가격이 E 아래 근접 밴드 안. §8 단일 점수와 별개인 두 번째 등급 체계 → 결정 h 와 충돌. 근접 밴드도 러너 사전필터는 Family 기준(Family 생산 없음 → 항상 100 bp, `runner.rs:9073`), plan_starters 재판정은 셋업 Breakout 300 bp(`plan.rs:4380-4395`) — 불일치. S04 1.6.0 T2 쌍만 도달 |
| 9-3/9-4 | 스타터 HOT 칸 `STARTER_ENTRY` | 02s `stock-feed/src/alloc.rs` rank 4, `hot_set.rs:354-358`, runner `starter` 힌트(+6208) | △ 부분 | 중 | **US 만**. KR 스타터 후보는 ENTRY_NEAR_CANDIDATE 순위 — 소켓(40칸/키)을 못 얻으면 PRINTS 없음 → 스타터 불가. alloc 스냅샷 v4→v5: 재기동 시 할당을 새로 함 |
| 9-4 | 칸 배정 보유>주문대기>진입대기>STARTER>근접>화면 | 02s `alloc.rs` DemandReason::rank | **OK** | 하 | 02s 통합 전 rel 은 STARTER 없음 |
| 9-4 | 근접(가격−E 거리) 순 HOT 우선순위 | urgency 워드 = tier·band(≤1 ATR)·setup_rank·distance `stock-stream/src/hot_demand.rs:146-179`; 계산 `hot_set.rs:369-398`; REST 테이프도 같은 순서 `collector.rs:2288-2341` (rel) | **OK** | 중 | 스펙 §9-4 "확인 필요"·§18-1 #3 "공백"은 **과대 — 이미 있음**(리드 46 10-12). 다만 근접은 2단(1 ATR 안/밖), 같은 띠 안에서는 자본 순위가 거리보다 먼저(0.9 ATR 떨어진 순위 1 이 0.1 ATR 의 순위 5 보다 앞). WS 칸 40/키(`alloc.rs:83`), 히스테리시스 50 bp |
| 9-4 | 테이프 수용량 ≈400종목/분 | `rest.rs:53` 8 calls/s ⇒ ≈480/분/클라이언트; `tape_targets` 는 수요 전부를 매 사이클 순서대로 | △ 부분 | 중 | 수요가 한도를 넘을 때 사이클 상한·키 분담 처리는 확인 못 함(tape.rs·collector.rs 에서 cycle/overrun 검색). 첫 접촉 종목은 개장부터 페이지 소급(KR 30행/호출) 비용 |

### §10 사이징·자본

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 10 | 수량 = ⌊base × risk_bp ÷ (10⁴ × (지정가 − H))⌋ | `plan.rs:2933-2976` (c2) | **OK** | 하 | |
| 10 | 지정가 = 최악 체결가(1R 초과 금지) | risk = limit − stop `plan.rs:2934` | **OK** | 하 | 사다리 첫 주문은 E 휴식 |
| 10 | risk_bp = 50 bp × 등급 단계 | `NAV_RISK_0P5PCT_V1` + `tiered` `plan.rs:2872` | **OK** | 하 | |
| 10 | 사다리 = L(NAV 4 %) × 등급, Σqᵢ(pᵢ−H) ≤ L | 프로필 `plan.rs:3315-3335`; 균등 사다리 `plan.rs:3118` = 1R 50 bp × 단계 | △ 부분 | 중 | **스펙 오류 또는 결정 필요**: L=4 % 는 C3 프로필만. C4·D2·D3 는 0.5 % |
| 10 | 감액 곱수(RR·등급·변동성·국면·과열·MacroDial·낙폭·연패) = 기록만 | `plan.rs:178-231, 2954-2967`, `recorded_mult` `:513` (c2) | **OK** | 하 | 낙폭·연패는 폐지(문서) |
| 10 | 종목당 30 % 전 종목 | c2 `plan.rs:534` `NOTIONAL_CAP_PPM = 300_000` (280347471) → arbitration per_instrument, 불타기 cap `manage.rs:496-500, 1277-1281`, 스타터 `size_starter_x`, 반사실, 데스크 `symbol_plan` | 완료(tonight base 포함) | 중 | **rel ada257c59 은 200_000(20 %)** (`C:\t\33-int\rust\stock-host\src\composition\plan.rs:532`). 280347471 은 20f3c507a 의 조상 → tonight base·d5 에 이미 들어 있음. 배포 설정이 덮어쓰지 않음(`PlanPolicy::v1` 상수). 문서 잔재 `runner.rs:4717`, `counterfactual.rs:324` "20 %" |
| 10 | ADV 1 % | `plan.rs:2985-3003` | **OK** | 하 | ADV 없으면 클립 안 함 + `adv_absent` |
| 10 | 호가단위·가격제한 | `chase_limit` 틱 내림 + 상한가 클램프 `plan.rs:3962-3972`; d5 `price_band` → preflight 검사 10 (69ee1728b, debe80e9d) | 완료(d5 통합 시) | 중 | 관리 매도·불타기는 띠 미전달(d5 커밋 메시지). 띠 모름 = 거부 없음 + `price_band_unknown:<cause>` |
| 10 | 현금 = 현금 − hard_reserved | arbitration 1회/계좌 스냅샷; 스타터는 이미 계획한 매수 차감(runner 단계 7) | **OK** | 하 | |
| 10 | 손절폭 넓다고 수량 줄이지 않음 | 위험 예산 식만 | **OK** | 하 | |
| 10 | 2·3차 다리 몫 미리 빼지 않음, 체결 때 가능한 수량만 | `plan.rs:131-132`(v1.15-b rule 3), 프로필 `cash: None` `:3331`; manage 조건부 청구·`cash_available` (`manage.rs:66-79` 문서) | **OK** | 하 | |
| 10 | 셋업별 동시 보유 상한 없음 | `plan.rs:148-155` `setup_cap_reached` 기록만 | **OK** | 하 | |
| 10 | heat·일손실·상관 = 표시만 | sector·pending 1,000,000 ppm(비구속) `plan.rs:256` | **OK** | 하 | 일손실·상관 표시 쪽은 §14 범위, 미확인 |
| 10 | KR·US 독립, Shadow 명목 ₩2,000만·$15,000, 모의 1억 | 계좌별 `PlanAccount`·`AccountKey` | △ 부분 | 하 | 구조는 독립. 금액 값은 배포 설정에 있어 이번에 읽지 않음(미확인) |
| 10 | 용량 지표(ADV·호가 깊이에 깎인 비율) | `adv_cap_qty`, `ladder_order_capped` 기록 — 비율 집계·호가 깊이 없음 | △ 부분 | 하 | 스펙 인정 공백 |
| 10 | capital_base 원가 기준 | 없음 | ✗ 공백 | 하 | 스펙 인정 공백 |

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

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 11 | broker write = execd 단독, 러너 = OrderIntent 만 | `manage.rs:307-316`("Plans": SELL 계획 → `ExecutionPlan::order`), `execution/kill_source.rs:5-12`(execd 가 송신 직전 재검사), rel | **OK** | 상 | 확인 범위 = 관리·execd 경로 문서와 구조. 러너 안 모든 송신 지점 전수 grep 은 안 함 |
| 11 | 데스크·LLM·스캐너 권한 0 | `surface_http/desk_pattern.rs:4`("display only, no order, no candidate"), `tests/surface_command.rs:648`(데스크 KILL_RELEASE allowed=false), rel | **OK** | 상 | LLM 경로는 이번 범위에서 읽지 않음 |
| 11 | preflight: 계좌 truth·세션·종목 상태·호가단위·매수가능·포지션 revision·호가 신선도 | `stock-execution/src/preflight.rs:31-55`(13검사 고정 순서: KILL·ACCOUNT_TRUTH·POSITION_TRUTH·RECONCILE_STATE·MODE_APPROVAL·SESSION·INSTRUMENT_STATUS·MARKET_FRESHNESS·QTY·TICK_LOT·BUYING_POWER·POSITION_REVISION·QUOTE_FRESHNESS), rel | **OK** | 상 | 모름 = 거부(fail-closed), 보호 청산은 `Warn::ProtectiveOverride` 로 통과 |
| 11 | preflight 가격띠(D-5: 지정가가 상·하한 밖이면 거부, 보호·시장가 제외) | d5 `debe80e9d` `stock-execution/src/preflight.rs` `PRICE_OUTSIDE_DAILY_LIMIT`(:243), 진입 `ExecutionPlan.price_band` 69ee1728b | **OK**(브랜치·미빌드) | 중 | **관리 쪽 매도·불타기·다리 주문은 띠를 싣지 않음**(69ee1728b 문구 "management sells and adds carry none yet") → 다리·불타기 지정가는 띠 검사 없이 나감 |
| 11 | idempotency(같은 결정 두 번 주문 금지) | `stock-execution/src/idempotency.rs`, `manage.rs:111-118`(단일 engine_delivery_seq), rel | **OK** | 상 | |
| 11 | venue: Shadow 반사실 체결 | `execution/shadow_adapter.rs`(2631줄), rel | **OK** | 상 | |
| 11 | venue: PAPER = KIS 모의 | `execution/kis_venue.rs`, `shadow_config.rs:2334-2343`(RunnerPaperAccount), rel | **OK** | 상 | |
| 11 | venue: 실계좌 = 토스 S5 | 없음 | ✗ 공백 | 하(지금) | 계획상 미구현·승인 경계. 대조 대상 아님 |
| 11 | 주문 FSM INTENT→PREFLIGHT→SUBMITTED→ACK→PARTIAL→FILLED/CANCELLED/REJECTED/UNKNOWN_RECOVERY(+PENDING_CANCEL), UNKNOWN 재전송 금지 | `stock-domain/src/execution.rs:73-96`(11단어), preflight check 4 RECONCILE_STATE, rel | **OK** | 상 | |
| 11 | 모의 = Shadow 와 같은 결정, 대회 종목(코스피200·코스닥150)만 | `shadow_config.rs:2334-2343`, `execution/kis_venue.rs:335-340`(HANTOO_MTB_2026, 201+150), rel | **OK** | 중 | |
| 11 | 전송 스위치 = deploy.toml `[[paper]] submit`, env 무시 | `shadow_config.rs:849,959-960,1204-1219`(KIS_PAPER_SUBMIT 무시 경고), rel | **OK** | 중 | 켜는 것은 운영 단계(코드 아님) |
| 11 | 정지: 보호 매도 살린 채, 취소 보낸 매수만 60 s 대기 | `service/drain_left.rs:39`(DRAIN_CANCEL_WINDOW_NS=60 s), `service.rs:2239`, rel | **OK** | 상 | |
| 11 | 재부팅 뒤 미체결 UNKNOWN → 일별주문 대조(5초) | `shadow_config.rs:310`(refresh_every_ms 5000), `manage.rs:208-222`, rel | **OK** | 중 | 확인 범위 = 설정·모듈 문서. driver 대조 루프 본문은 안 읽음 |
| 11 | SB-50: 상태 모르는 매수 → 추가 매수만 막고 매도는 확정분까지 | `manage.rs:771`(HoldReason), `:8631`(add_gate), `:9424`(재무장 금지), `execution/kis_venue.rs:153-158,2147`, rel | **OK** | 상 | |
| 11 | SB-50-CXL: 청산 매도와 같은 틱에 미확인 다리 취소 | cxl `66ee0b851..04c769787`: `manage.rs` `OrderTrack::at_venue` 에 UnknownRecovery 포함(:2219), `service/durable/tick.rs` judge_orders, `service/durable/chain.rs:70,1285,2415`, `execution/driver.rs:915` | **OK**(브랜치·미빌드) | 상 | execd 가 한 번 보내고 답은 적용 안 함(증거만). d5 미리보기 병합에도 들어 있음 |
| 11 | (스펙 누락) 시장성 지정가 미체결 잔량 N=10 s 뒤 취소 — STR-32 WP8 | runner.rs·manage.rs grep 결과 없음. 진입 DAY 지정가는 `ENTRY_WINDOW_CLOSED`(마감 1분 전, `manage.rs:543`)·VI 때만 철회, rel | ✗ 공백 | 중 | 트리거 시점 ⌊E×1.03⌋ 지정가가 하루 종일 걸려 있다가 **트리거가 확인하지 않은 나중 눌림에서 체결**될 수 있음 → 진입 의미가 STR-32 와 다름. TRADING-PIPELINE §11 에도 이 항목이 없음(스펙 누락) |

### §12 보유 관리 — 존 기준 시나리오 재생성

#### 12-1 상태 기계 표 (행마다 "오늘 코드가 하는 일" / "필요한 것")

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 (필요한 것) |
|---|---|---|---|---|---|
| 12-1 | 진입 직후: 계획 다리 유지, 손절 H 고정 | `manage.rs:3083` open_entry(정지 = 시나리오 H, 사다리 PlannedLadder), PM 트레일이 다리 대기 c2 `4ff2f4a6d` pm.rs `raise`(:270, `all_legs_filled`) | **OK**(브랜치·미빌드) | 상 | 단, ① 선제손절·③.42 역신호가 진입 직후부터 살아 있어 X 종가 확인 전에 청산할 수 있음(§13 모순 행) |
| 12-1 | 다리 남음 + X 위 하락 = 정상 눌림, 다리 체결, 스윙 트레일 금지 | PM-PULL: c2 pm.rs `breakeven_after_all_legs: true` + 트레일 다리 대기 → 맞음. PM-BRK(T2 스타터 사다리 lot): c2 pm.rs:163 `breakeven_after_all_legs: false` → 1R 에서 본절이 서고 그 아래 다리는 `LADDER_UNDER_STOP` 폐기(c2 manage.rs:9403, 9ef7a2f90 가 평단 기록) | △ 부분 | 중 | 스타터 lot 은 1R 도달이 곧 다리 포기. 의도(리드 46 "PM-BRK 의 1R")라면 스펙 행에 BRK 예외를 적어야 함 |
| 12-1 | +1R(다리 다 참) → 본절(평단+왕복), R = 고정 H 기준 | c2 `0a848c287` `playbook_risk(initial_stop, avg)`(c2 manage.rs:4652), pm.rs `breakeven_r_ppm 1R`, 왕복 30 bp(`ladder_breakeven_cost_bps`, S04 1.6.0 toml) | △ 부분 | 중 | PULL = 스펙대로. BRK = 다리 무관 1R. **MOM = 본절 없음**(pm.rs Mom `breakeven_r_ppm: None`). 스펙이 플레이북 구분 없이 적음(스펙 부정확) |
| 12-1 | 위 저항 존 접근(존 ± 0.3 ATR, M15): 다음 revision 준비(돌파형/거부형) | 집중관찰 구간은 H·X·다리·TP·스타터 main 에만(`manage.rs:414-435`, `focus_levels` :7861, `LevelKind::ALL`); X 외 구간은 어떤 결정도 바꾸지 않음(:430-432). manage.rs 는 `STRUCTURE.CONFLUENCE` 를 읽지 않음(grep 0; 러너 진입 쪽만 `runner.rs:1952-1974`) | ✗ 공백 | 상 | 필요: 보유 종목의 CONFLUENCE `res<k>_lo/hi/strength/state` 를 관리 판정이 읽고, 저항 띠 ± 0.3 ATR 를 새 LevelKind(RESISTANCE)로 집중관찰 |
| 12-1 | 저항 돌파(M15 종가 > 존 상단, M5 확인) → 불타기(직전 × 0.5, 30 %), 새 X = 넘은 존 하단, 새 H = X − 쿠션, stop ≥ 직전 | 오늘의 불타기 = V4 구조 불타기 `stock-position/src/policies/ladder.rs:188` propose_structural_add(일봉 HL 확정 ∧ D1 종가·현재가 > 진입 뒤 스윙 고점 ∧ 종가 ≤ EMA20 + 3 ATR ∧ **stop ≥ 평단**), 플레이북 lot 상한 1회(`policies/mod.rs:1053-1058`, pm.rs `max_adds: 1`), KR 만(`manage.rs:8165`). 추가 뒤 stop = new_avg − 1R/new_qty(reducer). X 는 진입 때 동결(`entry_structure_lo`, `manage.rs:2339`), 시나리오는 revision 1 만(`stock-strategy/src/lifecycle/scenario.rs:10,58`) | ✗ 공백 | 상 | 존 돌파 판정·새 X/H·revision 기록 모두 없음. 같은 바에서 손절 상향이 나오면 불타기는 그 바에 안 나옴(`policies/mod.rs:1034-1043` 상향 우선). 설계 = 아래 §12-D |
| 12-1 | 저항 거부(M15 종가 < 존 하단 − 버퍼) → 트레일을 M15 스윙 저점으로 조임 | PM 트레일은 거부와 무관하게 항상 "최신 확정 M15 스윙 저점"(c2 `playbook_stop` c2 manage.rs:4473, pm.rs `raise`). PULL 은 본절(1R) 뒤 EMA21 로 바뀌면 M15 스윙 저점을 더 제안하지 않음(pm.rs `if switched {…} else if …`) | △ 부분 | 중 | 거부 사건을 판정하지 않음. PULL 의 1R 이후 구간에서는 거부가 와도 조이지 못함 |
| 12-1 | 새 지지(넘은 옛 저항) 되돌림 + M5 되찾기 → 재진입 불타기(BRK-PB 형) | c2 pm.rs:95 `AddTrigger::BreakoutPullbackReclaim` 선언만 — stock-host·stock-position 어디에도 소비자 없음(c2 grep) | ✗ 공백 | 상 | 불타기는 일봉 HL 을 요구하므로 장중 되찾기로는 나올 수 없음 |
| 12-1 | 구조 진행 +3R → D1 EMA10(BRK)/EMA21(PULL) | BRK: pm.rs `switch_r_ppm 3R`, EMA10 → 맞음. PULL: `switch_r_ppm: None` = **본절(1R) 서는 순간 EMA21 전환** | ⚠ 모순 | 중 | 코드가 STR-32 §2 표("PM-PULL … 트레일 = M15 스윙 저점 → D1 EMA21", 3R 없음)를 따름 → **스펙 오류**(PULL 에 +3R 을 붙임) |
| 12-1 | 새 지지 이탈(D1 종가 < X) → EXIT_BY_AVG | `x_close_check` `manage.rs:11059`, `exit_by_avg` :11121 — X = 진입 때 동결된 `entry_structure_lo` | △ 부분 | 상 | EXIT_BY_AVG 자체는 동작(진입 X 기준). "새 지지"의 X 는 생기지 않으므로, 존을 몇 개 넘어도 X 판정은 진입 X 에 머묾(이익 보호는 손절 상향에만 의존) |
| 12-1 | 손절선 raise-only | `stock-position/src/policies/mod.rs:8-10`(raise_only), `:1034-1037`(제안 < 현재가 ∧ > 현 stop 일 때만), reducer 불변식, rel | **OK** | 상 | |
| 12-1 | 계획 밖 물타기 금지 | 불타기는 stop ≥ 평단일 때만(`ladder.rs:198-200`), 다리는 계획분만, X10 갭 규칙(`manage.rs:73-86`), rel | **OK** | 상 | |
| 12-1 | 보유 시간 청산·고정 익절 없음 | S04 1.6.0 `exit_policy.priority_order`(TIME_STOP·TP 없음), `walk_ladder` 가 TP/시간 rung 을 건너뜀(`policies/mod.rs:777-779,1007`), rel | **OK** | 상 | ③.42 역신호는 남아 있음(§13) |
| 12-1 | 존이 바뀔 때마다 근거(존·근거·사유 PM_*) 기록, 데스크 "손절 상향 사유" | 상향 PM 링크에 `pm_reason_<code>`·`pm_level`(c2 manage.rs:8534, rel 동일), 코드 7종 `pm.rs RECORD_CODES`, 데스크 용어 `ui/desk/src/lib/glossary.ts:1259` | △ 부분 | 중 | "어느 존"은 기록 안 됨(존 개념 없음). 보유 행(`surface_http/runtime.rs:933-943`)은 stop·initial_stop 만, 사유는 결정 테이프 근거에서만 보임 |

#### 12-2 현재 서술 대조

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 12-2 | 플레이북별 추가 트리거(MOM 신고가, BRK 눌림 되찾기) — "오늘 묶음 목표(c2 item 5)" | c2 13커밋 어디에도 없음. `AddTrigger::{PullbackHighBreak, BreakoutPullbackReclaim, NewHighOnVolume}`(c2 pm.rs:95) 소비자 0 | ✗ 공백 | 상 | 스펙의 "오늘 묶음" 서술은 c2-preinstall 기준 사실 아님. PB-MOM 은 본절이 없어 stop ≥ 평단 조건을 M3 트레일로만 넘을 수 있고, 일봉 HL 도 필요해 첫날 불타기는 사실상 불가 |
| 12-2 | 불타기 상한 — 스펙 상태기계는 존마다 불타기 | 플레이북 lot = 1회(pm.rs `max_adds: 1`, PM_RULE `playbook-pm.2026-10-13.2`), 비플레이북 V4 = 패키지 3회, reducer 상한 3 | ⚠ 모순 | 상 | 리드 결정(PM_RULE .2)과 스펙 상태기계가 충돌 — 바꾸면 새 PM_RULE 판(새 trial). 정민님/리드 결정 대상 |
| 12-2 | PB-MOM 마감 뒤 "그날 구조 저점을 H 로" 스윙 관리(STR-32 §2) | c2 `playbook_stop`: 첫 세션 다음 날부터 트레일 TF 만 M3→M15(`after_close`), H 재설정 없음 | △ 부분 | 중 | raise-only 이므로 그날 구조 저점이 현 stop 보다 높으면 올릴 수 있으나 그 규칙이 없음 |
| 12-2 | PB-EVT → PM-BRK(pm.rs `variant_of(Evt)=Brk`) | S07/S08 은 `SETUP_SCENARIO_FACTORY_V1` 핀 → `LadderSpec.playbooks = None`(`manage.rs:2127-2130`) → V4 사다리 단계(1.5R 본절 폴백·HL−0.3 ATR)로 관리 | ⚠ 모순 | 중 | PM-BRK 가 EVT lot 에 도달 불가. 스펙 §7-2 "PB-EVT V1 공장"과 STR-32 "PM-BRK" 가 동시에 성립 못 함 |
| 12-2 | US 보유 관리 같은 깊이(§0-4) | `manage.rs:8165`(c2 :8278) `pyramid = (market == Kr).then_some(…)` — **US 는 불타기 없음** | ⚠ 모순 | 상 | §12·§17 어디에도 "US 불타기 꺼짐"이 없음(스펙 누락). 코드 근거 = STRATEGY §7-1 US 관리 |
| 12-2 | 존 기준 시나리오 재생성 없음(스펙 자인) | ⑥.6 RESCENARIO 칸만 있고 절대 발화 안 함 `stock-position/src/policies/mod.rs:115-122,943`, `manage.rs:562-563,707` | ✗ 공백 | 상 | 스펙 서술과 일치 |

#### 12-D 최소 구현 설계 — 보유 중 존 단위 시나리오 개정

**원칙**: 새 장치를 만들지 않고 이미 있는 칸에 넣는다. ⑥.6 `RESCENARIO` 는 모든 V4 패키지 `priority_order` 에 자리가 있고(`S04 1.6.0` exit_policy) `RESCENARIO_NOT_READY` 로 비어 있다. 손절 상향은 기존 `RaiseStop`(reducer raise-only), 추가 매수는 기존 `Proposal::Pyramid` → `PositionEvent::PyramidRequested` → `pyramid_step`(계획 rung 철회 → 추가) 경로를 그대로 쓴다.

1. **커널(순수 함수)** — `stock-position/src/policies/rescenario.rs`(⑥.6 칸) 또는 `stock-strategy/src/playbook/rescenario.rs`.
   입력: lot 사실(평단, 계획 H=`initial_stop`, 현 stop, 현재 revision {X, H, 존}, `all_legs_filled`, adds_taken), 저항·지지 띠(`res<k>/sup<k>` lo·hi·strength·state·tfs), 개정 뒤 완료 M15 봉, 완료 M5 봉, D1 ATR, PM 변형.
   출력: `None` | `Approach{zone}`(기록만) | `Break{zone, new_x = zone.lo × (1 − b), new_h = align_stop(new_x − ⌈0.5 ATR⌉), add}` | `Reject{zone, tighten_to = 최신 확정 M15 스윙 저점}` | `Reclaim{zone, add}`.
   결정 h: 돌파 정의 = M15 종가 > 존 상단 하나, 확인 = M5 되찾기/유지 하나. **거래량은 기록만**(스펙 행 "+ 거래량"은 결정 h 와 충돌 — 확인 조건으로 쓸지 정민님/리드가 정해야 함).
   walk 순서: 지금 `walk_ladder` 는 상향이 나오면 그 바에 불타기를 안 냄(`policies/mod.rs:1034-1043`). 돌파 개정은 상향과 추가를 한 결정으로 내야 하므로 ⑥.6 가 ③.42 다음·PM 상향 앞에서 `Break` 를 먼저 판정하고, 상향은 같은 바의 `RaiseStop` 으로, 추가는 다음 바(또는 같은 결정의 두 번째 사건)로 낸다 — 어느 쪽인지는 reducer 이벤트 순서 시험으로 정한다.
   선언과 평가 위치: `walk_ladder` 의 내부 순서는 코드가 정하고 `load()` 는 패키지가 `ExitPriority::StructureLadder` 를 선언했는지만 본다(`manage.rs:2152-2163` 부근) → 평가 위치를 옮겨도 패키지 변경은 필요 없음. 다만 `priority_order` 는 동결 지문 입력이고(RESCENARIO 가 PYRAMID 뒤, `stock-strategy/tests/golden_freeze_fingerprint.rs:166`·S04 1.6.0 exit_policy) 선언 칸과 실제 평가 위치가 달라지므로, 모듈 문서 표에 그 차이를 적거나 exit_policy 새 판을 내야 한다.
2. **입력 사실(PIT)** — `STRUCTURE.CONFLUENCE` 는 이미 러너가 D1·M15·H1 완료봉마다 게시(`derive.rs:26`, `runner.rs:1952` 가 가장 가까운 저항 띠를 읽음). 보유 종목은 HOT 칸 1순위라 레인이 있다. 관리 판정은 `view.facts` 에서 그 사실을 읽고 사실 event id 를 `read` 에 넣는다 → 테이프 지문에 들어가 재생·재시작이 같은 결정을 낸다. M15 레인: S04 류 trigger_tf=M15 로 이미 있음. S11(trigger_tf M1)은 M15 레인 깊이 보장 필요(`runner.rs ladder_lane_depths`). M5 없음 = 그 판정만 `UNJUDGEABLE`(불타기 없음, 원인 기록).
3. **상태(사이드카)** — `ManageMemory` 에 `rescenario: Option<RescenarioMemory>{revision: u32(진입 = 1), x, h, zone_lo, zone_hi, zone_fact_id, kind, at_ns, adds_this_revision}` 를 `serde(default, skip_serializing_if)` 로 추가. `breakout_pivot` 과 같은 되돌림 주의: `deny_unknown_fields` 라 옛 바이너리는 이 필드가 있는 사이드카를 거부 → 되돌릴 때는 필드 없는 상태에서만.
4. **X·H 와 raise-only** — `entry_structure_lo` 는 원본으로 두고, X 를 읽는 모든 곳(`x_close_check`, ① 선제손절 streak, ③.42 `structure_broken`(stock-position 쪽은 `ManageFacts.entry_structure_lo` 로 받으므로 host 의 `manage_facts` `manage.rs:4293` 한 곳에서 바꿈), 집중관찰 X 구간)을 `current_x() = rescenario.x.unwrap_or(entry_structure_lo)` 로 바꾼다. X 도 올리기만. 새 H 는 `stop = max(stop_in_force, new_h)` 로 reducer `RaiseStop`(새 Rule 코드 `RESCENARIO_RAISE` 또는 기존 `StructureBreakeven` + `pm_reason_rescenario_<kind>`).
5. **R 기준** — 불타기 선례를 따른다: `initial_stop`(계획 H)은 움직이지 않고(c2 fix 1 이 PM 1R/3R 문턱을 여기에 고정), 관리 R 만 `risk_anchor` 로 옮긴다(`manage.rs:528-532`). 이유: 개정마다 H 를 R 의 기준으로 바꾸면 1R·3R 문턱이 계속 앞당겨져 본절·EMA 전환이 일찍 서고, 데스크·귀속(attribution)이 읽는 계획 1R 이 흔들린다.
6. **다리와의 관계** — 개정은 `all_legs_filled`(c2 트레일 규칙과 같은 문) 또는 다리 없는 lot 에서만. 새 stop 아래 남은 계획 다리는 기존 `ladder_step` 의 `LADDER_UNDER_STOP` 폐기(`manage.rs:9153`)가 처리.
7. **불타기 상한** — 개정당 1회(`adds_this_revision ≤ 1`), 누적은 reducer `MAX_PYRAMID_ADDS`(3)와 패키지 `max_adds` 중 작은 것. **현재 PM_RULE .2 가 1회** → 존마다 불타기를 하려면 PM_RULE .3(새 trial)과 결정 필요. 크기 = 직전 leg × 0.5(기존 `pyramid_size`), 종목당 30 %(`per_instrument_cap_ppm`, c2 280347471), 추가 뒤 stop = max(new_avg − 1R/new_qty, new_h). 게이트는 기존 `add_gate`(킬·A11·VI·SB-50 미확인 매수·stale 15분·창·현금·ADV) 그대로. US 는 ⑥.5 가 꺼져 있으므로(`manage.rs:8165`) 개정의 손절·X 상향만 하고 추가 매수는 없음 — US 불타기를 켤지는 별도 결정.
8. **후보·시나리오 쪽** — 보유 lot 의 개정은 **lot 쪽 사슬**로 둔다. 근거: lot 은 order intent 와 `PositionPin` 으로 관리되고 후보 기록으로 관리되지 않음(`stock-strategy/src/lifecycle/candidate.rs:68-71`), 후보는 lot 이 사는 동안 만료·종결될 수 있음(`RearmOff::ScenarioClosed`). 개정마다 테이프에 `SCENARIO_REVISION` 링크(`ScenarioRevisionKind::Strengthened`=돌파·되찾기, `Weakened`=거부; `stock-domain/src/scenario.rs:40-47` 어휘 재사용), parent = 직전 revision 링크. `PositionPin.originating_scenario_revision` 은 1 그대로(`plan.rs:2166,4579` 의 핀 대조는 **초안 하나 안의 일관성 검사**라 lot 쪽 개정에 영향 없음). `CandidateRegistry` 의 ACTIVE 기록을 바꾸지 않는다 — 스타터 lot 의 main 트리거 초안(`on_main_trigger`)이 rev2 시나리오로 만들어지면 rev1 핀 lot 과 섞임. SB-74(`revise_scenario`, WATCH 후보·진입 전, 작업원장 `SB-74`)와는 **V2 공장의 AfterBreakout X 계산 함수만 공유**하고 저장소는 따로. (SB-74 대안인 "BRK 후보 SUPERSEDED + 새 epoch"를 보유 lot 에 쓰면 `on_candidate_closed` 가 계획 rung 을 모두 폐기 — 다리가 다 찬 뒤에만 허용 가능.)
9. **재생·측정** — 판정은 `occurred/available ≤ now` 인 완료봉·사실만 읽음(기존 `ladder_facts` 필터 재사용) → 재시작 = 사이드카 복원으로 같은 결정. No-Trade 라벨러는 revision 1 전제(`valuation.rs:63-67`) — 거절 기록용이라 영향 없음. 반사실 arm(`counterfactual.rs`)에 RESCENARIO 비교 arm 은 다음 단계. 데스크: 보유 행에 현재 revision(X·H·존·종류·사유) 추가 — 백엔드 계약 먼저.

**공수 (정직하게)**

| 묶음 | 내용 | 규모 | 오늘 밤(01:00 전) |
|---|---|---|---|
| A | 이 설계 확정 + 정민님/리드 결정 3건(불타기 횟수 1→존당 1, 돌파 확인에 거래량 쓰는지, PULL 의 +3R 여부) + ①·③.42 유지 여부 | 문서 | 가능 |
| B | 기록 전용 관측: 보유 lot 의 M15 종가가 `res<k>` 띠를 넘거나 거부될 때 PM 링크에 `zone_cross_<k>`·`zone_reject_<k>` 숫자만 남김(매매 불변) | host 100–150줄 + 시험 | cargo 슬롯·설치 HEAD 동결이 허락할 때만. c2·cxl 이 아직 미빌드라 **오늘 밤 설치 묶음에 넣는 것은 권하지 않음** |
| C | 순수 커널 + 단위 시험(stock-position 또는 stock-strategy 한 crate) | 250–400줄, 3–4 h | 브랜치까지는 가능, 설치는 다음 판 |
| D | host 배선: bar_step ⑥.6, 사이드카, current_x 교체 4곳, 테이프 SCENARIO_REVISION, add 경로, 게이트 | 400–600줄, 약 1일 | 다음 판 |
| E | 데스크 보유 행·귀속 분해·반사실 arm·재생 골든 | 약 1–1.5일 | 다음 판 |

---

### §13 청산

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 13 | ① 손절선 터치(H 또는 올라간 손절선) = 즉시 보호 청산 | `manage.rs:3174` on_mark ③, 게이트 표 `:139-156`(킬·A11·VI 가 막지 않음), rel | **OK** | 상 | |
| 13 | ② X 종가 확인 이탈 → EXIT_BY_AVG | `x_close_check` `:11059`, `exit_by_avg` `:11121`; KR = 동시호가 창(15:20–15:30) 마지막 체결가, US = 정규장 종료 5분 전(`:10842`, 15:55 ET) | **OK** | 상 | 스펙 "D1 종가 < X×(1−50bp)"를 근사(실제 종가는 `XConfirm.actual_close` 로 오차 기록). 재량 청산이라 DRAINING·TRUTH_NOT_FRESH·30분 stale·QUOTE_UNUSABLE 에 보류됨 |
| 13 | ③ 실패 돌파(PB-BRK: M15 종가 < 피벗 − 버퍼 ∧ 돌파 봉 저가 이탈) | c2 `55704f7f2`: `failed_breakout` c2 manage.rs:4580, bar_step :8333-8360, `breakout_pivot` :2447/:5930(Playbook::Brk 만), 버퍼 = `invalidation_confirm_buffer_bps`(50) | **OK**(브랜치·미빌드) | 상 | `early_exit`(c2 :10906) = **재량(Discretionary)** 경로. 코드 주석 "protective path"는 틀린 표현(코드 주석 오류). BRK-PB 진입 lot 은 제외(의도) |
| 13 | ④ 사건(block 공시) | KR: `on_disclosure` `manage.rs:3420`(보호, AUTO, ADVERSE_DISCLOSURE). US 8-K: 없음 | △ 부분 | 중 | US = SB-54(이번 지정 ref 밖) |
| 13 | 보호 청산 KR 시장가 / US 시장성 지정가 −30 bp | KR: 전량 청산 MARKET(`manage.rs:307-316`). US: `execution/shadow_adapter.rs:226-234` `US_MARKET_SELL_AGGRESSION_BP = 30`(Shadow venue) | **OK** | 중 | US 모의 venue 없음(§17) |
| 13 | 킬·정지·VI·가격띠·UNKNOWN 이 보호 청산을 막지 않음 | 게이트 표 `manage.rs:139-156`, preflight `ProtectiveOverride`, d5 띠 검사 보호 제외, drain 이 매도 유지, SB-50 확정분 매도 | **OK** | 상 | 예외(의도): `LOT_CONTRADICTION` 동결 lot 은 보호까지 보류 = 사람 몫(`manage.rs:252-256`) |
| 13 | 물리적 불가(VI 단일가·상하한 고착) → `FAILED_TO_EXECUTE_PROTECTION` 기록 | rust/ 에 없음. `plan/LIVE.md:42`·docs 에만 | ✗ 공백 | 중 | |
| 13 | 폐지: TP1/TP2·time-stop·60일·0.75R 본절·giveback | V4 패키지 priority_order(TP·TIME_STOP·GIVEBACK 없음), `walk_ladder` | **OK** | 중 | |
| 13 | "청산은 네 가지" | 코드에는 추가로 **① 선제손절 ANTICIPATORY_STOP**(X 집중관찰 구간 안 M15 종가 3연속 X 아래 ∧ RVOL ≥ 1.5 → 전량, c2 bar_step :8362-8395, S04 1.6.0 `anticipatory_*`)과 **③.42 역신호 REVERSE_SIGNAL**(예측 EXIT 기울기 ∧ 현재가 < X ∧ MFE < 0.5R ∧ 축 ≥ 2, `policies/mod.rs:982-1013`, `walk_ladder` 첫 단계)이 모든 V4 lot 에 살아 있음 | ⚠ 모순 | 상 | 둘 다 **D1 종가 확인 전에 장중 M15 로 X 아래에서 자름** → 스펙 "X 는 종가 확인, X 위 하락은 다리 자리" 및 결정 h(RVOL 은 기록만)와 충돌. 스펙에 넣든 코드에서 끄든 결정 필요 |
| 13 | 미결(부분 익절선·뉴스·애프터 H 이탈 SB-67·US 8-K 청산 SB-54) | 없음 | ✗ 공백 | 중 | 정민님 결정 대기(§19) — 지금 코드 = 익절 없음 |

### §14 킬·리스크·복구

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 14 | 킬: 계좌·범위별 | `execution/kill_source.rs:5-12`(계좌별 행) | △ 부분 | 하 | "범위별"(전략·종목) 킬은 찾지 못함. 종목 단위 신규 차단은 A11(별개) |
| 14 | 킬은 신규 진입만 막음, 보호 청산·수집 계속 | preflight check 1, `on_kill` 이 걸린 매수 취소(`manage.rs:55,158-160`), `kill_source.rs:1-3` | **OK** | 상 | |
| 14 | 정민님만 해제 | `stock-surface/src/command.rs:213,278` KILL_RELEASE = RiskIncreasing 인간 명령, 데스크 allowed=false | ? 미확인 | 중 | 누가 낼 수 있는지(stockctl·actor 권한)는 안 읽음 |
| 14 | fail-safe(판독 불가 = 활성) | `kill_source.rs:14-25`(Unreadable = 신규 보류, 보호 통과) | **OK** | 상 | "킬"이 아니라 "신규 보류"지만 신규 위험 효과는 같음 |
| 14 | 손실 한도(일손실·DD·heat·연패·상관) = 표시·경고만 | `plan.rs:231`(낙폭·연패 폐지), 차단 경로 미발견 | **OK** | 중 | 차단 없음만 확인. 표시 여부는 미확인 |
| 14 | stale 5분 경고·15분 신규·불타기 정지·30분 호출, 보호 무접촉 | `stock-execution/src/preflight.rs:840-844`, 관리 게이트 `manage.rs:150`(30분 = 재량 보류), `:95`(15분 신규) | **OK** | 중 | 30분 stale 이면 EXIT_BY_AVG·실패 돌파·① 같은 **재량 청산도 보류**됨(스펙은 보호만 언급) |
| 14 | 복구: Reconciliation FSM, 브로커 truth 대조 뒤 재개 | `stock-execution/src/reconcile.rs`, `manage.rs:208-222` | **OK** | 상 | |
| 14 | 같은 결정 두 번 주문 금지(멱등키) | `stock-execution/src/idempotency.rs` | **OK** | 상 | |
| 14 | 정지 시 보호 매도 유지 + `execd_drain_left.json`, `DRAIN_LEFT_ADOPTED` | `service/drain_left.rs:1-55,217-240` | **OK** | 상 | |

### §15 감시·데스크 표시

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 15 | 데스크 = read-only 투영 | `surface_http/*`, `desk_pattern.rs:4` | **OK** | 상 | |
| 15 | 7페이지 | — | ? 미확인 | 하 | UI 라우트 안 읽음 |
| 15 | “모름·없음” 금지 → 원인(SB-52 5종) | rel `surface_http/blank.rs:1-28`(ERROR·STALE·NOT_READY·UNJUDGEABLE·NOT_APPLICABLE), ec `352f94bf7`(런타임 행 5/n), 02pre `7d42243a9`(전 crate no_vague_blank) | △ 부분 | 중 | 진행 중(5/n), 02pre 미빌드 |
| 15 | 종목분석 = 러너와 같은 커널(DESK_PATTERN) | `desk_pattern.rs:8-16`: 같은 셋업 커널·같은 V2 공장, 단 **`LevelInput::Absent`**(러너 CONFLUENCE 가 runner_facts 에 안 남음) → X 는 셋업 X 폴백, 러너는 띠 규칙 X | △ 부분 | 중 | 비후보 종목의 X·H 가 봇이 실제로 그릴 값과 다름 → "봇이 보는 그대로" 위반. PB-EVT 는 `UNSUPPORTED_PLAYBOOK` |
| 15 | E·X·H·다리 표시 | `symbol_plan.rs:3013-3326`(rows·ladder rows·if_active) | **OK** | 중 | 러너 후보 기준 |
| 15 | 손절 상향 사유 | 테이프 근거 `pm_reason`(`runtime/evidence.rs:379`), glossary; 보유 행은 stop 만(`runtime.rs:933-943`) | △ 부분 | 중 | §12 행과 같은 원인 |
| 15 | 점수 카드(지표별 기여·원인) | `symbol_plan.rs:2335-2358`(grade 축·playbook_score·axes·why), c2 `973b810e1`(D 거절 행에 지표별 근거) | △ 부분 | 중 | STR-32 score.rs 25표 행별 w·f·coverage 가 데스크 카드로 그대로 나오는지는 미확인 |
| 15 | 현재 시나리오 revision 표시 | `runtime.rs:925` = `originating_scenario_revision`(항상 1) | ✗ 공백 | 중 | §12 개정 뒤 필요 |
| 15 | 24시간 감시·커맨더센터 5묶음 | — | ? 미확인 | 하 | 범위 밖 |

### §16 측정·재보정

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 16 | 시장별 NAV 주간 수익률(목표 주 10–30 % 대비) | `measure.rs:15,41-49`(ui.runtime_measure.v1); 라우트 `server.rs:38,171` | **OK** | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · (10-13: 목표 판정의 1차 숫자가 없음) |
| 16 | R 기대값·승률·손익비 | `measure.rs:18` r_stats(주·축별, `?market=`) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** · (10-13: 주간 창·시장별 묶음 없음) |
| 16 | 최대 승자 기여 | `measure.rs:17` winners(상위 1·3 lot) | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** |
| 16 | 놓친 급등주 포착률 | 통합: `measure.rs:21,77,772` `CAPTURE_NOT_PRODUCED`. 생산자 = wk/5a-report c326657f4·1158ca147 `stock-analysis capture` → 분석 lake `mover_capture.v1`(단계 NONE<CANDIDATE<WATCH<ENTRY<HELD + 원인), 래퍼 `scripts/ops/data_jobs/mover_capture.py` | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 생산자 미빌드·통합 전; measure.rs capture 연결(84)·예약 등록(리드) 남음 · (10-13: "급등주를 잡는다"는 목표의 측정이 없음) |
| 16 | 플레이북·등급·국면·섹터 열기·52주·존 hold 구간별 R | `measure.rs:348-353` AXES = playbook·grade·regime·zone(hold in_band/side_band) | △ 부분 | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 섹터 열기·52주 근접·hold 값 구간 축 추가(열림 링크에 `score_f_<id>` 있음) · (10-13: 플레이북·등급·국면·존 축 없음) |
| 16 | “진입했다면”(D·추격 초과·폭 상한 거절) 반사실 | No-Trade 라벨러 `composition/valuation.rs:59-85`(D1 만, 시나리오 rev1, stop/target/기한, **수수료 전**), c2 `973b810e1`(D 거절 근거), 반사실 arm `counterfactual.rs:1-75` | △ 부분 | 중 | 라벨러는 관리(PM) 없이 stop/target 만 → 실제 관리와 다른 R. arm 의 관리 = V4 사다리(플레이북 PM 변형 아님) |
| 16 | 재보정 n ≥ 100, 이동 상한, 탐색 횟수 | `stock-strategy/src/playbook/score.rs:61-62`(규칙 문서), review 의 trial 등록부(TRIAL_CAP) | △ 부분 | 중 | 재보정 작업 코드 없음 |
| 16 | 규칙 변경 = 새 rule 판 | `PM_RULE`(pm.rs), `DESK_PATTERN_RULE`, score rule 판 | **OK** | 중 | |
| 16 | 용량 지표(ADV·호가 깊이에 깎인 비율) | `measure.rs:20` capacity: ADV 상한 묶임 비율 + 호가 5·10단 대비 주문 수량(기록) | **OK** | 하 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 호가 깊이는 사이징에서 깎지 않음 — 명세 문구를 '비율 기록'으로 · (10-13: 비율 집계 없음, 호가 깊이 클립 없음) |

### §17 KR·US 차이

| § | 목표 항목 | 현재 구현 (file:line, ref) | 판정 | 영향 | 비고 |
|---|---|---|---|---|---|
| 17 | 판단 TF: US S1→M1/M5(SB-47) | US = trigger_tf M15 단일(`S04 1.6.0 strategy.toml:193`, `US_PRICE_LANE_IS_TRIGGER_TF`); st `7fc51d7bb` = STARTER_ENTRY 칸 순위(`stock-feed/src/alloc.rs`)만 | △ 부분 | 상 | US M1 러너 레인(c2-sb47 등)은 이번 지정 ref 밖 — 미대조 |
| 17 | US 공시 8-K(block·catalyst·no_news) | no_news OK(§6 행); catalyst `US_8K_NOT_WIRED`; block 진입·청산 `composition/disclosure.rs:38-44,68-70` KR 만 | △ 부분 | 상 | **재대조 10-14(8f @17b74ddd4, 미빌드)** US block·청산은 STRATEGY §9 'US RISK_ONLY 공시원 없음'과 충돌 — 결정 필요 · (10-13: SB-54 브랜치는 지정 ref 밖) |
| 17 | RS 벤치마크 KOSDAQ 종목 = KOSDAQ | §6 KOSDAQ 행의 RS 근거와 같음 | **OK** | 중 | **재대조 10-14(8f @17b74ddd4, 미빌드)** 명세 §17 338행 정정. US RS 기준 = SPY 하나(board_benchmarks US 없음) · (10-13: SB-56 지정 ref 밖) |
| 17 | 사다리 프로필 C3 KR 만, US 단일 8 % | `S03S 1.2.0 strategy.toml:217` `ladder_profile_markets = ["KR"]` | **OK** | 하 | |
| 17 | 장중 발굴 US(US_UP·US_AMOUNT) | S11 1.0.0 패키지 있음 | ? 미확인 | 중 | US 배포 세트 포함 여부(deploy.toml)는 운영 파일이라 안 읽음 |
| 17 | 모의 = KR 대회 계좌만 | `kis_venue.rs:335-340` | **OK** | 하 | |
| 17 | (스펙 누락) US 불타기 꺼짐 | `manage.rs:8165` | ⚠ 모순 | 상 | §12-2 행과 같음. "같은 깊이" 원칙과 충돌 — 스펙에 적거나 코드를 바꿔야 함 |
| 17 | (스펙 누락) X 종가 판정 시각 KR = 동시호가 직전 체결, US = 15:55 ET 근사 | `manage.rs:396,460-470,10842` | △ 부분 | 하 | 표에 행 추가 필요 |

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
