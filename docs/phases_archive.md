# STOCKBOT V3 — 완료 작업 아카이브 (Phase 기록 박제)

> 이 파일 = **완료/역사 기록**(완료 단일 SSOT). 진행도 한눈에 = [`PHASES.md`](../PHASES.md) / 살아있는 미완 상세 = [`docs/phases_detail.md`](phases_detail.md) (2026-06-14 3파일 분할). 완료(`[x]`)는 detail에서 이 파일 하단에 verbatim 누적.
> **2026-06-11 분리**: PHASES.md가 839줄/157KB로 비대해져 완료 로그가 계획 시야를 가림 →
> 완료된 마스터플랜 세부(SCAN-1~9·트랙 A/B 완료분) + V2 포팅 매트릭스 + Phase 0–5 전체를
> 여기 verbatim 보존. PHASES.md는 STAGE 표 + 미완 항목 + Phase 6 + 아이디어/결정만 유지.
> 향후 PHASES.md에서 완료되는 항목은 이 파일 하단에 누적한다.
>
> ⚠️ **이 아카이브는 2026-06-11 분리 시점의 마스터플랜 원본**이라 줄 단위로 완료/미완이
> 섞인 구간(게이트0·트랙 A/B)은 통짜로 보존했다 → 일부 미완 항목도 포함될 수 있다.
> **미완 작업의 현행 SSOT는 PHASES.md** — 충돌 시 PHASES.md 우선. 이 파일은 완료 근거·
> 상세 이력 조회용으로만 본다.
>
> 📍 진행 커서(지금 뭐 하는 중) = `aibrain/state/STATUS.md` / backlog = `aibrain/state/backlog/AB-*.md`

---

## 🗺️ 남은 작업 마스터 플랜 (단일 진입점, 2026-06-02 확정)

> **이 섹션이 "앞으로 뭘 하나"의 SSOT다.** 세부는 아래 Phase 절을 가리킨다(중복 금지).
> 계획은 이 파일 하나로만 본다 — 별도 계획 파일 만들지 않는다(분산=누락).
> 근거 검토 보고서: `~/Downloads/V3_V2_PORTING_PLAN_REVIEW_20260601.md`

### ⚙️ 모든 작업 공통 의무 — Codex 교차검수 (2026-06-02 대표님 지침)

**아래 모든 작업 단위는 Codex 검수를 거치지 않으면 "완료"가 아니다.** Pro 쿼터는 널널하니
토큰 아끼지 말고 적극 쓴다. 상세 규칙 → `.claude/rules/workflow.md` "Codex/GPT 교차 호출".
- **메인 루프**: 코드/슬라이스 작성 → `mcp__codex__codex`(gpt-5.5, read-only, `xhigh`)로 적대적 검수 + 아이디어 수렴 → 채택/기각 1줄 근거 → pytest/ruff 검증. 설계 단계엔 GPT Pro 심층조사 동원.
- **서브에이전트**: spawn 시 프롬프트에 "막히거나 검수 필요하면 Codex를 read-only로 호출하라"를 **반드시** 깔고, output에 "Codex 사용 여부 + 채택/기각" 보고를 의무화.
- **맹신 금지**(원칙 A/E): Codex 지적도 실코드 1차대조 후 진짜만 채택.

### 🚦 게이트 0 (최우선 전제) — 라이브 매매 점화 마무리
다른 모든 트랙의 안전 전제. 신규 스캐너/브리핑 코드가 완성된 주문경로 안전 인프라와 충돌 않도록 먼저 닫는다. → 상세 **Phase 5** §라이브 루프 배선 + b3-④.
- [ ] B-1-1 inquire-daily **paper** 응답 필드 라이브 잔여 probe(원칙 A, V2는 prod 기준)
- [x] **B-1-2 `order_loop` main 배선 ✅(2026-06-02, 1246 passed)** — KisIndicatorFeed를 **opt-in 팩토리**로 배선(`build_order_runtime(indicators_factory=)`→`run_supervised_order_loop`→`main --enable-live-indicators`). 기본=NullIndicatorFeed=구조적 0주문 유지(default-off, attended 셰이크아웃 운영자 opt-in). **default 승격은 안 함**(B-1-1 probe 확인 + B-1-3 셰이크아웃 후 결정). Codex 안전검수 CRITICAL/MAJOR 0; MINOR 채택=비거래 env OrderGateError를 supervisor clean-stop으로(재시작 폭주 차단, `_build()` try 안으로 이동).
- [ ] B-1-3 b3-④ 통제 셰이크아웃(소액·attended·`--enable-live-indicators`·`--max-ticks`·1일 모의계좌 운영 성공) — **다음 장중 attended 실행**. runbook=`docs/shakeout_runbook.md`(전제조건·명령·관찰·중단·롤백).
  - [x] **셰이크아웃 전 Codex 적대적 안전감사 ✅(2026-06-02, 장후)** — order_loop 라이브점화 경로 정독. SOUND: 이중게이트(env==paper AND ENABLE_TRADING)·kill switch(매틱재독·EXIT허용)·max-ticks clean-stop·합성스톱/naked·boot HALT. **must-fix 2건 수정 완료**: ①**MAX_POSITIONS 미집행**(env=5인데 코드 미사용)→`HardBlockCode.MAX_POSITIONS_REACHED`+RiskEngine `_chk_max_positions`+env 로드(main)+**within-tick committed_open 성장**(같은 tick 다수후보 cap 초과 차단)+UNKNOWN BUY도 commitment로 카운트(open_buys 재동기화). ②**crash-window naked**(open_buys가 bot_owned 미포함)→`bot_owned |= ledger.open_buys`(fill mid-run시 external 오분류 대신 naked 표면화). Codex 2라운드 검수(CRITICAL 0/HIGH 채택). +8 tests. **defer(runbook/prod)**: stale open_buys 수동보유 충돌(셰이크아웃 중 수동매매 금지로 완화)·daily_loss_limit_pct 전체 env-load.
- [ ] B-1-4 launchd plist(order_loop) 활성 — main 엔트리 생긴 뒤. ⚠️**Codex NIT(2026-06-02)**: `--enable-live-indicators`는 코드가 "attended"를 강제하지 않음(운영 약속). 자동화(launchd) 전 one-shot confirmation/timebox/`--max-ticks` 가드 필수(flag가 스크립트에 남아 무인 BUY 방지)
- [ ] B-1-5 sidecar 영속 = **prod 단계 연기**(paper working-order 조회불가=소비자 부재)
- [~] **B-1-6 market_regime 게이트 블로커 해소 🔄(2026-06-03)** — observe 라이브가 잡은 진입 영구차단 근본원인: 모든 candidate가 `market_regime_ok` require인데 ma20·fear_index(VKOSPI) 생산자 부재로 영구 NA. **VKOSPI 4소스 전부 라이브 실패**(KRX direct 403/yfinance·FDR 404/pykrx 변동성지수 없음, GPT Pro+probe 확정). 휴장(06-03 지방선거)도 발견. **GPT Pro 권고 채택**: `market_regime_ok`(공포 포함)→`kospi_trend_ok`(KOSPI 지수 추세 절반=above_ma20∧20d수익률>1, V2 parity) 전환, 공포(VKOSPI) 절반은 소스 확보 후 별도. **✅슬라이스1(순수코어, 커밋)**: kis_index_records(IndexBar 파서, FHKUP03500100 probe 확정)+kospi_regime(compute_kospi_regime V2 parity round(2))+KospiTrendOk condition+스키마 화이트리스트+specialist_runner 교체+defaults corroboration. **✅슬라이스2(라이브 feed, 진행중)**: KospiRegimeFeed(거래일 1회 캐시·오늘봉 제외·stale 가드)+kospi_regime_signals helper. **라이브 검증**: KOSPI regime price=8801.49/ma20=7814/return=33.38%/kospi_trend_ok=PASS. Codex xhigh 검수(슬라이스1 3건·슬라이스2 1건 채택). **✅슬라이스3(라이브 배선, 커밋 `55a47e0`)**: order_loop._evaluate_and_submit_entry + observe._dry_run_entry signals에 kospi_regime_signals merge. OrderRuntime.kospi_regime_feed(opt-in, indicators_factory와 페어링=구조적0 유지)·observe build(enable_kospi_regime flag, main만 True=order-free 안전). Codex 안전검수 structural-0 SOUND(6항목 전건). +6 tests. **잔여**: ①**다음 거래일 라이브 진입 dry-run 검증**(휴장 06-03이라 종목 snapshot 없어 observe dry-run skip, regime feed 자체는 8801.49 라이브 작동) → 내일 observe로 kospi_trend_ok PASS/spread_ok + watcher 발화 주문0 확인 후 셰이크아웃 ②**stale 거래일 캘린더 근본수정**(현재 11캘린더일 완화책=KR 장기연휴 커버, 근본=KR 거래일 캘린더인데 trader 인프라 부재. 원칙 C) ③⚠️**셰이크아웃 관찰 포인트(Codex 정정)**: 내일 candidate는 `activation_required=[spread_ok, kospi_trend_ok]`로 **rvol_confirm 없음**→raw_rvol=0이 soft penalty(hard block 아님)→regime+spread+atr만으로 진입 가능(rvol 느슨). specialist_runner가 rvol_confirm을 activation_required에 안 넣는 정책 재검토 필요(진입 품질). ④오늘 08:30 candidate는 옛 코드라 아직 market_regime_ok(내일 스캔부터 kospi_trend_ok 생산)

### 🔭 스캔 시스템 완전구축 로드맵 (2026-06-03 대표님 지시, GPT Pro xhigh 설계 + V2 전수조사 + V3 격차 매핑)
> **목표**: 시점별 다른 목적의 완벽한 스캔 — 장전(장중 관심+NXT 프리 활발) / 장중(실시간 핫: 뉴스·거래량·돌파·체결강도) / 장마감·애프터(그날 강세+익일 주목+NXT 애프터 활발). 대표님 "발전적으로 완벽하게".
> **근본 판정(GPT Pro)**: 현재 V3는 `scan_mode` 라벨만 바뀌고 스캐너셋 동일(`run_scan` 단일 체인). → **`ScanProfile` 신설**로 모드별 provider/scout/specialist/output 분리가 핵심. **모든 가중은 reject_tracker forward verdict 측정 후**(매직넘버 금지 불변).
> **확정 사실**: NXT(2025-03-04 출범) 프리 08:00-08:50/메인 09:00:30-15:20/애프터 15:40-20:00. KIS API가 KRX+NXT **통합시세+SOR** 제공(정확 TR/필드 미probe). trader `KisConfig`는 계좌 필수 vs discord 계좌 금지 → **`KisQuoteOnlyConfig`(계좌없는 read-only) common 신설 필요**.

**ScanProfile 5종**(각 profile=session_window+provider_capabilities+l1/scout/specialist/rank/output/reject/expiry policy):
- `PREMARKET_DAILY`(08:50-09:00): 장중 watchlist seed, KRX 완료일봉+뉴스+전일수급+VCP/oversold/gapdown+종가강도
- `NXT_PRE`(08:00-08:50): NXT 프리장 거래붙는 종목, KIS NXT 실시간 체결/호가/예상체결 velocity → watchlist+alert
- `INTRADAY_HOT`(09:00-15:20): 실시간 핫(분봉 ORB/VWAP+거래대금velocity+뉴스급증+체결강도). **"핫"=독립 family 5개[참여도/가격위치/촉매/미시구조/컨텍스트] 중 2+ 동시**(과적합 회피)
- `CLOSE_REVIEW`(15:20후): 그날 강세+익일 주목. 오늘 완료봉+종가위치+거래대금 percentile+섹터RS+뉴스지속+NXT after. **"갭예측"❌→"attention carryover"✅**(과장 회피, 실측은 reject_tracker forward)
- `NXT_AFTER`(15:40-20:00): NXT 애프터 활발+익일 관심 유지, after 거래대금/VWAP/KRX종가대비. 20:05 final snapshot

**구현 로드맵(의존순, GPT Pro)**:
- [x] **SCAN-1 `MarketSessionCalendar` ✅(2026-06-03)** — `common/market_data/market_session.py` SessionPhase/ScanProfile + session_phase/resolve_scan_profile/latest_completed_session, 순수·거래일 주입. (trader kospi stale 교체는 SCAN-9/별도)
- [x] **SCAN-2 `ScanProfile` 도입 ✅(2026-06-04, 1512 passed)** — profile별 실행 정책 + capability 게이팅 + dispatch. **SCAN-2a**: `v3_discord/scanner/scan_profile.py`(순수) `ScanProfilePolicy`(legacy_scan_mode[candidate.v1 SCAN_MODES 호환]·required_capabilities·output_kind·expires_hours·runnable) + 5 profile+OFF 테이블 + `ensure_runnable` 게이팅(데이터 있는 PREMARKET_DAILY/CLOSE_REVIEW만 통과, INTRADAY_HOT[minute_bars]/NXT_*[nxt_quote]는 `ScanProfileUnavailable` fail-loud=빈 스캔 날조 금지 원칙 D). BarProvider Protocol+KrxBarProvider `capabilities`(daily_bars/daily_history) advertise. run_scan optional `scan_profile`→reject_context 각인(Track2 cohort 분리). execute_live_scan additive profile 경로(주입=게이트+정책, 미주입=legacy 무회귀). **main()이 명시 profile**=launchd 08:30이 NXT_PRE로 오인되어 깨지는 회귀 방지(GPT structure 적발). CLOSE_REVIEW expiry 7h→11h. **SCAN-2b**: `/scan` refresh를 profile 경로로 — `resolve_runnable_daily_profile`(INTRADAY 요청도 분봉 부재→CLOSE_REVIEW honest degrade, 더는 일봉 펀넬을 INTRADAY로 mislabel 안 함=Codex MEDIUM 해소). GPT structure 설계검수+Codex 구현검수. **연기(미배선 데이터 의존, 원칙 D)**: ①파일명 profile 충돌(NXT_PRE↔PREMARKET_DAILY 둘 다 legacy PREMARKET — NXT 배선[SCAN-4/5]시 candidate 스키마 profile 필드 or 파일명 profile, 현재 충돌원 게이트 OFF라 무충돌) ②진짜 익일 carryover(CLOSE_REVIEW "내일 주목"=candidate trading_date를 다음 거래일로+trader loader 수용, **cross-process 대표님 결정 필요**) ③loader cohort scan_profile 필터(verdict 슬라이스서)
  - **SCAN-2 NXT slice A ✅(2026-06-05, 1732 passed)** — NXT 배선=SCAN-6급 멀티슬라이스 확인 → **profile-정체성 기반공사만**(신규 신호·NXT 활성 없음). 3 블로커 확정: ①intraday_signals `_regular_session_bars`가 NXT 프리/애프터봉을 정규장 [09:00,15:30) 필터로 **의도적 제외** → NXT는 새 after-hours 신호 필요(slice B) ②파일명 `{market}_{scan_mode}_{date}` 충돌(NXT_AFTER↔CLOSE_REVIEW 둘 다 CLOSE·NXT_PRE↔PREMARKET_DAILY 둘 다 PREMARKET) ③원칙 A: NXT_PRE 데이터(08:00-08:50 UN 분봉) 미probe. **구현(연기①의 스키마 절반 해소)**: ⑴candidate.v1 optional `scan_profile`(canonical in-file 정체성=NXT_AFTER vs CLOSE_REVIEW 구별, opaque str·backward-compat·writer 스탬프·**파일명 무변경**) ⑵capability 정직화=허위 `CAP_NXT_QUOTE` 제거(SCAN-5 probe가 quote 가용 반증)→NXT 정직요구 `{daily,minute}`+`runnable=False`+`not_runnable_reason`(애프터 신호 펀넬 미배선) ⑶파일명 profile-키는 slice B(NXT 활성)로 연기(충돌 휴면+직접조합 소비자 다수 scan.py/`scripts/run_eod_verdict.py`, 원칙 D). Codex 설계검수(Decision 1=runnable-gate·2=defer 채택, NXT_PRE 미probe 정정)+적대코드검수 **MAJOR-1 수정**(NXT가 minute_bars 요구→`build_live_provider`/KIS provider 조립 전 runnable fail-fast 누락→인프라오류가 정직한 slice-B 사유 가림→가드를 모든 부작용[dir·provider] 앞으로+monkeypatch 회귀테스트)·MINOR(mkdir 게이트 뒤·CLI help)·**MAJOR-2 별도 task flag**(/scan on-demand INTRADAY→CLOSE_REVIEW stale degrade=SCAN-6 slice4 선존 loose end, 동작변경=범위밖). +9 tests.
  - **SCAN-2 NXT slice B(다음, NXT 활성)**: ⓐafter-hours 신호 펀넬 신규(거래대금 velocity·KRX종가 대비 이동·NXT 세션 윈도우 분봉[15:40-20:00 / 08:00-08:50] — intraday_signals 정규장 필터와 별도) ⓑ파일명 profile-키 전환(NXT_AFTER↔CLOSE_REVIEW 충돌 해소, scan.py·run_eod_verdict.py 읽기 경로+operator glob 갱신, stamped scan_profile 활용) ⓒNXT_AFTER `runnable=True` ⓓNXT_PRE는 **익일 장전 probe 선행 필수**(원칙 A, 08:00-08:50 UN 분봉 데이터 미검증) ⓔ선행: MAJOR-2(/scan INTRADAY→INTRADAY_HOT 라우팅) 별도 task.
- [x] **SCAN-3 CLOSE 오늘봉 수정 ✅코드(2026-06-03)** — KrxBarProvider `d<today`(152/276)→`_cutoff()`=SCAN-1 `latest_completed_session(now_fn(), 거래일집합)`. 15:30 KST 후+오늘거래일→오늘 완료봉 포함, 그 전→직전. universe+history 동일 cutoff. now_fn 주입. +5 tests(intraday/postclose 대조). Codex 검수: intraday regression 없음·15:30 split 정확·MINOR(malformed calendar 잔존) 수정. **✅MAJOR 해소(2026-06-04 15:48 KST 라이브 probe)**: 마감 ~18분 후 `get_market_ohlcv_by_ticker(today, KOSPI)`=948행 확정 완료봉(005930 C=351500=라이브 J 종가 MATCH·full-day vol 34.33M). → "15:30후 by_ticker=완료" 가정 확정, post-close 스캔 신뢰 가능. ⚠️ 마감 직후 정산 윈도우 존재 가능 → **CLOSE_REVIEW 스캔은 15:45+ 권장**(15:30 즉시 실행은 미정산봉 위험, 미검증). 정정(원칙 A): `get_market_ohlcv_by_ticker`(전종목)는 KRX MDC 인증 필요(by_date 단일종목 익명 keyless와 구분), 실 KrxBarProvider는 `authenticate_krx` 선행=버그 없음
- [~] **SCAN-4 common read-only KIS 승격 ✅(2026-06-04, 슬라이스1+2, 1532 passed)** — read-only KIS REST 스택(config·auth·transport·client·order_records[read 파서]) → `common/kis/` git mv + `v3_trader/execution/` 재export shim(주문경로 kis_order_client·order_loop·observe_loop·position_store 등 + 테스트 import 무변경). 순환참조0·common→v3_trader 의존0·1532 passed·ruff clean. Codex 독립검수 통과(httpx-in-common 지적=architecture.md §프로세스분리가 명시 승격한 귀결, 문서 "외부의존0"=상위레이어 비의존 규칙으로 명확화 `3fe86bd`). **잔여=`KisQuoteOnlyConfig`(계좌없는 quote 빌더, KisConfig.from_settings는 KIS_ACCOUNT_NO 필수=discord 불가)** — architecture.md가 "소비자 없는 선제 생성=dangling(원칙D)" 경고 → **SCAN-6 소비자와 함께 생성**. scanner=UN, v3_trader 주문경로=J 고정.
- [~] **SCAN-5 KIS NXT probe ✅(2026-06-04 장중, `docs/kis_nxt_probe_20260604.md`)** — **`FID_COND_MRKT_DIV_CODE` J(KRX)/NX(NXT)/UN(통합) 전부 paper rt_cd=0, UN=KRX+NXT 통합(거래량 J+NX 합 3회 일치 실측)**. 3 TR(price FHKST01010100·orderbook FHKST01010200·minute FHKST03010200) 동일 TR_ID로 UN 작동, UN은 J 대비 `ovtm_vi_cls_code`+`stac_month` 2필드만 누락(스캐너 소비필드 VWAP/OHLCV/status 전부 존재)→기존 파서 무변경 호환→**별도 NXT TR 불요**. **NXT 애프터(15:46/15:52) NX/UN 라이브 진성체결**(가격이동·거래량증가·신규분봉), ⚠️J(KRX)는 마감후 분봉 동결→애프터 intraday는 NX/UN 필수. by_ticker(today) 완료봉·observe SCAN-2/7 배선·kospi_trend_ok PASS 확인. **잔여 미검증=NXT 프리(08:00–08:50) 익일 장전 probe·WebSocket 실시간**
- [~] **SCAN-6 분봉 provider** — **데이터층 ✅+라이브검증(2026-06-04, 슬라이스1+2, 1546 passed)**: `KisQuoteOnlyConfig`+`from_quote_settings`(계좌없는 quote 빌더, paper-only fail-closed) + `v3_discord/scanner/kis_quote_feed.py`(`build_quote_client`+`fetch_intraday_minute_bars`, common/kis client+kis_minute_records 바인딩, **기본 market_div='UN'** 통합). **discord.env에 paper KIS 키 주입**(trader.paper.env=V2-origin, 계좌제외, 0600, gitignored). **라이브 검증(19:01 KST NXT 애프터)**: DiscordEnvGuard PASS·UN intraday 240봉·다중페이지 concat+dedup 실측(미검증 플래그 해소). **슬라이스3(다음)=`intraday_signals.py` ORB(V2 1:1 15분레인지+vol2.0+turnover₩5B)+VWAP(V3 신규 anchored_vwap TP공식·필드명 명시)+RVOL-pace(KisIndicatorFeed session_normalize 레퍼런스), family_scores 비움+lookahead 가드+Codex /codex-quant**. **슬라이스4=펀넬 배선(scout 통과분 intraday_provider seam+INTRADAY_HOT capability+activation INTRADAY 매핑, dangling 제거+Codex safety)**. 설계 SSOT=`docs/scan6_intraday_signals_design.md`(V2 매핑 포함)
- [x] **SCAN-7 `rvol_confirm` activation 정책 ✅(2026-06-04, 1521 passed)** — `v3_discord/scanner/activation_policy.py`(순수) archetype→baseline 조건 매핑(config). universal=spread_ok+kospi_trend_ok, candidate_type/playbook별 추가. ranker가 vote 합집합에 순서보존 병합(`merge_activation_conditions`) → 패턴 미검출 candidate도 candidate_type(예: INTRADAY_MOMENTUM)에 맞는 rvol_confirm 게이트 보장(갭 해소). **⚠️rvol_confirm 비universal(Codex 설계검수)**: 거래량이 thesis인 archetype(ORB/momentum/breakout/event-continuation)만 요구, mean-reversion(SWING_PULLBACK_BUY/EVENT_GAP_FILL/oversold)은 미요구=조용한 흡수형 좋은 후보 보존. pocket pivot rvol_confirm은 어댑터 producer-specific 유지. 책임경계 A(recall 무영향=트레이더 게이트)·화이트리스트 자가검증. **재검토 후보(Codex 지적)**: gapdown_reclaim_engine의 현 rvol_confirm은 reclaim≠continuation이라 의미 어긋남 — 별도 판단(어댑터 조건 변경=별 슬라이스).
- [~] **SCAN-8 specialist 6종 등록**(ORB/VWAP/Momentum/Swing/Gap/Event) — **Momentum ✅(2026-06-04)**: `specialists/momentum.py` detect_52w_breakout(Minervini)+detect_pocket_pivot(O'Neil) V2 1:1 포팅(look-ahead 가드·매직0·honest-None) + adapters 2엔진(family_scores 비움·3상태·화이트리스트) + `_ENGINES`/`_DAILY_STRUCTURE_ENGINES` 등록. Codex 검수(MAJOR-3 stdev n<2 honest-None 채택, off-by-one은 V2 1:1 충실로 기각). **🆕 Volatility squeeze 쌍 ✅(2026-06-05, `9fddd30`, 1653 passed)**: `specialists/squeeze.py` detect_bb_squeeze(V2 C1 Bollinger 1992: BB(20,2) width 3M 10pctile 압축→어제상단 돌파+vrat>2.0)+detect_ttm_squeeze(V2 C3 Carter 2007: 어제 BB⊂KC→오늘 BB가 KC 상방+momentum≥0.5%+vrat≥2.0). 순수·SqueezeParams·look-ahead 가드·_percentile(numpy type-7 호환)·population std. adapters bb_squeeze_engine(resistance=어제상단·SWING_BREAKOUT)/ttm_squeeze_engine(support=BB미드·SWING_BREAKOUT, family_scores 비움)+engine_router/specialist_runner 등록. Codex /codex-quant CRITICAL 0/MAJOR 1(TTM KC가 V2 SMA-of-TR 대신 V3 wilder_atr→flip 가능, SMA경로 기각[원칙D·measure후가중상 V2 parity 비목표]·docstring flip 명시 채택). +23 tests. **🆕 잔여 일봉 디텍터 3종 ✅(2026-06-05, `4a6baf1`, 1687 passed)**: `volume_surge.py`(detect_volume_money_surge Llorente 2002: green+₩money≥100억+vol_mult≥5)·`pullback.py`(detect_52w_high_pullback George-Hwang 2004: close∈[0.90,0.95]×52w高+RSI[50,60]+Stage2)·`tail_reversion.py`(detect_tail_risk_reversion De Bondt-Thaler 1985: drop≤-5%+vrat≥2+RSI<30+close>52w低×1.05). 중복 due-diligence: volume_surge=₩money+green distinct(scout는 vol_mult만)·tail=near-low 패닉 distinct(oversold=상승추세 dip+green반전). RSI=V3 wilder_rsi(V2 SMA-RSI 편차)·52w today 포함 causal·mcap/price drop(universe·deliberate widening). adapters 3엔진+등록. **Codex /codex-quant CRITICAL 0/2 MAJOR+3 MINOR 전부 소비층 채택**: volume_surge support=폭증봉저가(watcher 트리거)·**tail=tag-only**(support=52w低+SWING_PULLBACK_BUY는 watcher thesis 역전→playbook/level 제거)·pullback min_bars 253 의도·mcap widening doc. +34 tests. **→ SCAN-8 일봉 디텍터 매트릭스 잔여 완료**(제외: kr_momentum_breakout_strict/kr_mean_reversion_oversold[FAIL 재설계]·kr_hidden_multibagger[factor backtest]). **ORB/VWAP=분봉(SCAN-6 영역)·연동은 측정후**. 전부 vote/level/playbook만·점수가중 금지(측정후)
- [~] **SCAN-9 VKOSPI/sector RS/DART/종가강도** — regime-aware quota, 섹터 주도주, DART swing/long soft. **종가강도 ✅(2026-06-04, 1532 passed)**: `close_strength.py`(순수) compute_close_strength(종가 당일레인지 위치+레인지 확장) + always-run `close_strength_engine`(CLOSE_STRONG/WEAK/RANGE_EXPANSION/NEUTRAL/NA 태그, **family_scores 비움=측정후가중**) — 목표 "그날 잘나갔던 종목" 1차 신호. Codex 검수(랭킹격리·look-ahead·NA정직 confirmed, MEDIUM-1 finite/LOW 범위밖→None 채택). **연기**: MEDIUM-2(reject_tracker가 close-strength tag/numeric snapshot 미저장→측정 불가, Track2 verdict 슬라이스서 soft_score_snapshot 확장 필요=측정후가중 루프 완성 **→ ✅해소 2026-06-05 `a308d63` tag_verdict**: accepted candidate가 engine_votes 보존하므로 별도 snapshot 불요, 태그별 forward verdict가 모든 soft 태그[디텍터·sector RS·supply/short/news/intraday·종가강도] 효용 측정. 첫 측정 CLOSE_STRONG lift2.5·CLOSE_WEAK 0.0. measure-then-weight 루프 닫힘). **🆕 sector RS ✅(2026-06-05, `afbc17f`, 1705 passed)**: `sector_rs.py`(순수 cross-sectional: compute_sector_rs_map[member 시총가중 수익률→섹터RS=섹터−시장수익률→rank→leading/lagging 분위, full-market benchmark·상호배타·매직0]+SectorRsLookup[종목→자기섹터 RS]) + `krx_sector.py`(어댑터: get_market_sector_classifications 업종명/등락률/시총→SectorMemberReturn, **1일 RS v1**[등락률 직접·ago fetch 불요·5d 확장은 측정후]·NaN 업종명 drop·필수컬럼 fail-loud) + signal_enrichment(SectorRsProvider+sector_rs_vote[SECTOR_LEADING/LAGGING·family 비움]+enrich_sector) + scan_orchestrator/scan_runner.build_sector_rs_provider(KOSPI+KOSDAQ 머지·최신완료세션·**KR partial→full omit**=cohort 오염방지) 배선. 라이브 e2e(06-04 28섹터/2770종목·유통 leading·통신/IT/전기전자 lagging·005930 rank26). Codex /codex-quant CRITICAL 0/2MAJOR+2MINOR 채택(NaN drop·partial omit·상호배타가드+Params검증·full-market doc). +18 tests. 측정후가중(Track2). **잔여: DART**(from-scratch API 어댑터, kr_dart_pead FAIL 재설계 부담 — 자체 설계 세션)·**VKOSPI 공포**(4소스 전멸=소스확보 후).

**발전 제안(GPT Pro, 측정후가중 규율 하)**: ①confluence meta(family 교집합 태그) ②sector RS rotation(한국 테마장=섹터 주도주가 단독핫보다 실용) ③event half-life(뉴스/공시 시간감쇠 태그) ④regime-aware quota(bull/neutral/bear별 breakout/pullback/reversal 정원) ⑤gap statistics warehouse(전일 종가강도·after거래·뉴스량 vs 익일 시초/15분/60분 수익률 누적→calibration 재료)

### 트랙 A — v3_discord (스캔 / 분석 / 브리핑)
`shared/candidates/*.json` seam 외 트랙 B와 무의존 → 게이트 0과 병렬 가능(일봉 specialist·데이터 배선은 주문경로 무접촉).

**A-1 스캔 시스템 ✅ 라이브 작동(2026-06-02, KRX-first, 1334 passed)** — discord 펀넬이 라이브 KRX 일봉으로 candidate 파일 생산. **전략 결정(Codex 상의+확정): KRX-first**(env/discord.env엔 KIS 키 없음 + KRX 일봉으로 premarket 필수 필드[market_cap/OHLCV/atr14/avg_vol20/rvol/prior_high·low] 전부 조달 → KIS 스택 common 승격 불필요). 라이브 e2e 검증: universe 2502→filtered 523→scout 66→candidates 10, DQ=OK, parse round-trip 통과, 33.5s.
- [~] A-1-1 KIS 스택 common 승격 — **DEFER(KRX-first로 daily는 불요)**. intraday VWAP/분봉(A-2-5)에서만 필요 → 그때 묶음.
- [x] **A-1-2 `build_live_provider` ✅** — `KrxBarProvider`(`krx_bar_provider.py`) 반환. BarProvider+DailyHistoryProvider 둘 다 구현. `krx_ohlcv.py`(순수 파서 by_ticker/by_date+thin 페처, 실측 컬럼). 거래일 캘린더=레퍼런스 ticker by_date(주말 0봉 함정 회피)·오늘 partial 제외·RVOL 분모=이전20일·부족이력 정직 제외·floor 가드·retry/backoff.
- [ ] A-1-3 분봉 13콜 페이지네이션 라이브 검증(`fetch_minute_bars`) — **KIS 분봉, A-2-5(intraday)로 이동**(KRX-first 일봉 스캔엔 불요)
- [x] **A-1-4 launchd 장전 스캔 스케줄 활성 ✅(2026-06-02, 등록+kickstart 검증)** — `scripts/launchd/com.stockbot.v3.discord.scan.plist`(평일 08:30 KST·StartCalendarInterval·RunAtLoad=false·one-shot, **읽기전용=무인 BUY 리스크 없음**=order_loop launchd와 다름). `~/Library/LaunchAgents/`에 설치+`launchctl bootstrap gui/501` 완료. kickstart 라이브 검증: exit 0, candidate 10+reject 2494 생산, ~80s, DQ=OK. reject_records 축적 시작=Track2 데이터.
- [x] **A-1-5 KRX authed provider 실배선 ✅** — `build_live_provider`가 `authenticate_krx(settings)` 선행+KrxBarProvider 조립. `discord.env` KRX_ID/KRX_PW 0600.
- [x] **A-1-6 ✅(2026-06-02)** 단일 레퍼런스 캘린더(005930) → **KOSPI 지수(1001) 캘린더**로 교차(개별종목 정지 무관) + writer per-candidate quarantine+self-validate + floor 가드 + data_quality_gate exact-mode(`bar!=ref`)·isfinite corrupt 가드. (잔여 ①candidate_type/②key_levels/⑤stub-오염 = A-0 DEFER 블록).

**A-2 분석 시스템 = specialist + soft context** (specialist_runner 현재 전부 stub) → Phase 1-B / Phase 6
- [x] **A-2-1 V2 스캐너 포팅 매트릭스 ✅(2026-06-02 전수검수)** — 실제 47개(보고서 "26"은 오산) + 핵심 엔진 6개를 5에이전트 병렬 정독+Codex 교차. **결과: hard 폐기 단 3건(전부 V2 저자가 백테스트로 음의 엣지 확인). 나머지 전부 포팅/보류/통합**(무근거 폐기 0). → 전체 표는 아래 **"📋 A-2-1 매트릭스"** 절
- [~] **A-2-2 VCP Pivot — 순수 디텍터 ✅(2026-06-02, 1255 passed)** `v3_discord/scanner/specialists/vcp.py` `detect_vcp(bars, VcpParams)→VcpResult`. Codex 설계+코드 2회 검수(버그 4건 수정: base[0] gap누락·limit_like 단방향·dry-up 정렬·min_bars≥252). causal ATR zigzag·52w 고점 latest제외·tolerance monotone·facts-on-reject·매직넘버0(전부 params). **잔여(specialist 결선)**: ⚠️아래 A-0 의존 — BarData에 일봉 history 없음 → specialist 어댑터+provider 배선은 history 실린 뒤
- [~] **A-2-3 Oversold Reversal — 순수 디텍터 ✅(2026-06-02, 1269 passed)** `specialists/oversold.py` `detect_oversold_reversal`. **V2 naive(1y FAIL) 그대로 포팅 안 함** — falling-knife 필터 재설계: oversold(RSI14)+반전봉 확정(close>open∧>전일종가)+**close>MA200**(평균회귀는 secular 상승추세 내에서만 robust, near_support는 fact만=하락장 신저가가 "지지근접" 오인 방지)+capitulation 거래량(급락 이전 baseline 대비). 신규 공유 `common wilder_rsi`(Wilder RMA)+`specialists/_util.py`(DailyBarLike·bars_finite_valid·sma, vcp도 재사용). Codex 코드검수 버그 2(open 범위검증·support slice 5단축)+bias 1(capitulation 분모 희석) 수정. 결선 잔여=A-0/A-1(VCP와 동일)
- [~] **A-2-4 Gapdown Reclaim — 순수 디텍터 ✅(2026-06-02, 1277 passed)** `specialists/gapdown.py` `detect_gapdown_reclaim`. 일봉 갭다운+당일 회복 아키타입(V2 mean_reversion B3·vwap_reclaim_dip 근거): gap_pct≤-3%+green(close>open)+range_recovery≥0.6(종가 당일레인지 상단)+vrat≥2(급락前 baseline 대비)+close>MA200(falling-knife 필터). high-recall setup. Codex 코드검수 real issue 0(oversold 검증구조 재사용). 결선 잔여=A-0/A-1. **→ 일봉 specialist 트리오(VCP/Oversold/Gapdown) 순수 디텍터 완료**
- [x] **A-0 specialist 결선 ✅(2026-06-02, 1302 passed; Codex 상의+적대적 검수)** — 일봉 history 적재 + 디텍터 엔진 등록 완료. **아키텍처 결정(Codex gpt-5.5 xhigh 상의, 코드 직접 검증)**: history는 `BarData`가 아니라 **`ClassifiedCandidate.completed_daily_history`**(L3→L4 경계, BarData는 단일 post-indicator bar 역할 유지) + `daily_history_attempted` 플래그. DailyBar 모델은 **`common/market_data/daily_bar.py`** 신설(A-1 read-only KIS 파서 common 승격 시 직접 생산 — discord가 v3_trader import 불가). 어댑터 `specialists/adapters.py`(vcp/oversold/gapdown_engine: detector→SpecialistVote, **family_scores 비움=랭킹 무영향 §6.7**, key_levels/playbooks/activation은 candidate_schema 화이트리스트 값만, **3상태 분리** NOT_EVALUATED[NO_DAILY_HISTORY 미수신/UNUSABLE_DAILY_HISTORY detector None] vs EVALUATED_FALSE vs DETECTED — 결측이 "패턴없음"으로 둔갑 금지) + `_ENGINES` 명시 등록(미등록=_stub_engine 날조 차단) + `engine_router._DAILY_STRUCTURE_ENGINES`(attempted∨history시 route) + `scan_orchestrator.DailyHistoryProvider` seam(scout 통과분만 부착=rate-limit). e2e: 실 VCP 베이스→파일 VCP_DETECTED+SWING_BREAKOUT+round-trip parse. **잔여=A-1**(get_daily_history 라이브 구현=build_live_provider). +25 tests. Codex CRITICAL 0/MAJOR 1 채택(provider 시도-but-None→NO_DAILY_HISTORY 정직)/MINOR 1 채택(UNUSABLE 재명명).
  - [x] **③ writer fail-loud ✅(2026-06-02, Codex 재검수 채택)** — `candidate_writer`의 조용한 drop → **per-candidate quarantine**(비화이트리스트 playbook/activation/risk_flag 가진 후보만 skip+`log.error` 표면화+다음 ranked로 top_n 채움; 전체 scan raise로 안 죽임=high-recall 보호) + **최종 `parse_candidate_file` self-validate**(쓰기 직전 round-trip, 실패=writer/엔진 버그 hard-fail=`CandidateWriterError`). Codex 정정 채택 근거: 조용한 drop은 activation 게이트 약화·risk_flag(hard-block/soft-penalty) 침묵 제거 → quarantine가 옳음. 4 tests.
  - [x] **④ 단일 레퍼런스 캘린더 교차검증(A-1-6) ✅(2026-06-02)** — 005930 단일 ticker by_date → **KOSPI 지수(1001) `get_index_ohlcv_by_date` 캘린더**로 전환(시장 개장일=지수 산출일, 개별종목 정지 무관). `calendar_fn` 주입형(테스트 hermetic)+기본 지수. floor 가드(유효종목<500 fail-loud) 유지. 라이브 검증.
  - [ ] **① candidate_type 정합(MAJOR, DEFER 유지)** — 어댑터가 allowed_playbooks(SWING_BREAKOUT 등)는 추가하나 candidate_types는 classifier 전유라 미갱신 → trader watcher `allowed_playbooks[0]`/activation `candidate_types[0]`·`level_respect`(SWING_BREAKOUT이면 resistance 우선) 의미 어긋남. **Codex partial fix 후보**: 라우팅 후/writer 전 출력 `candidate_types[0]`만 primary playbook에 정렬(re-routing 안 함=stub 미생성). **그러나 defer 유지**: (a) trader 소비 라이브 미배선→reorder 정합성 검증 불가(원칙 G), (b) 정렬=측정성 primacy 주장(A-0 결정: 측정 전 보류), (c) SWING 엔진 실구현+trader intake 배선+측정과 함께 홀리스틱 해결. → **#5(stub)와 묶어 처리**.
  - [ ] **② key_levels 충돌(MINOR, DEFER)** — VCP support(base_low) vs oversold support(recent_low) 같은 candidate서 ranker `.update()`로 후자가 덮음. schema 단일 support 슬롯 → playbook-scoped levels 또는 primary-playbook semantics(=①) 선행 필요. ①과 함께.
  - [x] **⑤ stub-engine 랭킹 오염 ✅ Stage-1 근본수정(2026-06-02, 대표님 "대공사라도 근본 해결" + Codex 심층설계)** — **재프레이밍**: 근본 원인=날조이므로 해결=정직성 수술+측정-후-구현(미측정 엔진을 더 만드는 게 아님). **Stage-1(정직 측정 모드)**: ①`_stub_engine` 폐기→`_not_implemented_engine`(empty family_scores+`NOT_IMPLEMENTED:<name>` vote) ②`_regime_engine`→empty+`REGIME_NOT_EVALUATED`(중립50 날조 제거) ③`_liquidity_engine`→empty(0-100 magic 변환·중복 low_liquidity flag 제거, universe_filter가 hard gate) ④`family_score_aggregator` risk 미측정 시 100 invert 금지(0 유지) ⑤**`candidate_ranker` 매직 가중합(_CONTEXT/_INTRADAY/_SWING_WEIGHTS) 폐기→scout_score(측정 실신호) 정렬**(SELECTION_POLICY=scout_score_v0, context/intraday/swing 3필드=scout_score) ⑥reject `soft_score_snapshot`(scout/rvol/level)+`selection_policy` 각인(forward 상관분석) ⑦formatter CTX/INT/SWG→SCOUT ⑧ScoutResult finite 검증·event_logs conviction 주석 정정. 라이브 확인: family_scores 전부 0(날조 제거)·scout_score 내림차순. +8 honesty 회귀가드. Codex 검수 CRITICAL 0/MED 1·LOW 3(③④ 채택, MED-1/LOW-2 defer). **Stage-2(측정 후)**: reject_tracker forward verdict 누적→A-2-8 calibration→측정된 edge만 가중 재도입 + 실 type-routed 엔진(A-0처럼 vote/level만, 점수 날조 금지) + archetype quota 집행.
    - [ ] **MED-1(defer, bug-only)**: writer per-candidate quarantine 발화 시(엔진 whitelist 버그) 실제 accepted set과 RANK_QUOTA reject(`ranked[top_n:]` 기준)가 어긋날 수 있음. 현재 엔진 honest라 미발화. Stage-2서 writer가 최종 accepted 반환→orchestrator가 그 기준으로 reject 계산.
    - [x] **오염 격리 가드 ✅(2026-06-02, 대표님 "오염 데이터 섞임" 지적 + Codex)**: 오늘 pre-Stage-1 오염 산출물(candidate+reject jsonl, gitignored) 삭제 + **모든 reject에 `reject_context={selection_policy, git_sha(None→"unknown"), scan_mode}` 각인**(이전 `{}` → 코드버전/정책/모드별 Track2 격리 가능). git_sha 1회 계산. 회귀가드 테스트. 내일 08:30 honest 정기실행이 깨끗하게 시작.
    - [ ] **Track2 forward verdict 소비자 필수 가드(Codex, 구현 시)**: ① `RejectRecord.from_dict` 추가 시 `reject_context.git_sha==expected ∧ selection_policy==expected ∧ git_sha≠"unknown"` 없으면 **fail-closed 제외**(오염 cohort 차단). ② same-day rerun append는 `(scan_id, symbol)` group/dedup(scan_id 이미 각인). ③ accepted baseline을 run별로 재구성하려면 candidate overwrite 의존 금지 → run_id별 accepted snapshot 별도 영속. ④ `append_jsonl` lock-free → launchd one-shot 단독 가정(수동 재실행과 스케줄 겹침 금지, 운영 주의).
- [ ] A-2-5 L4 SPECIALIST: ORB / VWAP Reclaim (intraday — 분봉 provider 의존, A-1-3 후)
- [ ] A-2-6 L5 Confluence 메타(specialist cross-validation → family_score_aggregator)
- [~] A-2-7 DART/BOK/Naver soft context 어댑터 3종(`krx_investor_flow` 패턴: 순수 시그널+어댑터+thin wrapper). **Naver 뉴스 velocity ✅ 라이브 배선 완료(2026-06-02)**: `news_velocity.py`+`naver_news.py`(NaverNewsProvider: 티커→종목명[pykrx get_market_ticker_name 캐시]→뉴스검색, fail-soft)+`scan_runner.build_news_provider`(NAVER 키 있으면 주입·없으면 omit)+`discord.env` 키. 라이브 e2e(삼성전자 56건/3h surge·빙그레 1건 정상·없는티커 fail-soft). family_scores 비움=랭킹 무영향(forward verdict 측정 후 가중). Codex High 2건 수정(pykrx import fail-soft·broad except). **잔여**: DART(재무)·BOK(매크로) 어댑터 2종.
- [ ] A-2-8 family score 가중 **calibration**(reject_tracker forward verdict 누적 후, 매직넘버 금지·원칙 G)
- ⚠️ 각 specialist fixture 50건+(정상/경계/이상)가 코드보다 비쌈 — 작업량에 fixture 포함

**A-3 브리핑 시스템** (현재 embed formatter만. 7섹션·`CandidateBrief` 없음) → Phase 6
- [x] **A-3-0 Discord 봇 상주 연결 ✅(2026-06-03)** — `v3_discord/main.py` 봇이 launchd 상주(`scripts/launchd/com.stockbot.v3.discord.bot.plist`, KeepAlive·RunAtLoad·재부팅 자동시작). DISCORD_TOKEN=V2 분석 봇 토큰 이관(env/discord.env, V2 폐기 예정이라 충돌 없음)+DART/BOK/NEWS/FRED 분석키 미리 이관(A-2-7 대비, 현재 미소비). 봇 ready 검증=복사기#0768 로그인·Gateway·tree.sync·서버1개. **read-only(/scan 조회만, 주문0)=무인 안전**. ⚠️message_content intent 없음(슬래시커맨드 무관, prefix만 불가). **현재 /scan=요청 응답만**(자동 채널 포스팅=A-3-2~4 미구현). ⚠️토큰 대화 노출(본인 머신 한정, V2 폐기로 재발급 보류)
- [ ] A-3-1 `common/contracts/candidate_brief.py` 신설(seam=common이어야 양쪽 import, to_dict/from_dict)
- [ ] A-3-2 brief_writer(`shared/candidates/briefs/*.json` atomic, candidate_writer 통합/분리 결정)
- [ ] A-3-3 7섹션 고정 양식(현재 판단/선정 근거/진입 조건/무효화 조건/주요 리스크/데이터 품질/다음 관찰)
- [ ] A-3-4 채널별 포맷터(Discord embed / Telegram / dashboard 동일 brief)
- [~] **A-3-6 `/scan` on-demand 라이브 재스캔 ✅일부(2026-06-03)** — `/scan refresh:true`=현재 세션 mode(`current_scan_mode`: 장중 INTRADAY/장전 PREMARKET/그외 CLOSE)로 라이브 스캔. `execute_live_scan`(launchd main과 공유, capture_rejects=False=reject 영속 안 함=Track2 오염 방지). 읽기 경로 mode fallback CLOSE→INTRADAY→PREMARKET. 동시 refresh `asyncio.Lock`(pykrx 전역세션 비thread-safe, Codex HIGH). +6 tests. **잔여(Codex HIGH/MEDIUM)**: ①**post-close 오늘봉 미반영**=`KrxBarProvider`가 오늘 날짜 무조건 제외(`d<today`)→장마감 후 refresh해도 어제 데이터(대표님 "오늘 장마감 종목" 미충족). 수정=장마감 후 오늘 완료봉 포함(provider mode/시각 인지)+다음 거래일 by_ticker 오늘 데이터 probe(휴장이라 오늘 불가) ②holiday 미인식(`is_kr_continuous_session` 공휴일 모름)→휴일 INTRADAY 라벨, kospi stale 거래일캘린더와 같은 근본(거래일 캘린더) ③INTRADAY honest-labeling(분봉 provider A-2-5 전까지 일봉 근사)
- [ ] A-3-5 `/scan` 커맨드 brief 소비 확장(현재 읽기만)

### 트랙 B — v3_trader (매매 / 텔레그램 / 운영)
B-1(매매 점화)=게이트 0. 나머지:

**B-2 텔레그램 알림** (현재 `main.py` 인테이크 `notify_load_report` 1곳뿐. 라이브 루프 이벤트 알림 전무) → Phase 5/6
- [ ] B-2-1 알림 발화 정책 확정((a)상태변화시만 (b)hourly digest (c)ARMED 임박 — calm=조용=정상)
- [ ] B-2-2 체결/청산/진입 알림(order_loop fill/exit 이벤트 → 텔레그램, 토큰 로깅 금지 유지)
- [ ] B-2-3 CRITICAL 경보 라우팅(naked·daily-loss·DATA_STALE·kill-switch flip 즉시)
- [ ] B-2-4 "마지막 체크 시각" 헬스 표시(봇 생존 확인)
- [ ] B-2-5 브리핑 채널 연동(A-3 brief를 텔레그램으로)

**B-3 대시보드 / 운영** → Phase 4 후속
- [x] **B-3-1 crypto 대시보드 미커밋 11건 ✅ 커밋 완료(`caa4beb`, 2026-06-02)**
- [ ] B-3-2 라이브 루프 → dashboard_state 실데이터 검증(게이트 0 후)
- [ ] B-3-3 monitor cycle 명시·문서화(observe 5s / scan 30s 기존 유지)

### 공통 / 대표님 결정 필요 (검토 보고서 §5)
- [ ] CandidateBrief seam 위치 → `common/contracts/` 확정 권고(A-3-1)
- [ ] EntryReadiness → 신규 enum ❌, 기존 `ActivationState+EntryAction+Archetype` derived view(중복 금지)
- [ ] replay/백테스트 인프라 → (a)신규 (b)V2 흡수 (c)외부도구 — V3에 replay 모듈 부재
- [ ] OpenAlice 통합 보고서 합본 여부(별도 Phase / 통합 / 일부 흡수)
- [ ] CRYPTO IMP-228/229/289 흡수(R-multiple 불변·position_reconstructor·EXTEND_ON_PROOF)

### 권장 실행 순서
1. **게이트 0**(B-1-1~3) — 안전 전제
2. **A-2-1** V2 매트릭스 + Phase 6 채번
3. **병렬**: A-1 데이터 배선 ∥ A-2-2~4 일봉 specialist 3종(probe 무관)
4. **공통 seam**: CandidateBrief(A-3-1) + replay 인프라 결정
5. A-3 브리핑 + B-2 텔레그램(brief 소비자)
6. A-2-8 calibration(continuous, reject_tracker 1주 누적 후)

---

## 📋 A-2-1 V2 스캐너 포팅 매트릭스 (2026-06-02 전수검수 완료)

> 5에이전트 병렬 정독(`/Users/ljm/STOCKBOT_V2`) + Codex 교차. 디스포지션 **최종 판단=메인 클로드**(에이전트는 사실수집).
> **대표님 규칙(무근거 폐기 금지) 준수**: hard 폐기는 V2 저자 본인이 백테스트로 음의 엣지를 문서화한 3건뿐(소스 직접 확인). 데이터 부재 US 스캐너도 "삭제"가 아니라 **아이디어 보류(backlog)** — KR 데이터 생기면 재이식.
> 범례: 🟢포팅-L4일봉(probe무관, 즉시) · 🔵포팅-L4분봉(A-1-3 후) · 🟡포팅-scout(KIS실시간/프로그램 TR 가용 확인 후) · 🟣포팅-soft(DART어댑터 후) · ⚪이미V3존재(통합·신규금지) · 🟠보류-데이터부재(아이디어 backlog) · 🔧인프라(스캐너 아님) · ❌폐기(근거명시)

### 🟢 PORT-L4 일봉 archetype (probe 무관, A-2-2~4 즉시 착수)
| V2 파일 | 셋업 | 핵심 임계값(실측) | 근거 |
|---|---|---|---|
| momentum.py A2 scan_52w_breakout_confirmed | 52w 신고가 base&break | 52w高×0.99, base std<6%, vrat≥2 | Minervini 정석, 임계값=문헌 |
| momentum.py A3 scan_pocket_pivot_v2 | 포켓피벗 | vol>직전10일 음봉vol max, RS>80/3M≥10%, vrat≥2 | O'Neil 캐논 |
| kr_momentum_breakout_strict.py | 과매수 연속돌파 | RSI≥65, vrat≥2, 20일高 | 🔻**재설계 후**(아래 ⚠️FAIL) — 아키타입만 |
| kr_volume_money_surge.py | 거래대금 폭증 | 거래대금≥100억, vrat≥5, 양봉 | Llorente 2002, 임계값 방어가능 |
| kr_mean_reversion_oversold.py | 과매도 바운스 | RSI≤28, BB하단×1.02, vrat≥1.3 | 🔻**재설계 후**(아래 ⚠️FAIL) — 아키타입만 |
| mean_reversion.py B1 oversold_bounce | 과매도 반등 | RSI2<10, RSI14<35, 50일低±2%, vrat≥2 | Connors-Alvarez 2009 |
| mean_reversion.py B3 gapdown_recovery | 갭다운 회복 | gap≤-5%, vrat>3, RSI<40 | gap proxy KR ±30% 유효 |
| tail_risk_reversion.py | 5σ 패닉 반전 | -5%급락, vrat≥2, RSI<30, 52w低×1.05 | De Bondt-Thaler 1985 |
| us_52w_high_pullback.py | 52w高 풀백+RSI회복 | 풀백 90~95%, RSI50~60, MA50>MA200 | George-Hwang 2004 → **KR 데이터로 재이식** |
| volatility.py C1 bollinger_squeeze | BB 스퀴즈 돌파 | BB(20,2) width<10pct, vrat≥2 | Bollinger 1992 |
| volatility.py C3 ttm_squeeze | TTM 스퀴즈 | BB⊂KC, momentum>0.5% | Carter 2007 |
| kr_hidden_multibagger.py | 소형주 멀티배거 7팩터 | F-Score+flow+VCP(ATR30/90≤0.7) | ⚠️팩터 가중 backtest 후(−20pt 디스카운트 임시), VCP 컴포넌트=A-2-2 재활용 |

### 🔵 PORT-L4 분봉 archetype (A-1-3 분봉 provider 검증 후)
| V2 파일 | 셋업 | 비고 |
|---|---|---|
| orb_breakout.py | ORB 09:00–09:15 돌파 | Zarattini-Aziz 2023, KR 1분봉. **A-2-5 본체** |
| kr_intraday_orb_shadow.py | ORB strict 래퍼 | vrat≥3 BULL-only, shadow 검증용 |
| microstructure.py E1 orb_breakout_v2 | ORB 15분봉 변형 | orb_breakout과 통합 검토 |
| microstructure.py E2 vwap_reclaim | VWAP 되돌림 | VWAP reclaim L4(A-2-5) 본체 |
| vwap_reclaim_dip.py | 갭다운+VWAP 회복 | 현재 일봉 proxy(약함)→분봉으로 격상 |
| us_intraday_orb.py | US ORB | 아키타입만 KR 이식(데이터는 KIS분봉) |
| anchored_vwap.py | 앵커드VWAP 지지/저항 | 🔧 feature(specialist 서브컴포넌트) |
| connors_rsi.py | ConnorsRSI | 🔧 feature(보조 점수, KR 독립 backtest 후) |

### 🟡 PORT-scout (KIS 실시간/프로그램/공시 TR 가용성 확인 후)
| V2 파일 | 신호 | 데이터(TR) |
|---|---|---|
| kr_strength_surge.py | 체결강도+호가 불균형 | KIS inquire-ccnl/asking-price(live-only) |
| kr_strength_volume_divergence.py | 은닉매집(강체결+저볼륨) | KIS 체결강도 ⚠️-1%~+2% 범위 과적합 의심→shadow |
| kr_bulk_trade_surge.py | 대량체결 클러스터 | KIS 순위 TR(env 임계값) |
| kr_program_net_acceleration.py | 프로그램 순매수 가속 | KIS FHPPG04650101(R39.11 신규) |
| kr_institutional_absorption.py | 기관 흡수 4조건 | KIS 프로그램+체결강도 |
| kr_broker_foreign_top.py | 외국계 창구 우위 | KIS member_traders/Naver(fragile) |
| kr_credit_balance_drop.py | 신용잔고 급감 | KIS FHPST04760000/KRX(probe) |
| kr_vi_status_pre_surge.py | VI 발동/재점화 | KIS VI status(live-only) |
| kr_afterhours_gap_up.py | 시간외 갭업 | ⚠️KIS FHPST02320000 **현재 미작동**(probe 필수), Berkman-Truong 2009 |

### 🟣 PORT-soft DART 펀더멘털 (DART 어댑터 후, archetype 가중 0/20-30/50%)
| V2 파일 | 신호 | 비고 |
|---|---|---|
| sue_pead.py | SUE/PEAD 엔진 | Bernard-Thomas 1989 코어, US/KR YoY proxy. lookahead US/KR 통일 필요 |
| kr_dart_pead.py | KR EPS YoY surprise | 🔻Bartov-Krinsky 2002, DART 어댑터 의존 + **V2 1y/5y FAIL Sharpe-9.23**(아래 ⚠️) → 어댑터 후에도 재검증 전 비활성 |
| event_pead.py | PEAD strict | US경로 즉시·KR=event-only(DART 후) |
| fundamentals.py D1/D2/D3 | CANSLIM/PEAD/insider | soft context |
| kr_piotroski_quality.py | Piotroski F≥7 | ⚠️KIS CFO=영업이익 proxy(메타 플래그) |
| kr_value_growth.py | Graham+Lynch GARP | PER<15/ROE≥15/매출≥10% |
| beneish_mscore.py | 분식 M-Score | US 8변수 hard gate·KR 4/8 yellow-flag |
| _kr_fundamentals_lib.py | F-Score 계산 유틸 | 🔧 helper(proxy 플래그 유지) |
| single_stock_leverage_pead.py | 레버리지ETF PEAD | US-only·하드코딩 10쌍→보류(KR 단일레버 ETF 한정 검토) |

### ⚪ 이미 V3 존재 (통합만, 신규 스캐너 생성 금지)
| V2 파일 | V3 대응 |
|---|---|
| foreign_buying_streak.py | `krx_investor_flow.py`+`supply_flow.py`(Kim-Park 2014) |
| kr_foreign_inst_streak.py | 동일(R39.10 KIS confluence는 enhancement로만) |
| kr_short_squeeze.py | `krx_short_interest.py`+`short_interest.py` |

### 🟠 보류 — 데이터 부재(US-only), 아이디어는 backlog (삭제 아님)
| V2 파일 | 왜 지금 못 함 | 아이디어 보존 |
|---|---|---|
| us_insider_buy_acceleration.py | SEC Form4 KR 부재 | 임원매수 가속 → DART 공시로 재구성(future) |
| insider_buying_cluster.py | SEC Form4 | 클러스터 매수 → DART(data-gated) |
| famous_fund_13f_tracker.py | 13F-HR KR 부재 | 기관 포트폴리오 추적 → 금감원 공시(future) |
| us_reddit_wsb_buzz.py | Reddit=US커뮤니티 | retail buzz → 네이버/커뮤니티 buzz(future) |
| wsb_velocity_spike.py | Reddit baseline | velocity spike → KR buzz baseline 수집 후 |
| us_gap_up_continuation.py | KRX 연속 프리마켓 없음 | 🔻**정정(2026-06-02)**: KR도 09:00 시가 갭 존재 → "갭업+초반 유지" 아키타입은 KR 시초가에 이식 가능(ORB·momentum A4와 중첩). US 데이터 바인딩만 폐기, 아키타입은 🔵 분봉 specialist 후보로 보존 |
| us_volume_money_surge.py | — | KR판=`kr_volume_money_surge`(🟢)로 이미 커버 |

### 🔧 인프라 (스캐너 아님, 공유 모듈로 포팅)
| V2 파일 | 역할 | V3 배치 |
|---|---|---|
| market_regime.py | regime+VKOSPI 게이트 | regime 게이트(VKOSPI fetch 미실측→probe) |
| sector_rotation.py / sector_macro.py F1 | 섹터 5d RS | L5 점수 팩터 |
| sector_macro.py F2 | 매크로 정렬(yield/VIX/200MA) | regime soft |
| confluence.py G1/G2 | RR≥3 다중수렴 / Chandelier | **L5 Confluence 메타(A-2-6) 본체** |
| us_kr_sentiment_transfer.py | US강세→KR mega 갭업 | KR 매크로 scout(이미 KR출력) |
| leveraged_etf_rebalance.py | 레버리지ETF 리밸런스 | KODEX 레버리지 이미 지원, VKOSPI 통합시 |

### ⚠️ V2 백테스트 FAIL 기록 — 포팅 전 재검증 의무 (Codex 교차검수 발견, 2026-06-02)
`pipeline/docs/HANDOFF_TO_CODEX_2026-05-20.md:121-123` + 결과 JSON(`R39_5_kr_*`/`R39_6_kr_dart_pead_*`)에 V2 KR 스캐너 3종 FAIL 문서화. **hard 폐기 아님**(소표본 1y FAIL+naive 구현, 아키타입은 유효=Codex 동의) **but 그대로 포팅 금지** — V3는 confirmation factor(RS·sector leadership·support·volatility regime, Codex 제안) 추가 재설계 + reject_tracker 재calibration 후에만 활성:
| V2 파일 | FAIL 기록 | V3 조치 |
|---|---|---|
| kr_mean_reversion_oversold.py | 1y FAIL n=11 win27% | 🔻 Oversold L4(A-2-3)는 아키타입만 차용, V2 임계값/구조 그대로 금지 |
| kr_momentum_breakout_strict.py | 1y FAIL n=36 win42% | 🔻 momentum L4는 confirmation factor 추가 재설계 |
| kr_dart_pead.py | 1y FAIL n=5 / 5y FAIL n=16 Sharpe-9.23 | 🔻 DART 어댑터 후에도 재검증 전 비활성(5y도 FAIL=가장 강한 음의 증거) |

### ❌ 폐기 — 근거 명시 (V2 저자 백테스트 음의 엣지, 소스 직접 확인)
| V2 파일 | 폐기 근거(V2 주석 실측) |
|---|---|
| momentum.py A5 scan_obv_breakout_divergence | `momentum.py:800` "FAIL (-42.7 / n=55) — 폐기 권장" |
| mean_reversion.py B2 scan_pullback_to_ma20 | `mean_reversion.py:226` "FAIL — 폐기 권장" (Sharpe -3.17/-5.94/-3.30) |
| volatility.py C2 scan_nr7_compression | `volatility.py:369` "DEPRECATED, 3변형×3년 모두 FAIL (-4.91/n=217)" |

> _r39_2_loose_variants.py = R39.2 sprint 완화 변형(미확정) → 원본 4종 검증 후 판단, 현재 보류.
> ⚠️ 🟢/🔵 일봉/분봉 specialist의 임계값은 V2 그대로 쓰지 말 것 — V3 universe(시총≥1000억) 적용 후 reject_tracker forward verdict로 **재calibration**(A-2-8, 매직넘버 금지·원칙 G).

---

## Phase 0 — 공통 계약·유틸·환경 ✅ 완료

**완료 기준:** 85 tests pass, ruff clean, Python 3.11 venv 구성

### 완료된 작업
- ✅ common/contracts/candidate_schema.py (candidate.v1, 금지 필드 차단)
- ✅ common/utils/atomic_json.py
- ✅ common/utils/env_loader.py (DiscordEnvGuard, TraderEnvGuard)
- ✅ common/utils/logging.py
- ✅ common/utils/time_utils.py
- ✅ env/*.example 4종
- ✅ tests/conftest.py (tmp_path 격리 fixture)
- ✅ pyproject.toml (ruff + mypy + pytest-cov + pytest-asyncio)
- ✅ Makefile (make test / lint / fmt / check)
- ✅ .venv Python 3.11.15
- ✅ CLAUDE.md 포인터 파일화 (86줄)
- ✅ .claude/rules/ 4개 분리

### 미결 / 다음 Phase 이관
- ⚠️ common/contracts/engine_result_schema.py — Phase 1 스캐너 엔진 결과 계약 필요 시 추가
- ✅ common/contracts/entry_decision_schema.py — entry_decision.v1 계약 (EntryAction 7종 + 액션별 필드 불변식 __post_init__ 강제, run_id provenance). Phase 3 (2026-05-29)

---

## Phase 1 — v3_discord 스캐너 MVP ⚠️ 부품만 완료, 작동 파이프라인 미완

> **정정(2026-05-31, 원칙 A doc-vs-code):** 아래 체크박스(부품 모듈)는 다 됐으나 **실제 작동하는 스캐너는 아직 없습니다.** 코드 확인: (1)데이터 소스 0(v3_discord에 시세 fetch 전무·BarData는 주입 모델) (2)펀넬 오케스트레이터 없음(universe→…→writer 체인 호출부 0, write_candidate_file 호출=테스트뿐) (3)`/scan`은 **이미 있는 candidate 파일 읽어 표시만**(생산 아님→지금 치면 "No scan file") (4)specialist=Phase1 stub. → **"작동 스캐너" 잔여는 아래 "Phase 1-B" 참조. 설계 SSOT=memory `project-v3-discord-scanner-design`.**

**목표:** candidate.v1 JSON을 shared/candidates/ 에 atomic write하는 end-to-end 파이프라인

**완료 기준:**
- v3_discord가 부팅되면 boot guard 통과
- 스캐너가 mock universe로 candidate JSON을 생성
- shared/candidates/에 파일이 정상 저장됨
- Discord에 top 후보 embed 출력

### 할일

#### 부팅·진입점
- [x] `v3_discord/main.py` — --env-file 인수 파싱, DiscordEnvGuard.check(), Discord bot 시작
- [x] boot guard: KIS 키 감지 → sys.exit(1), 에러 메시지 명시
- [x] v3_trader 모듈 import 차단 검증 (import guard)

#### 스캐너 Funnel
- [x] `v3_discord/scanner/universe_filter.py` — 시가총액·거래량 기준 universe 필터
- [x] `v3_discord/scanner/data_quality_gate.py` — STALE/CORRUPT 감지, DataQuality 객체 반환
- [x] `v3_discord/scanner/cheap_scout_runner.py` — ATR·RVOL·레벨 근접 경량 스캔
- [x] `v3_discord/scanner/candidate_type_classifier.py` — INTRADAY_MOMENTUM / SWING_BREAKOUT 등 분류
- [x] `v3_discord/scanner/engine_router.py` — candidate_type → specialist 엔진 라우팅
- [x] `v3_discord/scanner/specialist_runner.py` — ORB·VWAP·breakout 전문 엔진 (stub 허용)
- [x] `v3_discord/scanner/family_score_aggregator.py` — family별 대표 점수 통합 (전체 평균 금지)
- [x] `v3_discord/scanner/candidate_ranker.py` — context_score 기준 정렬
- [x] `v3_discord/scanner/candidate_writer.py` — atomic write to shared/candidates/

#### Discord 출력
- [x] `v3_discord/formatters/discord_scan_formatter.py` — top N 후보 embed
- [x] `v3_discord/bot/commands/scan.py` — /scan 커맨드

#### 테스트
- [x] tests/unit/test_data_quality_gate.py
- [x] tests/unit/test_candidate_writer.py (atomic write, schema 검증 통과)
- [x] tests/unit/test_candidate_type_classifier.py
- [x] tests/unit/test_family_score_aggregator.py (전체 평균 금지 검증)

### 서브 에이전트
- **Quant Researcher** — scout 엔진 알고리즘 설계 전 spawn (RVOL threshold, ATR 기준, family score 가중치)
- **Code Mapper** — V2 scanner 참조 시 (engine/kr_universe_daily.py 등)

### 고려사항·주의
- ⚠️ LLM/뉴스 엔진은 scout_score 충분한 상위 후보에만 적용 (전체 종목 금지)
- ⚠️ specialist 엔진은 Phase 1에서 stub 허용, Phase 2~3에서 실구현

---

## Phase 1-B — 작동하는 스캐너 (다음 세션 착수, 2026-05-31 토론 확정)

> **설계 SSOT = memory `project-v3-discord-scanner-design`** (전체 근거·결정·probe). 아래는 요약+우선순위.

> **✅ P0 측정 코어 커밋 완료(`dff7e6b`, 2026-05-31, 1042 passed, ruff clean):** `v3_discord/scanner/reject_tracker/`(models·recorder·forward·verdict·baseline·report, 44 tests). **순수 코어만**(데이터소스·영속·펀넬배선 전, 의도적 분리). **probe 이후 순서(대표님 PM 결정)**: 월요일 probe→minute adapter(Commit #2)→persistent writer(Commit #3)→env/feed(Commit #4). **probe 전 minute adapter/writer/env-feed 착수 금지**(추정 어댑터=V2 필드명 사고 / degraded schema 영속 금지 / 측정·인프라 관심사 분리). **P4 미결**: 펀넬 short-circuit vs evaluate-all(스키마는 NOT_EVALUATED로 양쪽 지원, recorder는 short-circuit만 구현).

**확정 결정:**
- **책임 경계 = A**: 스캐너 = 고recall 후보 생성기(객관적 거래불가 제거 + 아키타입 분류 + key level + ARMED/WATCH 티어링까지). **정밀 진입 판단(체결강도·호가·뉴스지속·VWAP/돌파유지·risk/fee/slippage)은 trader activation/entry.**
- **데이터 소스 = 남는 실계좌 KIS 앱키** (연결 실계좌 **0원** · **계좌번호 미주입**=구조적 주문불가; 모의 엔드포인트도 실시세 확인됨; Phase 6엔 실키 2개째 발급으로 trader 분리). 차선=keyless FDR/pykrx.
- **점수**: V2 calculate_score 줄단위 포팅 금지·재설계 / 단일 글로벌 100점·하드 threshold 폐기 / scoring_model 매직넘버(curve-fit) 불신 / **hard filter(거래정지·stale·스프레드·거래대금·가격밴드·관리종목 = 거래불가만) ↔ soft score(RSI·ADX·모멘텀·RVOL·눌림 = 태그/랭킹만) 칼분리** / **아키타입별 top-N quota**(breakout/pullback/vwap_reclaim/event_gap/swing_base/smallcap_momentum) / **WATCH 넓게·ARMED 좁게** / candidate_ranker 상대 top_n 유지(절대 floor 폐기, env `SCOUT_MIN_SCORE` 제거).
- **ARMED/WATCH = trader 폴링 cadence도 구동**: trader는 이미 현재가 5초 폴링(분봉 아님, interval_sec=5.0). ARMED 수초/WATCH 30~60초, 활성화시 승격. rate-limit 안에서 focus.

**우선순위:**
- **P0**: reject_tracker 재구현(over-filter 측정) — 순수 모듈+주입형 가격 provider seam. **측정 좌표계(2026-05-31 정정, 이전 "일봉 OHLC 100% verdict" 표현 폐기):**
  - 명칭 = **MISSED_OPPORTUNITY** / GOOD_REJECT / NEUTRAL / UNKNOWN (BAD_REJECT 폐기).
  - **시간버킷(+5m/+15m/+30m/+60m max_upside·max_drawdown)은 `reject_time` 이후 분봉으로만** 계산(look-ahead 오염 차단: 일봉 High는 reject 이전 가격동작을 포함). 일봉 OHLC는 **EOD 보조 verdict로만**(`eod_max_upside`/`eod_max_drawdown`).
  - **reject_reason 단일값 금지** → `passed_gates`/`blocked_gate`/`gate_chain_bits`/`hard_filter_bits`/`soft_score_snapshot` 기록(어떤 게이트에서 죽었고 downstream에서도 죽었을지를 분리 — 사유별 회수가능량 산출 전제).
  - **universe_baseline 필수**: rejected MISSED율을 그날 universe 기회 기저율·accepted HIT율과 비교해야 해석 가능(분모 없는 14%는 무의미).
  - verdict 임계값은 **config(매직넘버 금지)**, reference price = `reject_time` 시점가, window metric = 윈도우 내 max(점-수익률 아님, whipsaw 정직).
  - `verdict_source` = minute / eod / **degraded**(분봉 probe 실패 시 EOD-only, 시간버킷 비활성·UNKNOWN).
  - **순수 코어(스키마·gate recorder·future-return calc·baseline sampler·verdict·report)는 주입형 bar로 휴장에도 완성/테스트 가능. 라이브 KIS 분봉 어댑터+probe만 다음 거래일로 분리**(필드명/depth/rate-limit 라이브 실측, 원칙 A).
  - **체결가능성(스프레드·호가잔량·VWAP·fill probability)은 P1로 명시 연기** — P0는 좌표계만.
  - + `DiscordEnvGuard` 완화(app_key/secret 허용·`KIS_ACCOUNT_NO`/`ENABLE_TRADING` hard-block) + `KisReadOnlyConfig`(계좌없는 read-only, prod URL 허용·트레이딩 불가) + discord KIS read-only feed 배선(`KisReadOnlyClient`/`KisDataFeed` 재사용).
- **P1**: hard_filter ↔ soft_score 분리.
- **P2**: 아키타입별 top-N quota.
- **P3**: ARMED/WATCH 티어 출력 (+ trader 폴링 cadence 티어 적용).
- **P4**: trader activation 연동(생산→소비 end-to-end) + 펀넬 오케스트레이터(universe→…→writer) 배선 + 생산 트리거(스케줄/명령). **✅ 펀넬 오케스트레이터+트리거+keyless 신호 배선 완료(2026-05-31 트랙1, 1184 passed)**: ① reject_tracker **short-circuit** 배선(`scan_orchestrator.run_scan` now_iso/reject_sink opt-in seam, `_collect_reject_records` 4게이트 chain[UNIVERSE_FILTER/DATA_QUALITY/SCOUT_SCORE/RANK_QUOTA; LIQUIDITY·SPREAD 미분리=NOT_EVALUATED 날조금지] + UniverseBaseline·RejectRecord/to_dict 영속). **reject 모드=서브에이전트(opus) 합의 short-circuit**: over-filter 1차 진단(MISSED 총량/게이트병목/hard-soft 분포)은 short-circuit으로 완전 측정, `recoverable` 상한편향은 거짓음성 무발생 안전방향. **스키마는 이미 evaluate-all 준비**(RejectRecord가 BLOCK후 하류 PASS 허용·`downstream_evaluated`)→recorder 플래그만으로 0-스키마 E2 확장(forward 측정이 특정 soft 게이트 병목 지목 시). § 6.2의 "evaluate-all 필수" 전제는 갱신. ② `scan_runner.py` CLI 트리거(`python -m v3_discord.scan_runner`, DiscordEnvGuard→build_live_provider[월요일 fail-loud]→run_scan_once+reject jsonl). ③ `signal_enrichment.py` 수급/공매도 soft태그(engine_votes·family_scores 비움=랭킹무영향=V3⑤ 측정후 가중). **잔여(월요일 KIS probe 게이트)**: 라이브 provider 3종(BarProvider+supply+short, read-only KIS 스택 common 승격)→launchd 활성. trader activation 연동=별도.
- **P-forward(창의안 채택, 2026-05-31)**: forward verdict 계산 = **EOD 일봉 광역 1차(keyless pykrx OHLCV, rate-limit 자유)로 전체 reject의 MISSED 후보 추림 → 분봉 정밀 2차(MISSED 후보 소수만, `decisive_upside`)**. universe 규모 분봉 fetch 부담을 의심종목으로 한정. `verdict.py`가 이미 minute>eod>UNKNOWN 폴백 구조라 자연 통합. → reject 효용 측정 후 수급/공매도 family 가중 calibration의 입력.

**장중 probe 필수(휴장이라 다음 거래일, 원칙 A):**
1. discord 실키로 **미보유 임의 종목 inquire-price** + **rate-limit**(300종목/주기 스윕 가능?).
2. KIS `inquire-time-itemchartprice` 분봉: 호출당 봉수·당일 소급·1분 지원·rate-limit → 분봉 enrichment 설계 가름.

**테스트(대표님 지정):** ①soft 부족으로 hard reject 안 됨 ②아키타입 quota 상호 비간섭 ③WATCH→activation 충족시 승격 ④rejected forward return(reject_time 이후 분봉 window max) 기록 ⑤MISSED_OPPORTUNITY율 리포트(rejected MISSED율 vs universe baseline vs accepted HIT율, blocked_gate별 분해) 표시. **+ look-ahead 가드(reject_time 이전 봉 미사용)·degraded mode(분봉 부재시 EOD-only·시간버킷 UNKNOWN)·gate_chain 분리(score_low-only vs liquidity에서도 죽음) 테스트.**

**보안 주의:** 실 prod 앱키가 discord에 → env 0600 + 키 절대 로깅 금지. security.md/architecture.md "discord KIS 키 금지" 문구 완화 근거와 함께 갱신.

### 고려사항·주의 (Phase 1-B)
- ⚠️ specialist 엔진 stub → 아키타입별 실구현은 P2 quota와 함께(매직넘버 금지, 소수 핵심신호 재설계).
- ⚠️ 미테스트 모듈(universe_filter/cheap_scout_runner/engine_router/specialist_runner/candidate_ranker) 테스트 추가.
- 🎯 서브에이전트: Quant Researcher(아키타입 신호 재설계·quota N 결정) / Code Mapper(V2 engine/scanner·scoring_model·reject_tracker 참조).
- ⚠️ Discord embed는 모바일 잘림 확인 필요 (field 1024자 제한)
- ⚠️ pykrx KR universe 조회는 KST 08:50 이후에만 정상 동작

---

## Phase 2 — v3_trader Candidate Loader ⏳

**목표:** shared/candidates/ 파일을 읽고 schema 검증 후 watchlist 구성. 실주문 없음.

**완료 기준:**
- v3_trader가 부팅되면 TraderEnvGuard 통과
- candidate 파일 로드 → schema 검증 → invalid 제외
- 유효 후보 Telegram 알림
- 주문 코드 없음

### 할일

#### 부팅·진입점
- [x] `v3_trader/main.py` — --env-file, TraderEnvGuard.check(), run_once(load_report→import_log→Telegram). market 필터=seam ①, today=시장-로컬 날짜. 부팅 스모크 통과. ⚠️ 실매매 루프는 feed(seam ③) 부재로 미배선 — Phase 5 KIS 이후
  - 🐛수정: today를 UTC 대신 시장-로컬(KR=KST)로 산출 — UTC 사용 시 KST premarket(00:00~09:00=UTC 전일 15:00~24:00) 동일자 후보 파일이 stale_trading_date로 전량 오거부. time_utils.market_trading_date 추가. **다중 tz 시장 동시 운영 시 단일 today 부정확 → US 채택(Phase 7) 전 per-file 시장-tz 날짜 비교로 재설계 필요**
- [x] `v3_trader/candidate_loader/loader.py` — load_report() shared/candidates/ 단일 스캔, C1~C10 분기. (polling 루프는 main.py 책임으로 분리)
- [x] schema 검증 — 별도 validator.py 불필요: parse_candidate_file(공통 계약)에 위임, loader는 그 위 비즈니스 게이트만 (날짜/만료/data_quality/빈목록). 중복 로직 금지(원칙 D)
- [x] invalid candidate 제외 로직 — STALE/CORRUPT → REJECT, sample_/타시장 → SKIP, RejectReason+detail로 surface
- seam ① (market 라우팅) = load_report(markets=...) 필터. CandidateFile.market 이미 존재(파일레벨). 추가 스키마 수술 불필요.

#### Telegram
- [x] `v3_trader/telegram/alerts.py` — TelegramNotifier + format_load_report (수용/제외/스킵 + 제외 이유). 자격증명 graceful disable, 전송실패 비전파, 토큰 누출 차단(httpx 로거 음소거). 16 tests (MockTransport). ⚠️ Phase 5 KIS broker도 동일 httpx 토큰누출 주의 → memory feedback-http-client-secret-leak

#### 로그
- [x] shared/logs/candidate_import_log.jsonl (append_jsonl) — run_once가 매 패스 compact·secret-free 레코드 append (수용 요약/거부 이유/스킵)

#### 테스트
- [x] tests/unit/test_candidate_loader.py (18 — C1~C10 전분기 + missing/empty dir + 혼합 디렉터리 분할 + 직렬화, tmp_path only)
- [x] tests/unit/test_telegram_alerts.py (16), tests/unit/test_trader_main.py (14), tests/unit/test_time_utils.py (4)
  - valid file → 정상 로드
  - expired file → 제외
  - STALE/CORRUPT → 제외
  - schema_version 불일치 → 제외
  - missing file → 빈 watchlist

### 서브 에이전트
- **Code Mapper** — V2_1 app/candidates/importer.py 참조 필요 시

### 고려사항·주의
- ⚠️ CANDIDATE_MAX_AGE_SEC 초과 파일은 로드 시 경고만, 실주문은 Phase 3부터라 큰 위험 없음
- ⚠️ 파일 polling 주기: 30초 권장 (너무 짧으면 디스크 I/O 낭비)
- ⚠️ v3_discord와 v3_trader가 동시에 파일을 읽는 경우 — atomic write이므로 partial read 없음

---

## Phase 3 — Paper Loop ⏳

**목표:** CandidateLoader → ActivationEngine → EntryDecider → RiskEngine → PaperBroker → PositionManager 전체 파이프라인. 실주문 없음.

**완료 기준:**
- paper 환경에서 full loop 돌아감
- entry_decision_log.jsonl, position_action_log.jsonl, paper_order_log.jsonl 기록
- missed_winner_log.jsonl 기록
- ENABLE_TRADING=false 강제

### 할일

#### Adaptive 인프라 (cross-cutting)
- [x] `v3_trader/adaptive/dynamic_threshold.py` — 제네릭 rolling-percentile 트래커 (메트릭별 파라미터, floor/ceiling clamp, direction-aware meets()). Q2 결정: 알고리즘 공통화 O, 파라미터 통일 X
- [x] `v3_trader/risk/risk_score_tracker.py` — DynamicThresholdTracker(direction=BELOW)에 위임하도록 리팩터링

#### ActivationEngine
- [x] `v3_trader/activation/rvol_band.py` — RVOL 멀티밴드 분류기 (CONFIRMED p65↑ / SOFT_ZONE p45~p65 / WEAK p45↓) + candidate_type 정규화 계수 (Q1/Q3)
- [x] `v3_trader/activation/activation_engine.py`
  - [x] rvol_confirm은 RvolBandClassifier 결과 사용: CONFIRMED=충족 / SOFT_ZONE=추가 조건 1개 필요 / WEAK=불충족
  - [x] CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED 전환
  - [x] activation_required 조건 미충족 시 ACTIVATION_PENDING 유지
- [x] `v3_trader/activation/conditions.py` — 8개 비-RVOL 조건 (spread_ok/vwap_control/sector_alignment/market_regime_ok/level_respect/orb_hold/pre_range_hold/catalyst_confirm) + ActivationParams(V2 임계값, tier 테이블). NA(신호 부재/비유한) vs FAIL 구분. ctx에 tier:str 필드 추가. build_default_conditions() 헬퍼
  - ⚠️ ActivationParams의 env-binding(임계값 override)은 라이브 루프 배선 시 = Phase 5 (현재 reader 없는 env 키 추가 = dead config 회피, dataclass가 override 표면)
  - ⚠️ market_regime_ok 기본값은 KR(VKOSPI 30/35); US 채택 시 VIX 28/35로 별도 인스턴스 생성
  - **Quant Researcher 검토 (2026-05-29, REVIEW-ONLY):** MAJOR 1건 즉시 반영 — level_respect 분기를 signal 키 존재가 아니라 candidate_type(breakout types=SWING_BREAKOUT/GAP_FOLLOW는 resistance 우선)으로 선택. support-우선이 미돌파 breakout을 통과시키던 결함 제거
  - paper-verification defer (MINOR): (a) market_regime fear [30,35) dead-band — normal_max `<` vs `<=` 여부 paper 후 확정 (b) catalyst_confirm 세션 윈도우(23400s)가 EVENT_DRIVEN corroborator로 약함 → 진입 노이즈 보고 시 축소 검토

#### EntryDecider
- [x] `v3_trader/entry/entry_decider.py` — (ActivationResult + TriggerIntent + RiskResult + SizingResult) → EntryDecision 순수 매퍼. 우선순위: hard_block→BLOCK / 미활성→REJECT / WATCH·QUEUE→비진입 라이브상태 / 미사이징→REJECT / stop≥entry→REJECT / PULLBACK_LIMIT→ENTER_LIMIT_PULLBACK / IMMEDIATE→ENTER_NOW|ENTER_SMALL(risk_score vs 동적임계값). small_size_fraction 0.5 reasoned default. **Risk Reviewer APPLY-WITH-CHANGES 반영**: rr_checked=False면 강제 다운사이즈(RiskResult 계약), stop<entry 일관성 가드(크래시→no-trade)
- [x] `v3_trader/feed/models.py` — PriceSnapshot + DataFeedProtocol(seam③). Phase 5 KIS/Polygon 어댑터가 구현. feed 부재로 Phase 3은 protocol 정의 + 합성테스트만
- [x] `v3_trader/watch/watcher.py` — intraday/swing 통합 Watcher(archetype 3종 BREAKOUT/RECLAIM/PULLBACK). (candidate primary playbook + key_levels + snapshot)→TriggerIntent 순수 매퍼. V2 ±3%밴드/0.5%버퍼 근거. 26 tests
  - **Quant 검토(2026-05-29, REVIEW-ONLY → MAJOR 2건 즉시 반영):** (1) INTRADAY_MOMENTUM_CHASE의 resistance fallback 제거 — 미돌파 벽에서 진입하는 junk path였음. prior_high 없으면 WATCH. (2) INTRADAY_VWAP_RECLAIM을 plain BREAKOUT 3%밴드에서 분리 → RECLAIM 전용 tighter cap. vwap +3%는 reclaim이 아니라 chase
  - ⚠️ defer-to-paper: pullback band 1%(V2 근거 없음), reclaim cap 1.5%(V2 근거 없음) → paper 검증 후 확정
  - ⚠️ Phase 5: WatcherParams env-binding(reader 없는 env 키 = dead config 회피, ActivationParams와 동일 정책), limit_price KR 호가단위 반올림(미반올림 limit은 KIS 거부)
- [x] `v3_trader/watch/watch_queue.py` — WatchQueue. QUEUE_PULLBACK은 차단 아님, 살아있는 큐. QUEUE/PULLBACK_LIMIT upsert, IMMEDIATE→PROMOTED(제거), WATCH→DROPPED(제거). limit_price None이면 raise(EntryDecider 계약 일치). 8 tests

#### RiskEngine
- [x] `v3_trader/risk/models.py` — HardBlockCode(10종) / SoftPenaltyCode(7종) / PortfolioState / RiskContext / RiskResult(rr_checked 필드 포함)
- [x] `v3_trader/risk/risk_engine.py`
  - hard block 목록: kill_switch / data_stale_corrupt / invalid_proposal / missing_stop_loss / duplicate_position / daily_loss_limit / spread_too_wide / liquidity_too_low / rr_below_absolute_min / liquidation_buffer_bad
  - soft penalty 목록: data_warn / RSI 과열 / MTF 부족 / volume 미달 / sector 약함 / regime 약함 / 기타 risk_flag
  - hard block 최소화 원칙 준수, Risk/Safety Reviewer 검토 완료
- [x] `v3_trader/risk/kill_switch.py` — 파일 기반 persistent gate, fail-safe active on corrupt state
- [x] `v3_trader/risk/risk_score_tracker.py` — JSONL append + percentile 기반 동적 임계값 (ENTER_NOW vs ENTER_SMALL 분기. 변동성 확대 장에서 임계값 자동 상향)

#### PaperBroker
- [x] `v3_trader/execution/paper_broker.py`
  - [x] slippage 시뮬레이션 (PAPER_SLIPPAGE_BPS, MARKET adverse / LIMIT 무슬리피지)
  - [x] KR 비용 모델: 수수료율(양방향, %) + 증권거래세(매도 only, %) — env USD 아티팩트 정정
  - [x] fill_entry(EntryDecision→BUY) / fill_exit(SELL) / PaperFill provenance(run_id)
  - [ ] 체결 즉시 PositionManager에 통보 (PositionManager 구현 시 배선)
  - [ ] 호가단위(tick) 반올림 — 아이디어 큐 참조 (band별 가변, 추정 금지로 deferred)

#### PositionManager
- [x] `v3_trader/position/models.py` — Position/ManageContext/ManageResult/ManageParams + 상태/액션 enum, finite 가드, raise-only 검증
- [x] `v3_trader/position/position_manager.py`
  - 상태: INITIAL_RISK → TP1_LOCKED → RUNNER → EXITED (ENTERED는 INITIAL_RISK로 통합)
  - DANGER 비영속 결정: 데이터 신뢰성은 per-tick 속성 → 비신뢰 tick은 HOLD+상태유지(다음 good tick 자동 재개). 영속 시 흡수 트랩(이익실현 영구 정지) — Risk Reviewer MAJOR
  - 구현 액션: HOLD / PARTIAL_EXIT / FULL_EXIT / TIGHTEN_SL(BE) / TRAIL
  - ADD_PARTIAL(불타기) / EXTEND / DOWNGRADE: advisor-gated, 본 슬라이스 제외(별도 단계)
- [x] `v3_trader/position/stop_manager.py` — raise_only 단일 위치(낮추기 절대 금지) / breakeven_stop / trail_stop
- [x] `v3_trader/position/take_profit_manager.py` — tp_target(+kR) / scale_out_qty(floor·cap, sub-1 금지). TP1(+1R 40%) / TP2(+2R 50% of remainder) / Runner trail(1R)
- [ ] `v3_trader/position/scale_manager.py` — 불타기 조건 엄격 체크 (advisor-gated, 수익 중 only — 별도 슬라이스)

> **Risk/Safety Reviewer 합의 (2026-05-29, APPLY WITH CHANGES — 둘 다 반영 완료):**
> - MAJOR-1: DANGER 흡수 트랩 → per-tick HOLD(상태유지)로 변경, DANGER 비영속화
> - MAJOR-2: Position finite 가드(__post_init__) + manage() 비유한 가격 = 비신뢰 처리
> - 검증된 안전 핵심(raise-only / 보호SL 우선 / 수량 회계)은 결함 없음 확인
> - MINOR-1(갭 통과 시 current_stop 체결가) → Phase 5 KIS 브로커 배선 시 재검토
> - NIT-1(ManageParams fraction/R 범위검증) → env 노출 시 __post_init__ 범위체크

#### 로그
- [x] `v3_trader/audit/event_logs.py` — EventLogWriter(log_dir 바인딩) + 4종 JSONL writer. entry_decision/position_action/paper_order는 기존 artifact의 to_dict 패스스루(이벤트 스트림 — dedup 안 함, 모든 레코드가 distinct audit fact). append_jsonl 사용(부모 디렉터리 자동 생성). 18 tests(tmp_path only, shared/ 미접촉)
  - shared/logs/entry_decision_log.jsonl ← EntryDecision.to_dict (run_id provenance)
  - shared/logs/position_action_log.jsonl ← ManageResult.to_dict
  - shared/logs/paper_order_log.jsonl ← PaperFill.to_dict (KR 비용 포함)
  - shared/logs/missed_winner_log.jsonl ← MissedWinner(missed_winner.v1) — Phase 4 over-blocking 피드백 루프용
  - **Quant 검토(2026-05-29, REVIEW-ONLY → MAJOR 3건 즉시 반영):** (1) candidate_type/horizon 필드 추가 — Phase 4 forward-return 윈도우가 intraday/swing 구분 없이는 무의미. EntryDecision에 없어 from_entry_decision이 명시 인자로 요구. (2) EXPIRED_WATCHING/QUEUED의 reference_price = 의도한 trigger level(WATCHING=resistance/orb_high, QUEUED=limit_price), entry_price 아님 — 진입 예정가 기준이라야 foregone alpha 측정 가능. (3) missed_winner writer 측 first-wins dedup(symbol,date,reason) — ARMED 종목이 매 tick REJECT되면 로그 폭주. append-only는 upsert 불가라 first-wins(기회 최초 출현가) 채택
  - ⚠️ defer Phase 4: forward-return 윈도우 길이 / "winner" %무브 임계값 / 가격이력 join / soft_penalty_codes 진단 필드. ⚠️ Phase 5: EXPIRED 미스 산출은 watch 루프 배선 시

#### 테스트
- [x] tests/unit/test_risk_engine.py (hard block 10종 / soft penalty 7종 / KillSwitch 7종 = 48 tests)
- [x] tests/unit/test_entry_decider.py (18 — 우선순위/full vs reduced size/limit·queue/sizing gate/rr_unchecked 다운사이즈/stop≥entry 가드)
- [x] tests/unit/test_entry_decision_schema.py (18 — 액션별 필드 불변식)
- [x] tests/unit/test_position_manager.py (23 — raise-only/보호SL 우선/TP1·TP2 부분청산/runner trail/비신뢰tick 상태유지·재개/finite 가드/scale_out floor·cap)
- [x] tests/unit/test_paper_broker.py (15 — market/limit buy·sell, 수수료/거래세, 슬리피지 방향·bps, nan/inf/≤0 가드, to_dict provenance)
- [x] tests/unit/test_watcher.py (26) + test_watch_queue.py (8) — archetype 분기표, MAJOR 회귀(MOMENTUM_CHASE fallback 없음), 안전실패(WATCH), 큐 전이 5종
- [x] tests/unit/test_event_logs.py (18) — 4종 writer 영속, missed_winner first-wins dedup, MissedWinner 계약 불변식/from_entry_decision, tmp_path only

### 서브 에이전트
- **Risk/Safety Reviewer** — risk_engine.py + kill_switch.py 완성 후 필수 spawn
- **Risk/Safety Reviewer** — PositionManager SL/TP 로직 완성 후 필수 spawn
- **QA Tester** — EntryDecider + PositionManager 전체 상태 전환 독립 테스트

#### activation 조건 임계값 (Quant Researcher 검토 2026-05-29, V2 근거)
> 8개 조건 구현 시 사용할 기본값. [V2검증]은 V2 파일:라인 인용 있음, [기본값]은 V2 근거 없는 추정 → env override + paper 검증 후 확정.
- `spread_ok`: 30bps(0.30%) reject / 50bps toxic [V2검증 microstructure.py:169, orderbook_signal.py:50]. ⚠️ KR_SMALL 모델 스프레드 50bp라 단일 30bp는 소형주 전멸 → **시총 tier별 적용 필수**
- `market_regime_ok`: price>20MA AND VKOSPI<30 (KR) / VIX<28 (US), panic VIX>=35 reject [V2검증 market_regime.py:428,34,60,47]
- `sector_alignment`: sector_score>=7 (0~10 스케일), <=2 약함 [V2검증 style_signals.py:1007,1102]
- `level_respect`: support 1.0% / resistance 0.3% / breakout buffer 0.1% [V2검증 trigger_engine.py:80,84]
- `vwap_control`: price>VWAP, 과확장 cap tier별 large30/mid25/small22% [V2검증 scoring_model.py:221-224]
- `orb_hold`: opening range 09:00~09:30 KST, rvol>2.0 baseline [V2검증 risk_governor.py:633, orb_scanner.py:192]. ⚠️ 재진입 tolerance band는 [기본값] — V2는 strict price>or_high, defer
- `pre_range_hold`: PMH 0.3% hold [기본값 — V2 상수 없음, defer], drift cap DAY 3% [V2_1검증 drift_policy.py:15]
- `catalyst_confirm`: KR 실시간 뉴스 5분 [V2검증 kr_news_alpha.py:34], earnings D-3 [V2검증 scanner.py:2157]. ⚠️ 5분은 HFT급 → activation 게이트는 당일세션 단위로 완화, 300s는 "fresh boost" tier로만

### 고려사항·주의
- ⚠️ QUEUE_PULLBACK은 차단이 아님 — 살아있는 watch queue로 구현
- ⚠️ 손실 단타 → 스윙 전환 차단: style==INTRADAY + not tp1_done이면 EXTEND 불가
- ⚠️ 불타기 조건: r_now >= 1.0 AND tp1_done == True AND add_count < max_add_count
- ⚠️ SL은 롱 기준 올리기만 가능 — stop_manager에서 단방향 강제
- ⚠️ 일손실 한도 근접 알림 → Telegram critical alert
- ✅ **Phase 3 마감 감사 (2026-05-29):** 472 passed/ruff clean. code-smell 스캔 클린(빈 except 클래스의 idiomatic pass만). 빈 `v3_trader/advisor/` phantom 패키지 제거(0바이트 __init__.py, import 0건 — Phase 5 OllamaAdvisor 구현 시 재생성). 라이브 루프 배선 위험 3건(W1 fill_price 재사이징 / W2 풀백 stop<fill / W3 signals 어셈블러)을 Phase 5 "라이브 루프 배선" 섹션에 명문화.

---

## Phase 4 — Read-only Dashboard ✅ 완료 (2026-05-29)

**목표:** 시스템 상태·watchlist·포지션·주문·리스크 알림을 보여주는 FastAPI 대시보드. 매수/매도 버튼 없음.

**완료 기준:**
- [x] `python -m dashboard.app` 으로 실행 (main(), .env 부재에도 기본값 부팅)
- [x] 7개 섹션 정상 표시
- [x] 매수/매도 버튼 없음 (write route 0개 → POST 405, 구조적 read-only)
- [x] shared/state/ JSON에서 데이터 읽음 (Contract-first: 미가동 시 offline 렌더)

### 할일

#### API (설계 변경: 6 route 모듈 → 단일 app.py)
- [x] `dashboard/app.py` — FastAPI app, uvicorn 실행, 7 GET routes
- [x] GET /api/status / watchlist / positions / orders / alerts / events
- **설계 변경 근거(원칙 D, over-abstraction 회피):** 각 핸들러가 reader 호출 1줄 + JSONResponse 뿐인 순수 소비자라 6개 파일 분리는 과한 추상화. 전 route를 app.py에 둠. CSS 인라인 → dashboard/static/·StaticFiles/aiofiles 의존 제거

#### 7개 섹션 필드 (Bootstrap 명세)
- System Status Bar: kill_switch / data_quality / broker_connection / daily_pnl
- Watchlist Table: symbol / state / score / decision / missing_confirmations / hard_blocks / sl / tp1 / rr / spread_pct / data_age_sec
- Active Positions: trade_id / symbol / entry_price / current_price / r_now / mfe_r / mae_r / active_sl / tp1_done / position_state / next_action
- Orders: **명세는 order_id/status/filled_qty였으나 OrderStateMachine이 Phase 5라 PaperFill에 부재 → paper_order_log 필드(filled_at_utc/symbol/side/order_type/qty/fill_price/net_cash_krw)로 대체.** Phase 5 OSM 도입 시 order_id/status/filled_qty 추가
- Risk Alerts: KILL_SWITCH_ON / DATA_STALE / BROKER_DISCONNECTED 도출. **DAILY_LOSS_LIMIT_NEAR는 의도적 미도출** — 'near' 판정에 RiskParams 예산 임계값 필요(표시 state에 없음). 대시보드가 임계값을 발명하면 날조 신호 → 루프(Phase 5)가 자체 플래그로 surface
- Recent Event Log: 최근 50건 jsonl, 4 로그 newest-first 병합

#### 프론트엔드
- [x] `dashboard/templates/index.html` — 자동 새로고침 (30초), form·submit·POST 0개
- [x] CSS 인라인 (dashboard/static/ 미생성 — 의존 최소화)

#### 테스트
- [x] tests/unit/test_dashboard_routes.py — 17건 (offline fallback / populated / corrupt resilience / log merge / alert 도출 / read-only POST 405). 전부 tmp_path, shared/ 미접촉

### 서브 에이전트
- **UI/Browser Reviewer** — ✅ 실브라우저 렌더 검증 완료(2026-05-29). uvicorn 가동 + 임시 상태 디렉터리(shared/ 미접촉)로 3가지 JS 경로 모두 실행 확인: (1) populated — status bar/positions(R 2자리·색상)/watchlist/orders/events(4로그 newest-first 병합) 페인트 (2) alerts — kill_switch state에서 critical(red)/warning(amber) 스타일링 (3) offline — 상태파일 삭제 시 "loop NOT running"+빈 placeholder. 6 GET fetch 전부 200, console error/warn 0, POST 0(read-only). TestClient는 JS 미실행이라 별도 브라우저 검증 필요했음

### 발견 (별도 태스크로 분리)
- ⚠️ `common/utils/logging.py` JsonFormatter 버그(pre-existing, 전 프로세스 영향): (1) extra-key 계산이 클래스 __dict__와 diff해 표준 필드(args/pathname/process 등)가 전부 JSON 라인에 누출 (2) json.dumps에 default= 없어 non-serializable arg(httpx URL 등)에 크래시. 대시보드 기능엔 무해(TestClient 전용 경로, uvicorn 본번엔 httpx 클라 없음)하나 cross-cutting 정정 필요 → Phase 5/별도 세션

### 고려사항·주의
- ⚠️ 매수/매도 버튼 절대 금지 — write route 0개로 구조적 강제, 테스트로 POST 405 검증
- ⚠️ shared/state/ 파일 직접 읽기 (DB 불필요)
- ⚠️ CORS 설정 — localhost/127.0.0.1만 허용, GET only
- [x] 대표님 결정: 포트 기본값 9101 (env DASHBOARD_PORT override, 나중 변경 가능)

---

## Phase 5 — OrderStateMachine + KIS Paper Broker ⏳

**목표:** 실 주문 흐름을 시뮬레이션. KIS 모의투자 연결. 실전 주문 없음.

**완료 기준:**
- OrderStateMachine 전체 상태 전환 동작
- PROTECTIVE_ORDER_MISSING 감지 → 신규 주문 차단
- broker/local mismatch → UNKNOWN 전환
- KIS paper broker 연결 (모의투자)

### 세션 분해 (sub-slice 순서, 2026-05-29 확정)
> Phase 5는 단일 세션 범위를 초과 → 의존성·외부성 기준 분해. 한 슬라이스 = 한 세션.
- [x] **5A-1: signals 어셈블러(W3) + position factory(W1/W2)** ✅ 완료(2026-05-29). `v3_trader/loop/signals_assembler.py`(12키 중 7키만 정직 소싱, ma20/fear_index/catalyst_age_sec/sector_score/drift_pct는 라이브 생산자 부재→omit=NA, vwap는 live-only 무fallback) + `v3_trader/loop/position_factory.py`(W1: R=fill_price−stop 재계산, W2: stop≥fill→STOP_AT_OR_ABOVE_FILL reject, R-1: PositionError→CONSTRUCTION_ERROR no-raise). 15 tests. **Risk Reviewer APPLY-AS-IS** (CRITICAL/MAJOR 0).
- [x] **5A-2: 라이브 루프 오케스트레이터 + replay feed(DataFeedProtocol impl) + DashboardState 생산자** ✅ 완료(2026-05-29). `v3_trader/loop/orchestrator.py`(TradingLoop: tick→manage→kill/data gate→entry, go-flat 계약 분기, cost-basis 기반 realized P&L) + `v3_trader/loop/dashboard_producer.py`(순수 매핑) + `v3_trader/feed/replay_feed.py`(ReplayFeed/NullIndicatorFeed). 8 tests(test_trading_loop). **Risk Reviewer: W1/W2/W3·kill·data gate·P&L 부호·cost-basis 전부 정확 확인. MAJOR 1건 APPLY-NOW 반영**(아래), MINOR 2건 defer.
  - ✅ **MAJOR(2026-05-29 Risk Reviewer) 반영: `_go_flat`의 `fill_exit` 무방비 → 브로커 예외 시 tick 크래시 + 매수 재고 silent 유실.** GO-FLAT 계약(미관리 재고 0)을 정면 위반. → `try/except PaperBrokerError`로 감싸 매도 실패 시 (1) 매수 leg 손실만 기록 (2) `CRITICAL GO-FLAT FAILED ... UNMANAGED` alert로 수동 청산 표면화 (3) tick 비크래시. 테스트 `test_go_flat_sell_failure_surfaces_unmanaged_inventory` 추가. (진입 스냅샷이 `has_finite_price()`로 price>0 보장하므로 reviewer 우려한 price≤0 경로는 상류 차단됨 — 일반 브로커 예외 방어가 핵심)
  - ⚠️ **MUST: position factory reject별 go-flat 계약** (Risk Reviewer, 2026-05-29). 체결은 이미 발생했으므로 reject를 "skip"하면 보호stop 없는 미관리 long 재고가 남음. 루프는 reject별 분기 필수:
    - `STOP_AT_OR_ABOVE_FILL`(W2) / `CONSTRUCTION_ERROR` / `NONFINITE_INPUT` → **즉시 go-flat**(`fill_exit(qty=fill.qty, MARKET)`) + position_action 로그 + Telegram alert. 진입 재시도 금지. 테스트로 "W2 reject 시 SELL fill_exit 발행" assert 필수
    - `NOT_A_BUY_FILL` / `MISSING_STOP_LOSS` → 매도 금지(진입 미발생). 배선 버그로 alert만
  - ⚠️ market 체결 슬리피지 예산 초과(bounded): qty는 pre-fill 사이징, 시장가 상승 체결 시 R 확대→risk_amount=qty·R가 예산 초과(체결 후 qty 축소 불가). paper는 허용. **Phase 6 실브로커: slippage-adjusted 가격(entry·(1+slip_bps))으로 pre-size해 예산 내 착지**
  - ⚠️ **MINOR: min-R floor** (Risk Reviewer). 현재 R 하한은 >0뿐 → 체결가가 stop 한 틱 위면 R≈1틱, TP/trail이 노이즈에 발화. 실매매 전 `R < min_r_ticks` 또는 `R/fill_price < min_r_pct` reject/floor 추가 (Phase 6 전)
  - 💡 **창의성(2026-05-29): NA 신호 가시성 게이트.** 5A-1에서 12키 중 5키(ma20/fear_index/catalyst_age_sec/sector_score/drift_pct) 라이브 생산자 부재 확정 → market_regime_ok·catalyst_confirm·sector_alignment 3조건은 피드 생기기 전까지 항상 NA. 위험: 페이퍼 진입 0건 시 "전략 미트리거"로 오판하나 실제는 "미배선 피드 NA 차단"일 수 있음(정직 omit이 만든 사일런트 실패 모드). → 루프가 activation 실패를 **NA(피드부재) vs FAIL(진짜 미달) 분리 집계**해 DashboardState에 surface. 피드 배선 우선순위를 데이터로 결정
- [x] **5B: OrderStateMachine** (13 상태 + lock) ✅ 완료(2026-05-29). `v3_trader/execution/order_state_machine.py`(외부 의존 0, 순수 in-memory + per-symbol lock + optional transition_sink). 14 event·legality 테이블 + reject(불법 브로커 메시지)/raise(배선버그: unknown id·중복·overfill·미인자) 분리. terminal 봉인, FILLED는 cum==order_qty일 때만, overfill fail-closed raise, VWAP 누산, UNKNOWN/FAILED_SAFE_MODE=BLOCKING. 29 tests. **Risk Reviewer: 레거시 테이블·raise/reject·overfill·VWAP·blocking·locking 전부 정확 확인. MAJOR 1건 APPLY-NOW 반영**(아래), MINOR 2건 defer.
  - ✅ **MAJOR-1(2026-05-29 Risk Reviewer) 반영: PENDING_CANCEL/PENDING_REPLACE 중 *부분*체결이 PARTIALLY_FILLED로 떨어지며 in-flight 취소/정정 컨텍스트 silent 유실 → 브로커의 후속 CONFIRM_CANCEL/CANCEL_REJECTED가 불법 이벤트가 되어 조용히 reject = fail-open 구멍**(fail-closed 머신의 전제 위반). → `_next` FILL 분기에서 부분체결(new_cum<order_qty)이고 현 상태가 PENDING_CANCEL/PENDING_REPLACE면 **현 pending 상태 유지**(후속 confirm legal). 전량체결은 그대로 FILLED(취소/정정 moot). 회귀 테스트 3건 추가. 5C reconciler가 prior pending state를 복원할 필요 없이 SM에서 root-cause 차단.
  - ⚠️ **MINOR-defer(5B Risk Reviewer): VWAP float 누산 드리프트.** 다수 부분체결 시 `(avg*cum+price*qty)/(cum+qty)` 증분 재가중이 부동소수 오차 누적(KR 정수 수량·틱 가격에선 무시 가능, 200×1주 테스트도 정확 착지). W1 R-math가 avg_fill_price를 소비하므로 극단 다체결 시 미세 바이어스. 필요 시 integer notional 합/cum으로 계산. 우선순위 낮음
  - ⚠️ **MINOR-defer(5B Risk Reviewer): `log.info(extra=committed.to_dict())`가 알려진 JsonFormatter 버그(별도 태스크)와 결합.** to_dict 키(order_id/symbol/from_state/.../fill_price)는 LogRecord 예약키와 충돌 없음→현재 크래시 없음. JsonFormatter 수정 태스크에서 함께 처리
- **5C: ProtectiveOrderManager + Reconciler** (OSM 의존) — 안전 임계 2모듈이라 5C-1(Reconciler+seam)/5C-2(ProtectiveOrderManager)로 분해(각각 Risk Reviewer 필수).
  - [x] **5C-1: Reconciler + broker-view seam** ✅ 완료(2026-05-29). `v3_trader/execution/broker_order_view.py`(BrokerOrderStatus 7종 + BrokerOrderView, 5D KIS 어댑터가 raw→정규화 생산하는 seam) + `v3_trader/execution/order_reconciler.py`(broker=최종근거·local=캐시. 순수 `classify(local,broker)→ReconcileFinding`[IN_SYNC/CAUGHT_UP/DIVERGED + MismatchCause 13종] + `Reconciler` applier). OSM에 `all_orders()` 읽기 스냅샷 추가. 31 tests. baseline 542→573.
    - **핵심 안전속성:** broker가 합법적으로 앞서면(`record_fill/confirm_cancel/reject/expire`) 캐시 전진(CAUGHT_UP), 모순이면 halt(DIVERGED). 팬텀재고 가드: `Cb>Q`(QTY_OVER_ORDER)·`Cb<Cl`(LOCAL_AHEAD) 절대 un-fill 안 함. 체결가 없으면(`avg_fill_price=None`) 날조 금지→PRICE_UNAVAILABLE diverge. legality mirror(`_FILL/_EXPIRE/_REJECT/_CONFIRM_CANCEL_LEGAL`)는 OSM `_BASE_ALLOWED`와 라인 대조 일치, drift 시 OSM ok=False→fail-closed(mark_unknown).
    - **terminal 모순 처리(V2 실패 지점):** OSM terminal은 MARK_UNKNOWN도 봉인 → local이 terminal인데 broker 모순(TERMINAL_CONTRADICTION)이면 OSM 강제 불가. Reconciler **자체 blocked-set**으로 표면화 → `symbols_blocked()`=OSM BLOCKING ∪ reconciler diverged symbols. 루프는 이 union으로 신규 진입 게이트 필수. cause 분류 13종 전부 reconciliation_log sink + OSM transition detail로 영속(V2 추적불가 사고 대응).
    - **Risk Reviewer: CRITICAL/MAJOR 0.** 팬텀가드·무날조·mirror·terminal-halt·blocked-set 생명주기(다중주문 fail-open 의혹 반증)·locking·reconcile_all 전부 정확 확인. MINOR 2건 defer:
      - ⚠️ **MINOR-1(defer):** OSM transition_sink가 reconciler 락 보유 중 실행(I/O under lock). 데드락 아님(일관된 락 순서), paper/단일 폴러엔 무해. 5D가 동시 폴러/블로킹 sink 도입 시 재검토.
      - ⚠️ **MINOR-2(defer):** UNKNOWN-local + missing-at-broker가 AWAITING_RESOLUTION 대신 MISSING_AT_BROKER로 분류(broker None 분기가 UNKNOWN 체크보다 먼저). 안전(여전히 diverge+block, 재-mark 안 함), audit cause 라벨만 덜 정밀.
  - [x] **5C-2: ProtectiveOrderManager** ✅ 완료(2026-05-29). `v3_trader/execution/protective_order_manager.py` — 보유 롱 재고가 항상 라이브 보호 stop으로 커버되는지 감시. 순수 `classify_protection(intent, orders)→ProtectionFinding` + 상태형 `ProtectiveOrderManager`(blocked-set + finding_sink[전건]/alert_sink[critical만]). 23 tests. baseline 573→596.
    - **핵심 설계:** 보호주문은 루프가 명시 등록한 order_id로만 식별(OSM에 stop/TP 구분 필드·stop_price 없음→generic SELL 추정 금지, 원칙 A). 커버 인정 = SELL이 RESTING(ACKNOWLEDGED/PARTIALLY_FILLED 잔량/REPLACED/PENDING_REPLACE) 상태일 때 `open_qty`만. PENDING_SUBMIT=in-flight(pending), 그 외(PENDING_CANCEL/CREATED/terminal/UNKNOWN)=0. `naked=open−resting−pending`. naked>0→UNPROTECTED(0 커버)/PARTIALLY_PROTECTED→EMERGENCY_EXIT(naked주만)+critical+block. naked≤0이나 resting<open→PROTECTION_PENDING(block O, critical X). resting≥open→PROTECTED.
    - **fail-safe:** 보호 id가 OSM 미등록/타심볼/BUY면 커버 0 + bad_order_ids 표면화, **절대 raise 안 함**(워치독은 루프 크래시 금지). open_qty<0만 raise(배선버그). 매니저는 주문 실행 안 함—remedy만 반환, 루프가 집행(감지/집행 분리).
    - **Risk Reviewer: CRITICAL 0, MAJOR 2(둘 다 defer/문서화), MINOR 2.** 핵심 로직(부분체결 잔량 1:1 회계·terminal 봉인 누출 없음·long-only SELL-only·lock/sink 규율) 정확 확인. 모듈 docstring에 루프 배선 전제 4건 명시.
      - ⚠️ **MAJOR-1(defer, 라이브 전 필수): PENDING_SUBMIT 영구 정체.** 보호 stop이 ack 없이 PENDING_SUBMIT에 영원히 머물면 워치독은 매 tick PROTECTION_PENDING(non-critical)로만 봄→실제 naked. **백스톱: reconciler가 broker 미등록 PENDING_SUBMIT를 MISSING_AT_BROKER→DIVERGED로 halt**(order_reconciler.py:196-208 검증). ∴ 루프가 (a) union 게이트 배선 (b) 매 폴 reconciler 실행하면 근본위험 제거. dwell-bound 에스컬레이션은 defense-in-depth로 5D 재검토.
      - ⚠️ **MAJOR-2(in-module 수정 reject, 계약 문서화): OSM order_qty가 replace 미반영.** in-place qty modify 시 OSM `order_qty` 불변이라 `open_qty` 커버 측정 부정확 가능. **계약: 보호 stop 리사이즈는 cancel+신규 재제출(정확한 order_qty)로만**, in-place modify 금지. 워치독은 이 계약 하에서 정확.
      - ⚠️ **MINOR-1(reject, 계층 정상): open_qty 신뢰.** intent.open_qty는 루프 입력을 그대로 신뢰(음수만 raise). 전제: reconciler가 검증한 동일 post-fill Position에서 소싱.
      - ⚠️ **MINOR-2(defer): flat 심볼의 stale 라이브 stop**은 NO_INVENTORY+detail 노트만(non-blocking). long-only라 naked 위험 아님; 루프 exit 경로가 flatten 시 stop 취소해야.
- [ ] **5D: KIS broker(paper) + 5 모듈** — ⚠️외부 의존: KIS 모의투자 자격증명 + 네트워크. 자격증명 LIVE 검증 완료(2026-05-29, HTTP 200 token, env/trader.paper.env). Code Mapper(V2 adapters/kis_orders/)
  - 🎯 **설계 결정(2026-05-29, 대표님 확정 대기): 단일 라이브 모드 + 오프라인 반사실 분석.** V2 사망 원인 = 모의투자 운영 중 섀도우 모드를 *동시* 추가 → 두 모드가 같은 상태/로그에 동시 기록 → 데이터 오염·코드 꼬임. **∴ 동시 2모드 영구 금지.**
    - **라이브 모드는 단일 = KIS 모의투자 실주문.** PaperBroker는 라이브 섀도우로 *절대* 동시 실행 안 함.
    - **PaperBroker는 오프라인 반사실(counterfactual) 분석기로만 재배치.** 모의투자 실주문이 남긴 ground-truth 테이프(실체결+타임스탬프, per-tick 시장 스냅샷, 결정) 위에서 사후 "이렇게 했으면 어땠을까(what-if)" 재생. 라이브 writer가 아니라 read-only consumer라 오염 불가.
    - **오염 방지 가드 4종:** ①lookahead/fidelity 무날조(반사실은 기록 시점에 실재했던 데이터로만, 미래 누출 금지) ②모델 출력 라벨링(`counterfactual=true`로 실결과와 영구 구분) ③실히스토리 read-only + 별도 파티션 `shared/analysis/counterfactual/`에만 기록 ④branch-point provenance(반사실 분기는 source run_id + 분기 tick 각인).
    - **모드 파티션 + fail-closed boot guard:** run_id에 mode 각인, `shared/state`·`shared/logs`를 mode별 디렉토리로 파티션, 혼합 모드 파티션 감지 시 부팅 거부.
    - **5D 데이터 테이프 기록 요건:** 반사실을 나중에 돌리려면 5D가 실 체결수량+체결가+타임스탬프, per-tick PriceSnapshot, EntryDecision/ManageResult를 충분히 영속해야 함(테이프 부재 시 반사실 불가). **추가(분할진입 반사실용): 결정 시점에 스캐너가 본 지지선/key_levels를 그때 기록**(나중에 끼워맞추면 lookahead 치팅).
    - 🎯 **반사실 응용: 전략 비교(대표님 제안, 채택+정밀화).** 라이브=단일진입(보수적), 반사실에서 "내 분할진입 전략이었다면?"을 재생·비교 → 말싸움을 실데이터로 종결(규칙 G closed-loop). **단 난이도 등급 구분:** ①고충실도=청산변형(실 체결에 손절/TP만 변경, 깨끗한 재생) **먼저** ②저충실도=분할진입(일어나지 않은 추매 체결을 *모델링*해야 함→첫 추매 발동 순간부터 현실과 분기, 시뮬). 저충실도는 **보수적 체결 가정 강제**(지정가는 가격 관통 시만 체결·슬리피지·최악 큐), **방향성으로만 해석**(정밀 수치 신뢰 금지), 낙관 가정 시 인위적 호조=백테스트 함정. 시퀀싱: 청산변형 검증 후 분할진입 가설검정. 데드캣 끝호가는 체결 모델링 자체가 도박이라 반사실서도 배제.
  - **증분 제안:** 5D-1(조회 only, 체결 0건: auth/token + 실 feed + 잔고/주문 조회 + mode 파티션 + boot guard) → 5D-2(게이트된 실주문: submit/cancel/replace + broker-view 정규화, ENABLE_TRADING 게이트, 단일 paper 모드).
  - [x] **5D-1: 읽기 전용 기반** ✅ 완료(2026-05-29). 주문 제출 0건. baseline 596→653(+57). ruff clean. Risk Reviewer(general) 검토 완료.
    - `v3_trader/runtime/run_mode.py` — **오염 방화벽(키스톤)**. RunMode(paper/counterfactual), mode-stamped run_id make/parse(fail-closed), mode별 disjoint 파티션 resolver, `ModePartitionGuard.secure`(.run_mode sentinel 기반 fail-closed: cross-mode/corrupt/missing-field/unmarked-nonempty/path-is-file 전부 raise, unmarked-empty만 adopt) + `assert_run_id_mode`. 순수(stdlib+atomic_json, 무네트워크/무hidden-clock). 29 tests.
    - `v3_trader/execution/kis_config.py` — paper-only fail-closed config + TR_ID 표(KIS_ENV≠paper·non-paper URL 거부, prod TR_ID 미정의=Phase 6). `repr=False`+redacted `__repr__`(MAJOR-1 구조적 차단). 8 tests.
    - `v3_trader/execution/kis_auth.py` — OAuth 토큰 manager(획득/캐시/refresh-margin/cooldown). httpx·httpcore 로거 음소거(비밀누출), 토큰 캐시는 appkey fingerprint 바인딩+0600, force refresh는 cooldown 우회(서버 token-expired 응답 대응, 데드락 방지). 비밀은 어떤 raise/log에도 미포함. 7 tests.
    - `v3_trader/execution/kis_client.py` — read-only REST(rt_cd==0만 성공, EGW00201/00133 rate-limit + EGW00121/00123 token-expiry 백오프 retry[bounded], 잔고 파싱). 주문 제출 경로 0개. 6 tests.
    - `v3_trader/execution/kis_feed.py` — DataFeedProtocol 구현. **필드명 라이브 실측(추정 0):** inquire-price `stck_prpr`/`wghn_avrg_stck_prc`(VWAP)/`stck_hgpr`/`stck_lwpr`/`acml_vol`, orderbook `bidp1`/`askp1`. price 부재/비유한/≤0→snapshot None(transient gap), depth 실패→price 유지 bid/ask None(spread NA, 무날조). 6 tests.
    - **Risk Reviewer 결과: CRITICAL 0, MAJOR 1(fix-now 반영), MINOR 3(defer).** 방화벽 fail-closed 완전성·주문제출 부재·paper-only 게이팅·rt_cd 정확성·무날조 검증.
      - ✅ **MAJOR-1(반영): KisConfig 기본 repr이 app_key/app_secret 노출** → `repr=False`+redacted `__repr__`로 구조적 차단, 회귀 테스트 추가.
      - ⚠️ **MINOR-1(defer): httpx 음소거가 WARNING 임계**(URL엔 비밀 없음·body는 미로깅이라 실질 누출면 낮음). main.py 배선 시 kis_auth import 선행 보장.
      - ✅ **MINOR-2(해결): `_secure_dir` symlink redirect 경화.** 파티션 dir·sentinel이 symlink면 follow 거부(raise) — is_symlink()를 exists()/is_dir() 전에 검사(후자는 follow). 키스톤 방어를 "동시실행 안 함" 불변식 신뢰→구조적 강제로 격상. symlink 테스트 2건 추가. 잔여 TOCTOU(check-then-act window)는 단일-writer-per-mode 불변식 하에 무해(full O_NOFOLLOW 불필요).
      - ⚠️ **MINOR-3(info, 5D-2 검토): 주문 TR_ID 정의됐으나 미사용**(`_request`서 도달 불가). 5D-2가 ENABLE_TRADING+Phase6 게이트 뒤로 배선 확인.
    - ✅ **Principle A 확정(2026-05-29 14:42 KST 장중 실측): 실제 5D-1 모듈(config→auth→client→feed) end-to-end 라이브 스모크.** 4종목(삼성전자/SK하이닉스/카카오/한화오션) 전부 7개 필드(price/bid/ask/vwap/day_high/day_low/volume) 정직 채움, silent None 0건. bid≤price≤ask·hi≥lo·vwap 근접·vol>0 구조 정합. 잔고 0건(리셋 일치), KisApiError 0건. 필드명 갭 종료(probe 1회가 아닌 프로덕션 경로 검증).
  - [x] **5D-2a: 게이트된 주문 클라이언트 + broker-view 파생** ✅ 완료(2026-05-29). 라이브 미배선(unit only). baseline 655→683(+28). ruff clean. Risk Reviewer(general) CRITICAL 0/MAJOR 2(반영)/MINOR 3(defer).
    - `v3_trader/execution/kis_transport.py` — 인증·retry·rt_cd 정규화 요청 코어를 read/order 공유로 추출(read client는 "주문 메서드 없음" 속성 유지). KisApiError·rate-limit/token-expiry 백오프. kis_client는 KisTransport 합성으로 리팩터(동작 보존, 19 read 테스트 그대로 통과).
    - `v3_trader/execution/kis_order_view.py` — **순수** `derive_broker_status`(KIS는 단일 status 필드 없음→주문/체결/잔여 수량+terminal flag로 파생; 완전체결>rejected>cancelled>expired>partial>live, 음수/overfill raise, 무가격날조) + `build_broker_view`→BrokerOrderView(seam 불변식 강제). raw KIS dict 필드추출은 5D-2b 라이브확정.
    - `v3_trader/execution/kis_order_client.py` — submit_buy/sell·cancel·replace. **게이트: 생성+매 호출 env==paper AND enable_trading(OrderGateError), prod 이중차단**(from_settings + 클라이언트). ODNO 부재→fail-closed raise(추적불가 주문 금지). 비밀 미로깅, KisApiError 코드만.
    - ✅ **MAJOR-1(반영): replace가 MARKET→LIMIT 무언 재타입.** order_type 필수 인자화, MARKET 거부(resting market 없음→cancel+resubmit). ORD_DVSN 명시 파생.
    - ✅ **MAJOR-2(계약 명시): submit 예외 ≠ 미체결 증명.** 클래스 docstring에 "submit 실패시 flat 가정 금지, 반드시 reconcile" 계약 각인. 5D-2b 루프 배선이 submit-exception→reconcile-before-flat 강제.
    - ⚠️ **MINOR-1(doc): int(price) 절삭**(KR 정수원 가정, 매도시 down 불리)→tick-aligned 정수 전달 계약. ⚠️ **MINOR-2(5D-2b): order_qty=0→LIVE**(degenerate row, paper는 balance기반이라 daily-ccld row 추출기 자체가 prod 전용). ✅ **MINOR-3(해결): org_no submit ack 필수화**(KRX_FWDG_ORD_ORGNO 부재→fail-closed, probe로 항상 반환 확인). ✅ **중복주문 위험(해결): 주문 POST는 transport-error 무재시도**(retry_on_transport_error=False, 모호한 타임아웃 재전송 금지→reconcile). full idempotency-key는 b3에서 추가검토(여기선 transport-error 경로 차단).
    - ⚠️ **5D-2b 진입 전 필수(MAJOR 잔여 집행):** (a) replace 호출부는 limit-origin만 (b) submit 예외→reconcile-before-flat 배선. + 라이브 1주문 probe로 order-cash/rvsecncl/daily-ccld 실 필드명 확정(견적과 동일 discipline).
  - 🎯 **5D-2b 슬라이싱 계획(외부 AI 의견 검토·필터 반영, 2026-05-29):** 위험 구배 순(read/추적→자율 실행). **b2 완료 전 자율 주문 배선 절대 금지.**
    - [x] **5D-2b-1 ✅ 완료(2026-05-29 장중 실측).** `kis_order_records.py`(raw 파서) + 8 tests(실 fixture 기반). baseline 683→691. ruff clean. get_balance 파싱을 records로 통합(DRY, 동작보존). **부적: 빙그레(005180) 1주 @72,600 보유**(마감 동시호가 체결).
      - ✅ **확정 필드명(실측):** order-cash/rvsecncl 응답=`KRX_FWDG_ORD_ORGNO`/`ODNO`/`ORD_TMD`. balance holding=`pdno`/`hldg_qty`/`pchs_avg_pric`/`prpr`/`ord_psbl_qty`/`evlu_amt`/`evlu_pfls_amt`(실 빙그레 보유로 검증).
      - ⚠️ **결정적 paper 발견(b2/b3 reconciler 설계 입력):** ①**inquire-daily-ccld output1(주문별 체결 row)은 모의투자에서 체결 후에도 빈 배열**, output2 집계(`tot_ord_qty`/`tot_ccld_qty`/`tot_ccld_amt`)만 반영 → **paper엔 주문별 체결 row source 없음**. ②**정정취소가능주문조회(VTTC8036R)는 모의투자 미제공** → paper 미체결 주문 조회 불가. ③**inquire-balance output1은 체결 후 보유 안정적 반영**. ∴ **paper 권위 체결신호 = 잔고(balance) + daily-ccld output2 집계**, 주문별 row 아님(주문별 row는 prod 전용).
      - 📌 **부적 빙그레 처리(대표님 요청: 시간대별 TP/SL 자동설정 관찰):** b3/b4에서 **관리 대상으로 채택**(제외 아님). 수동매수라 R/stop 부재 → 초기 stop/R 합성(tier ATR 또는 % 기반) + 보호 SELL stop 등록 후 PositionManager가 TP1(+1R BE)/TP2(+2R trail)/RUNNER trail을 세션 시간대별 자동 운용하는지 관찰. manual_probe source 태깅으로 orchestrator 자율매매 기록과 분리(반사실 오염 방지).
      - fixture 7종 저장(`tests/fixtures/kis/`, 마스킹): order_cash_buy/buy_filled·ratelimited·rvsecncl_cancel·psbl_unavailable·daily_ccld(open/filled/after_cancel)·balance_with_holding. [외부 의견 반영: 거절응답도 fixture화; env 프레임워크/live_probe 모드는 dead-code라 기각]
    - [x] **5D-2b-2(추적 레이어) ✅ 완료(2026-05-29).** 순수 모듈 4종 + 44 tests. baseline 699→748. ruff clean. 신규 자율주문 0(전부 순수 로직). [strategy/multi-account block은 미존재 기능이라 기각; global KillSwitch=단일계좌 account-level로 충분]
      - b2-① `runtime/run_context.py`(provenance: run_id mode-stamped+broker+account_hash[sha256, raw 미저장]+market+source[RunSource enum], mode는 run_id서 도출, unknown broker/market 거부) 10 tests.
      - b2-② `execution/position_ownership.py`(봇소유 vs 외부/orphan 분류, 미귀속=external fail-safe, 빙그레=첫 격리) 7 tests.
      - b2-③ `execution/kis_paper_broker_view.py`(paper 잔고→주문별 BrokerOrderView 추론, BUY 진입만, SELL은 b3 raise, 안전추론은 classify()에 위임, over-attribution 무클램프→QTY_OVER) 16 tests.
      - b2-④ `execution/entry_gate.py`(**진입차단∧청산허용 분리 불변식**: ENTRY는 kill/blocked-union/external 차단, EXIT 무조건 허용—킬스위치가 청산 막으면 더 위험, 코드+테스트 강제. union_blocked_symbols 헬퍼) 11 tests.
      - ⏳ **미배선(b3 책임):** run_mode 부팅 배선+mode-stamped run_id 생산+kis_auth import 선행, 위 순수 모듈들을 orchestrator에 결선(reconciler 매 폴 실행, gate로 진입 게이팅, paper view를 reconcile_all에 공급). b2는 *토대*만, 배선은 b3.
    - **5D-2b-3(라이브 실행 배선, Risk Reviewer 필수·최중량):** orchestrator 진입/청산에 KIS order client. **preflight 체크리스트 테스트 증명 후에만 자율 ON:** broker-view 조회·reconciler·OSM **boot-reconcile(복구)**·protective 등록·**중복주문 방지(transport-error 무재시도는 5D-2a서 해결됨; b3는 submit-once-then-reconcile 패턴 + 가능시 client-order-id idempotency 추가)**·naked 감지·**보호주문 실패→market flatten→실패시 kill switch→critical alert→진입 전면차단 사다리**·partial fill·cancel/replace·**market-hours/clock 가드(세션 phase 인식)**. + go-flat 부분체결 reconcile + exit-skip 가드(5A-2 defer 2건).
      - ⚠️ **설계 단계 결과(2026-05-29, max-강도 10에이전트 워크플로우+적대적 비평+코드 직접검증): 순진한 as-is 구현 불가 — 2 CRITICAL.** 상세 → memory `project-b3-3-design-blockers`.
        - 🔴 **CRITICAL #1 — KIS 브로커 상주 스톱 없음(5중 검증 확정).** 공식 레포 국내주문 엔드포인트=order_cash/credit/rvsecncl/resv뿐, 스톱/조건부/OCO 부재. 예약주문(CTSC0008U)=시간예약(익일 장초 전송), 가격트리거 아님. V2 실전(kis.py:792)="native bracket/OCO 미지원→모의 autosell 워처". → **보호=합성 소프트웨어 스톱**(PositionManager.manage 매 폴 price≤stop 청산). 상주 SELL "스톱" 등록 개념 폐기. ProtectiveOrderManager는 paper용 재정의("보호됨"=managed Position에 current_stop 설정∧이번 틱 fresh snapshot manage 실행; naked=관리 Position 없는 보유). 잔여리스크=폴의존+루프死시 무보호.
        - 🔴 **CRITICAL #2 — 완전청산 미가격화.** SELL 완전체결→hldg_qty 0→parse_balance_holdings가 행 스킵(kis_order_records.py:85)→avg 소멸→reconciler PRICE_UNAVAILABLE→UNKNOWN 봉인(자동해소 안 됨), record_fill은 price>0 강제. → **SELL 체결가 출처 정의 필수**(daily-ccld output2 집계/청산 트리거 exit_price/snapshot, None 금지).
        - 🟠 **MAJOR(코드검증):** 재시작→봇 포지션 EXTERNAL 격리→naked 무관리 조용히(durable bot_owned+boot-rehydrate-or-HALT 必) / OSM id≠KIS ODNO(cancel/replace는 ODNO+org_no→양방향 맵, 미구축 시 cancel/replace defer) / 킬스위치 init 1회캐시·파일 미재독(매틱 재독 必) / 일일손실 실현만→미실현 드로다운 무차단(MTM 必) / deferred-fill 진입마다 naked 창(submit 직후 즉시 reconcile로 최소화) / 포지션-잔고 수량 대조 부재(수동매도 감지 必) / EntryDecision·org_no·qty_at_submit는 주문별 단일 sidecar(OSM=상태권위, sidecar=주문컨텍스트권위, disjoint).
      - ✅ **대표님 결정(2026-05-29): 합성 스톱 리스크 수용 + supervisor 인프라 먼저, 그다음 주문경로.** → **교정 슬라이스(supervisor-first):**
        - **S0 토대(무주문, 오프라인 테스트) ✅ 완료(2026-05-30, 810 passed):** (a) ✅ `position_store.py` durable RuntimeStateStore(positions+declared_external 영속, atomic, **absent=cold boot empty vs corrupt/wrong-version=fail-loud raise** 구분, 역직렬화=Position() 재검증)+`build_rehydrate_plan` 순수(영속×live 잔고→{re_adopt/clamp_and_block/surplus_block/drop/halt_unattributable/quarantine_external}, 보유 절대 조용히 무시 안 함). 14 tests. (b) ✅ `supervisor.py` `supervise(target)` 루프 비의존 crash-restart(지수백오프+crash-loop 서킷브레이커 W초내 K회→halt+critical alert, clean return=무재시작, KeyboardInterrupt 전파). 7 tests. (c) ✅ `kill_switch.read_active(path)` 매틱 파일 재독(external flip 관측, KillSwitch 클래스 미변경·추가전용, corrupt=fail-safe active). 4 tests. **launchd plist=order_loop 엔트리포인트 부재로 b3-④ 연기**(dangling config 금지, 원칙 D).
        - **S1 ✅ 완료(2026-05-30, 825 passed):** `kis_paper_broker_view.build_paper_exit_view`(SELL 전용, 순수) — 체결수량=잔고 **감소분**(`reduction = qty_at_submit − (current_holding − external)`), 분기: <0(보유증가)→raise(이상치 추정거부), ==0→LIVE, 0<r<Q→PARTIAL, ==Q→FILLED, >Q→FILLED 무클램프(classify QTY_OVER_ORDER). **CRITICAL #2 해결: SELL 체결가는 소멸한 잔고행이 아니라 호출자가 output2/snapshot/exit-trigger서 소싱해 `ExitContext.fill_price`로 주입**(잔고행=매입가지 매도가 아님). 가격 부재→None 통과→classify PRICE_UNAVAILABLE diverge(halt, 무날조). `ExitContext`(qty_at_submit+fill_price) + `build_paper_broker_views`에 `exit_context` 옵션 라우팅(SELL은 컨텍스트 없으면 fail-loud raise). `build_paper_entry_view`는 BUY 전용 유지(SELL→exit builder 안내). test_sell_raises_b3→test_entry_view_rejects_sell 재작성 + exit-view 케이스/통합 15 tests. observe_loop 무변경(SELL 미존재, exit_context 기본 None).
        - **S2 ✅ 완료(2026-05-30, 850 passed):** `order_sidecar.py` — OSM가 안 가진 주문별 out-of-band 사실을 단일 sidecar로 묶음(설계리뷰 명령). `OrderSidecar`(frozen): osm_order_id/symbol/side/**qty_at_submit**(SELL=청산 baseline·BUY=기존보유 0=fresh)/**decision**(BUY=EntryDecision 필수·SELL=None, 불변식)/created_at_utc + ack후 **broker_order_no(ODNO)/org_no/ord_time**. `OrderSidecarRegistry`(in-memory, lock): register_intent(생성시·중복 raise)→attach_ack(ODNO/org_no 부착+**양방향 order_id↔ODNO 맵**, blank/collision raise)→broker_ids(cancel/replace용 (ODNO,org_no), un-ack raise)·exit_context(order_id+live fill_price→S1 ExitContext, non-SELL raise)·by_broker_order_no(orphan 역조회)·all_sidecars(snapshot). **3소비자: cancel/replace(ODNO≠OSM order_id)·SELL 청산 attribution(qty_at_submit)·build-position-on-fill(decision).** 25 tests + S1 exit-view 통합 검증. **영속은 S7 연기(boot-reconcile 소비자 부재=dangling 금지, 원칙 D); to_dict 제공으로 S7 재구조화 없이 persist 가능.** EntryDecision은 live 객체 보관(from_dict 조기구축 회피).
        - **S3 ✅ 완료(2026-05-30, 864 passed):** `time_utils.is_kr_continuous_session(dt=None)` — KRX 정규시장 **연속경쟁매매**(Mon–Fri 09:00–15:20 KST) 판정. 경계: 09:00:00 inclusive(개시동시호가 08:30–09:00 후 첫 연속체결)·15:20:00 exclusive(마감동시호가 15:20–15:30 시작=연속 아님). **진입만 게이트**(청산은 절대 time-gate 금지=합성스톱 EXIT-always-allowed 불변식, 루프가 진입에만 적용). dt 기본 utc_now·주입은 tz-aware 필수(**naive→raise**, 주문게이트는 모호한 벽시계로 안 돎). UTC instant→KST astimezone 변환. **공휴일 미처리(거래소 캘린더 부재)=정직 명시**: 공휴일은 broker 거부+DATA_STALE 게이트가 차단, 본 술어는 주말+윈도우외만 제외. 경계 출처=KRX 정규시장 매매거래시간 규정(docstring 각인). 14 tests(경계 inclusive/exclusive·주말·동시호가·UTC변환·naive raise).
        - **S4:** order_loop.py 골격(OrderRuntime=ObserveRuntime+order/exec, build_order_runtime[ENABLE_TRADING 강제], order_tick A–I, boot-rehydrate-or-HALT). 진입/청산 submission STUB. **분할 진행:**
          - **S4a ✅ 완료(2026-05-30, 875 passed):** `order_loop.py` 런타임 조립 + boot 리콘사일. `OrderRuntime`(frozen): `observe`(ObserveRuntime 임베드)+order_client+sidecar+position_store+position_manager. **ENABLE_TRADING 강제=구조적**(KisOrderClient 생성자 `_assert_can_trade`[env==paper AND enable_trading]가 OrderGateError raise→비거래 프로세스선 OrderRuntime 조립 자체 불가). `build_order_runtime`(build_observe_runtime 재사용 DRY + 주문/exec 추가). `boot_rehydrate_or_halt(rt, holdings=None)`→`BootResult`: position_store.load(corrupt→StateStoreError fail-loud)→balance(주입가능)→build_rehydrate_plan→**requires_halt면 OrderLoopHalt**(미귀속 보유, 거래개시 차단), 아니면 re_adopt=managed·clamp/surplus=blocked·external=quarantined·flat=dropped. `OrderLoopHalt` 예외. **클램프 생존분 재보호=S6 연기**(execution 경로 필요, S4 무집행이라 안전·blocked+plan+alert로 표면화=조용한 포기 아님). 11 tests(게이트 거부·6버킷·corrupt 전파·redacted 비밀없음).
          - **S4b ✅ 완료(2026-05-30, 891 passed):** `order_loop.py`에 per-tick 사이클 + 드라이버 추가(observe_once의 order-capable 형제). `order_tick(runtime, rt, managed, *, candidates, kill_switch_active, boot_blocked, quarantined, protective_blocked, now)`→`OrderTickReport`: **A** auth probe(fail-fast)→**B** balance poll(fail-loud)→**C** ownership(classify_holdings, bot_owned=managed.keys, quarantine union)→**D** reconcile(build_paper_broker_views, exit_context map 배선[S4b 빈=SELL 0건, 작동 SELL은 fail-loud tripwire], symbols_blocked union)→**E** snapshot(managed+held+candidate)→**F** **manage 합성스톱 DRY-RUN**(`_dry_run_manage`: PositionManager.manage 계산·기록, **position 미변경·SELL 미제출**, would_exit=PARTIAL/FULL_EXIT, snapshot 부재→priced=False 보호갭 표면화)→**G** entry gate(evaluate_gate + `is_kr_continuous_session`, 진입만 세션게이트·청산/매니지 비게이트)→**H** **submission STUB**(entry=observe `_dry_run_entry` 재사용 would_trigger[gate.allowed∧session_open], exit=F의 would_exit, KIS 미호출)→**I** report(redacted 비밀없음). `ManageEvalRow`+`OrderTickReport`(orders_submitted=0 구조적). `run_order_loop(runtime, rt, boot, *, candidates, kill_switch_path, protective_blocked, max_ticks, interval_sec, sleep_fn, now_fn)`: boot.managed seed→매틱 `read_active`(킬스위치 매틱 파일 재독)+`now_fn`(세션게이트 벽시계 추종)+order_tick, max_ticks bound, **supervise 하위 설계**(clean return=의도적 stop 무재시작). 16 tests(무주문·합성스톱 dry-run 미변경·세션게이트·킬/external 차단·킬 매틱재독·boot 채택 포지션 관리·supervise clean return·redacted). 진입/청산 실제 submission은 S5/S6.
        - **S5 ✅ 완료(2026-05-30, 902 passed):** `order_loop.py` 진입 submission 배선 — order_tick H STUB을 실제 경로로 교체. `_evaluate_and_submit_entry`(observe `_dry_run_entry`와 동등하나 raw_rvol을 **라이브 IndicatorFeed**서 소싱→stub feed로 submit 경로 검증 가능): activation→watcher→sizing→risk→decide(**orchestrator 패턴 동일 재사용**, 추정0)→ENTER_NOW/SMALL이면 `_submit_market_buy`(OSM register→submit→sidecar register_intent→submit_buy→ack시 OSM acknowledge+sidecar attach_ack[ODNO 양방향맵]). **MAJOR-2: KisApiError→OSM mark_unknown(BLOCKING)+submit_error 행**(절대 still-flat 가정 안 함, reconcile이 fate 소유). `_build_position_on_fill`(D'): reconcile record_fill로 OSM FILLED된 BUY→`_synthesize_fill`(OSM avg_fill_price+cum_filled_qty+sidecar.decision→PaperFill 어댑터, paper-cost 0)→build_position(**W1 R 재계산·W2 stop≥fill reject**)→managed in-place 추가(naked창=관측틱 내). reject=alert+not-built(go-flat S6, 조용한 채택 금지). **PARTIAL 미구성**(S5 full fill만, 병합 S6). **구조적 0주문 유지**: 라이브 NullIndicatorFeed→rvol/atr 0→activation 미활성·sizing 미사이저블→submit 불가(indicator 슬라이스 전까지). 대표님 결정: account_equity **주입형**(output2 파싱 indicator 슬라이스 defer, 0 기본=sizing 미사이저블 추가안전)·**PaperFill 합성 어댑터**(build_position 가드 보존). **2 실버그 수정(테스트 발견)**: ①deferred-fill 데드락(체결대기 BUY holding이 external 오분류→broker-view fill 못봄→영영 미구성)→`bot_owned=managed∪OSM order symbols` ②중복주문(PARTIAL 매틱 재주문)→working-order 가드(skip_submit=managed∪non-terminal orders). 11 tests(NullIndicator 무주문·stub submit·submit거부 UNKNOWN·중복차단·미사이저블·deferred fill build·PARTIAL 미구성·W2 reject alert·synthesize). 🛑**indicator 순서 재배치 결정**: 기존 "S5→indicator→S6"는 위험(indicator 붙으면 진입 발생 가능한데 S6 청산/보호 미완이면 무보호 포지션)→**KisIndicatorFeed는 S6 뒤로**(진입+청산+보호 완비 후 비로소 실주문 도달).
        - **S6 ✅ 완료(2026-05-30, 920 passed):** 청산+합성보호 — order_tick F의 dry-run을 실집행으로. **deferred-SELL 모델**(S5 BUY 진입 대칭): `_manage_position`이 FULL_EXIT(스톱 히트)시 `_submit_market_sell`로 시장가 SELL 1건 제출(OSM register/submit/ack+sidecar qty_at_submit·decision=None), **Position 미변경**; `_apply_exit_fills`(D'')가 reconcile가 잔고감소를 기록한 뒤 적용(완전체결→realize+pop·부분→qty_open 축소·remainder 계속관리). **EXIT는 kill/session 무게이트**(entry_gate EXIT-always-allowed, 합성스톱 자유발화). **exit_context fill_price=관측시점 snapshot**(output2 소싱 연기, None→PRICE_UNAVAILABLE diverge=fail-closed halt, 무날조 → **CRITICAL #2 최종 검증**). **working-SELL 가드**(이중청산 차단)·**MAJOR-2**(submit_sell raise→OSM UNKNOWN BLOCKING+alert, flat/held 가정 금지). TRAIL/HOLD는 stop/high-water 인플레이스 적용(합성스톱 실제 이동). **resurrection 가드**(`ledger.built_order_ids`: exit pop 후 stale FILLED BUY가 닫힌 포지션 재빌드 방지=S6 신규 위험, BUY fill 정확히 1회 처리). `LoopLedger`(cross-tick: built/exited ids·realized_pnl·naked-alert dedup, run_order_loop이 소유·threading). **naked 감지**(`_detect_naked`: 봇보유·미관리Position·미working·non-external→CRITICAL alert[dedup]+신규진입 차단; external/quarantine 절대제외; build-reject 보유가 canonical 케이스). **MTM 브리지**(`_compute_mtm`: realized+unrealized→daily_pnl_pct[equity>0, 라이브 0이면 주입값 fallback]→진입 RiskEngine+일일손실 alert[transition dedup]). 대표님 결정(보수적 3건): **①PARTIAL_EXIT 익절 집행은 S6b 분리**(FULL_EXIT 보호스톱만 S6, would_exit 표면화) **②naked=감지+alert+차단만**(auto-flatten 보류=오탐 자율매도 회피) **③MTM=계산+alert+RiskEngine차단만**(킬스위치 자동트립 보류=account_equity 주입형 0·청산요율 placeholder 오트립 위험). **라이브 0주문 구조적**(NullIndicatorFeed→포지션 미생성→청산 미발화). 18 tests=tests/unit/test_order_loop_exit.py(FULL_EXIT deferred·완전/부분 체결적용·working가드·EXIT무게이트·submit실패 UNKNOWN·PRICE_UNAVAILABLE diverge·resurrection·naked+dedup+external제외·TRAIL/HOLD 인플레이스·MTM unrealized/breach/fallback·PARTIAL 미집행·redaction). ⚠️known: 부분체결 창 동안 매도분 P&L 미부킹(완료시 일괄), 청산요율 placeholder(P&L 근사).
          - **S6+ ✅ 합성스톱 데이터갭 백스톱(2026-05-30, 926 passed, 창의제안 대표님 채택):** 합성스톱의 #1 실패모드=피드死/snapshot None 동안 급락 시 스톱 미발화(루프는 살아있으나 가격을 못 봄). `_stale_protection`(F의 unpriced 분기): 관리 포지션이 `ticks`(기본3)틱 연속 unpriced **AND** 마지막 본 가격이 스톱 위 `proximity_r`*R(기본0.5R) 이내(danger zone)면 선제 시장가 청산(`_submit_market_sell` action="stale_protective_exit")+CRITICAL alert. `LoopLedger.staleness/last_price`(per-symbol 연속 unpriced 카운트+마지막 priced 가격, priced 틱마다 reset). **보수적 게이트(하나라도 실패→alert-only 무청산)**: enabled=False·stale<ticks(일시갭 허용)·last_price 부재(미관측→추정 안 함)·danger zone 밖(스톱 멀거나 이미≤스톱은 직전 priced틱서 청산됨)·working SELL 존재(이중 방지). naked/MTM(자동집행 보류)과 달리 자동매도하나 성격 상이=봇 자신의 관리 포지션이 자기 스톱 근처 blind=합성스톱과 동일 보호의도(셋 중 최소위험). `StaleProtectionParams`(enabled/ticks/proximity_r, env 노출 예정). 6 tests(near-stop 발화·far 무청산·single-gap 무청산·disabled alert-only·last_price 부재 무청산·reset·working-SELL 가드). ⚠️known: 갭 중 청산 SELL의 fill은 snapshot None→PRICE_UNAVAILABLE diverge(주식은 즉시 보호되나 pop/P&L은 피드복구 후 resolve, UNKNOWN limbo).
        - **S6b ✅ 완료(2026-05-30, 947 passed): PARTIAL_EXIT 익절 집행.** `_manage_position` PARTIAL_EXIT 분기: TP1/TP2시 partial exit_qty로 `_submit_market_sell`(sell_qty=exit_qty)+**stop/state 제출시 인플레이스 적용**(breakeven/trail raise-only 안전·state 비terminal→partial 미체결이어도 remainder 더 보호, qty는 deferred), working-SELL 가드(한 번에 한 ladder step). **D'' 정산 재작성**: `new_position_qty = sidecar.qty_at_submit − cum_filled`(SELL의 open_qty 아님—그건 FULL_EXIT만 맞음; full→0 pop, partial→qty_at_submit−exit_qty>0 keep), SELL FILLED시 realize((avg−entry)×cum) 1회·exited_order_ids 가드. `_submit_market_sell`에 sell_qty 파라미터. **🛑surplus 재채택 되돌림**(직전 클램프 커밋서 surplus도 재채택했으나, surplus는 holding≠position qty라 deferred-fill 정산 깨짐+진짜 이상이라 자동관리 부적절)→surplus는 naked 표면화+blocked만(클램프만 재보호). 5 tests(partial submit+stop/state 인플레이스·partial fill reduce+realize·**TP1→TP2→trail→stop ladder end-to-end**·surplus naked). 부분체결 창 protective FULL_EXIT는 working-SELL 가드로 ~1틱 지연(market partial 빠른 체결, known). auto-flatten/auto-trip은 대표님 보수결정대로 보류.
        - **S7 ✅ 완료(2026-05-30, 933 passed):** supervised 엔트리포인트 — `main`(TraderEnvGuard boot guard 先→build_live_runtime→`run_supervised_order_loop`) + `run_supervised_order_loop`(boot_rehydrate_or_halt+run_order_loop을 `supervise` 하위). **재시작마다 재-boot=무결성 키스톤**: in-process 예외 재시작 시 fresh OrderRuntime(OSM/sidecar 폐기) 재생성 + durable position_store↔live balance 재-reconcile → crashed/half-applied in-memory 상태 절대 미전파(durable+balance가 유일 진실, 매 재시작 재독). **deliberate-stop 2종 clean-return**(재시작-스톰 방지): `OrderLoopHalt`(미귀속 보유)·`StateStoreError`(corrupt store=재시작 자가치유 불가)는 catch→durable alert+clean return(supervise 무재시작), 그 외 예외만 crash=백오프재시작·storm시 breaker. kill switch=`SHARED_STATE_DIR/kill_switch.json`(글로벌 operator 제어, KILL_SWITCH_PATH override). alert=durable `alerts.jsonl`+CRITICAL log(디스크 실패시 logged 강등, 무swallow). **sidecar 영속=prod 연기 확정(원칙 D, 표면skip 아님)**: paper는 working-order 조회 불가→balance가 유일 broker 진실→복원 sidecar 소비자 부재=dangling; 영속 sidecar는 working-order 조회 있는 prod(Phase 6)서 소비자 생김. ⚠️known: daily_pnl realized 레저는 재시작시 reset(이 run 한정, equity 미소싱이라 MTM inert이므로 무해)·data_quality_status="OK" 고정(생산자 부재, 진입은 NullIndicatorFeed라 0건이라 무영향, indicator 슬라이스서 DATA_STALE 필요). 7 tests(정상 clean-return·HALT clean-stop·corrupt-store clean-stop·crash→재시작+재boot·kill-switch 경로 default/override·alert durable+degrade·main boot-guard 실패 exit≠0).
        - **S7+ ✅ 정직기록 해결(2026-05-30, 937 passed):** ⚠️**근본 구멍 발견·수정**: order_loop이 런 중 `position_store.save()`를 **한 번도 호출 안 함**(save()는 S0a에 있으나 소비자 미배선)→S7 re-boot가 빈 durable 읽어 **진입 후 재시작 시 보유분 미귀속 HALT**(re-boot가 겉보기엔 동작하나 핵심 케이스서 무기능). **수정**: `run_order_loop`이 매틱 order_tick 후 `save(positions=managed, declared_external=preserved)`→재시작이 현재 진실 재독(re_adopt). `BootResult.declared_external`(operator 선언 보존, 매틱 re-save가 안 떨굼). persist 실패=루프 비중단(합성스톱 우선)+loud(critical+alert)+안전 degrade(직전 save floor·지속실패→재시작시 balance reconcile HALT). **Issue 2 silent-blindness**: `_stale_protection`에 `data_stale_ticks`(기본12) 추가→장기 blind 포지션(근접 무관)은 one-shot DATA_STALE alert(영구 silent skip 금지, priced서 re-arm). **Issue 1 daily-P&L**: realized 레저=**session-scoped 정직 재명명**(재시작 reset), 진짜 date-keyed durable DAILY P&L은 equity-소싱 슬라이스로 연기(소비자=일일손실 게이트가 그때 라이브, 지금 inert이라 dangling=원칙 D; 재시작 후 손실 undercount 위험을 그때 해소). 4 tests(미저장 보유 HALT·영속→재시작 re_adopt·declared_external 보존·DATA_STALE one-shot+re-arm).
        - **S8 ✅ Risk Reviewer 완료(2026-05-30, 942 passed): CRITICAL 0 / MAJOR 2 반영 / MINOR 3(2 fix·1 defer).** 적대적 독립검수(전체 주문경로 S5~S7+). **CRITICAL 0**(submit실패→UNKNOWN·resurrection 가드·EXIT 무게이트·external 불간섭·deferred-fill·PRICE_UNAVAILABLE fail-closed·corrupt store fail-loud·supervise 무스톰·비밀 clean 전부 적대적 추적 통과). **MAJOR-1 반영(클램프 생존분 silent abandonment)**: 부분매도 후 재시작 시 클램프 생존분이 managed 아님→OSM 빈 상태라 EXTERNAL 오분류→naked 감지가 external suppress=무보호+무알림 silent(영속 버그와 동일 "문서상 안전하나 비기능" 패턴). 수정: `bot_owned`에 `boot_blocked` union(생존분 BOT_OWNED→naked 표면화)+run_order_loop boot시 clamp/surplus alert. **✅ 재보호 완료(후속 슬라이스, 945 passed)**: `boot_rehydrate_or_halt`이 클램프 생존분을 **live balance qty로 clamp해 managed 재채택**(합성스톱 재무장→remainder 보호), surplus는 persisted qty 재채택(초과분 미관리·표면화), 둘 다 blocked 유지·boot alert·naked 아님. build_rehydrate_plan(순수 분류기) 불변·적용기만 수정, 클램프 후 저장→다음 재시작 exact re_adopt 수렴. 3 tests+기존 2건 의도 갱신. **MAJOR-2 반영(daily-loss MTM 약함)**: equity 주입(>0)시 게이트가 라이브로 보이나 분모 static+realized session-reset(재시작 storm이 손실 망각)→1회 advisory 경고로 정직 표면화(과신 방지), 진짜 fix(live equity+durable date-keyed realized)=equity-소싱 슬라이스. **MINOR-2 fix**(order_id nonce: 같은-초 충돌 제거). **MINOR-3 fix**(같은 틱 중복 candidate dedup: working set 1회독이라 이중주문 가능했음). MINOR-1 defer(exit 체결가 snapshot 근사, 문서화·fail-closed). +5 tests(클램프 naked 표면화·boot alert·advisory 1회·partial→full realize once·dup candidate). 교훈 재확인: 내 안전기능도 독립 적대 검수 필수. **클램프 재보호 ✅완료(위 MAJOR-1)**, **S6b ✅완료**(위).
        - **indicator 슬라이스(라이브 진입 켜기, 진행중, 대표님 채택):** ✅**durable date-keyed daily-P&L(2026-05-30, 950 passed, MAJOR-2 절반 fix)**: RuntimeState 스키마 v2(+daily_realized_pnl_krw/realized_pnl_date), boot 복원→LoopLedger seed, order_tick이 trading_date 변경시 realized 0 리셋(다일 경계), 매틱 persist→**재시작 same-day 복원**(이전=session-scoped 망각). 3 tests. ✅**account_equity output2 소싱(2026-05-30, 955 passed)**: 잔고 output2.`tot_evlu_amt`(총평가금액, V2 kis.py:1497 필드확정)→`parse_account_equity`+`get_balance_and_equity`(한 호출 holdings+equity)→order_tick 라이브 소싱(없으면 주입 fallback). **Slice A durable realized + 라이브 equity = S8 MAJOR-2 완전 해소**(static-equity advisory+플래그 제거; 잔여=gross-vs-net 비용 placeholder 소폭). 6 tests. **✅KisIndicatorFeed 빌드 완료(2026-05-31, 983 passed, +28 tests)**: ①순수 지표 `v3_trader/indicators/daily_indicators.py`(`wilder_atr` TR=max(H−L,|H−PC|,|L−PC|)·SMA seed→Wilder RMA·period+1봉 미만/non-finite/atr≤0→None; `avg_volume` trailing window 평균·부족/non-finite/음수/0→None; 덕타이핑 _BarLike·무KIS의존·honest-None) ②파서 `kis_daily_records.py`(`DailyBar`+`parse_daily_bars` output2 newest-first→chronological·date8자리/OHLC유한양수/volume유한비음 keep·깨진행 skip+log·baseline≠cost-basis라 무raise) ③어댑터 `kis_indicator_feed.py`(`KisIndicatorFeed`: client 공유·**baseline=거래일 1회 캐시**[(symbol,KR거래일) 키]·**오늘 거래량=라이브 inquire-price acml_vol**[대표님 결정 Q1, 일봉 오늘봉 포함여부 미검증 회피]·**오늘봉 제외** `_drop_todays_bar`[paper 포함여부 무관 robust]·**DATA_STALE 진입측=newest 완료봉>6캘린더일 stale→atr/avg None+1회alert]·now_fn 주입). ④**세션-경과 RVOL 정규화(대표님 채택, V2 surge_monitor.py:1111-1114 parity)**: 오늘 부분 acml_vol÷종일 baseline은 장초반 과소·장후반 과대→KR 정규장(09:00–15:30 KST=390분, acml_vol 동시호가 포함 최종누적과 정렬, US와 동일길이) 경과분율로 나눠 종일 페이스 환산; divide floor 0.05(장초반 폭발 cap)·세션밖(프리/마감후/주말)=raw·`session_normalize` 플래그 기본 ON·진입은 어차피 세션 게이트. TrIds.daily_chart(FHKST03010100) 추가·`IndicatorFeed.get_rvol(symbol, today_volume)` 확장(order_loop이 snapshot.volume 주입→중복 quote 회피; ReplayFeed/NullIndicatorFeed/stub 시그니처 동기화). **⚠️order_loop 미배선=opt-in**(build_order_runtime 기본 NullIndicatorFeed→라이브 0주문 구조적 유지). ⚠️정규화는 calibration이라 라이브 probe 단계서 실데이터로 rvol 스케일 sanity 재확인(오버피팅 경계). **남은 2(라이브 진입 켜는 마지막)**: (1) **라이브 probe(원칙 A 必)**: 장중 `inquire-daily-itemchartprice` **paper 응답 필드(stck_bsop_date/oprc/hgpr/lwpr/clpr/acml_vol)+오늘봉 포함여부 실측** — V2 참조는 prod kis_api.py 기준이라 paper 일봉 필드·거동 미확정(read-path inquire-price만 라이브 확정됨). (2) **order_loop main 배선**: probe 검증 후 KisIndicatorFeed를 build_order_runtime default로 승격. → **b3-④ 통제 셰이크아웃**(소액·짧은 윈도우·attended·supervisor 자동재시작, order_loop main 엔트리포인트 존재).
          - **🔒 라이브 점화 직전 적대적 감사+근본수정✅(2026-05-31, 987 passed, 4에이전트 적대적 감사→Risk Reviewer GO 4/4 SOUND):** NullIndicatorFeed로 현재 CRITICAL 0이나 **KisIndicatorFeed default 승격 순간 실화되는 MAJOR 4건** 사전 제거 — **A** 부분체결 진입 무보호·무알림(시장가 BUY 부분체결→체결주식 보유하나 Position은 FULL서만 빌드+naked가 working이라 skip→무합성스톱: `order_tick`이 `partial_entry_unbuilt`[non-terminal BUY·cum>0·미managed] 산출→`_detect_naked` working-skip에서 제외→naked 표면화) · **B** 완전청산 phantom 잔량(근본=`qty_at_submit`이 broker-view 체결탐지 baseline[보유잔고]과 포지션 잔량 baseline[qty_open] 겸함, held>qty_open[수동추가매수/스케일인]이면 pop 실패 fail-open: sidecar `position_qty_at_submit`[제출시 qty_open FIXED] 분리→`_apply_exit_fills` `new=baseline-cum`, 완전청산 pop+잔여 보유 naked, broker-view 보유잔고 baseline 무변) · **C** naked 1회 dedup 침묵(`alerted_naked` set→`naked_ticks` 카운터, n==1 및 `_NAKED_REALERT_TICKS`=10마다 재발화·복구 reset) · **G** `assert_run_id_mode` dead code→`build_live_runtime` secure 전 배선(run_id↔partition mode drift fail-closed)+docstring 정정. 회귀테스트 4(전부 구舊거동 판별). **2라운드 D/E/I 근본수정✅(2026-05-31, 998 passed, Risk Reviewer GO 3/3 SOUND, 대표님 "미해결 문제 해결하자"):** **D** 크래시-윈도우 체결→재개불가 HALT+스톱유실을 **durable open-BUY intent**로 종결(position_store schema v3 `OpenBuyIntent`+`RuntimeState.open_buys`+`RehydratePlan.recover_buy_fill`; build_rehydrate_plan이 보유∧미managed∧intent일치→recover_buy_fill[HALT 아님], intent 없으면 halt 유지; `_recover_position_from_intent`이 보유 avg_price=실체결가+intent stop으로 Position 직접 구성[build_position W1/W2 미러, stop≥fill→blocked naked, 무효 Position 금지]; `_submit_market_buy`가 브로커 호출 前 ledger.open_buys 기록[submit raise여도 stop 보존]·ack시 ODNO attach; order_tick prune[managed 진입 or 주문terminal+미보유]; 매틱 save에 open_buys 포함; **boot이 surviving in-flight intent를 ledger에 seed**[첫 save wipe 방지→fill 출현 후 재시작 recover, 그사이 naked=loud]; idempotent; **대표님 결정=자동 재채택+스톱 무장**[operator-confirm 아님]) · **E** stale 보호SELL UNKNOWN wedge→order_tick **F 뒤** UNKNOWN SELL 재독→managed 교집합 cadence 격상알림(무자동재제출=MAJOR-2, 복구 reset) · **I** equity 부재 게이트 inert→equity≤0∧MTM음수시 명시 alert(transition dedup). **F=Fix C로 이미 닫힘**(surplus 매틱 naked cadence 재알림, 추가코드 불필요) · **H defer**(realized P&L gross→net은 KR 수수료/세금 placeholder라 거짓정밀도 회피, 실 KIS 요율 확정[Phase6 인근]까지 보류, 오차 sub-1% 문서화). **무인/launchd 라이브 승격 전 필수항목 종결**(D·E 완료). 라이브 점화 경로=장중 probe→KisIndicatorFeed default 승격→b3-④.
      - 🛑 **수동/외부 보유 포지션 정책(b2/b3 필수 — 없으면 라이브 사고):** reconciler가 계좌 보유 ↔ 봇이 연 포지션(OSM) 대조 → 봇 주문으로 추적 안 되는 보유 = 외부/수동(ORPHAN_AT_BROKER, 빙그레가 이 케이스). **불변식: 봇은 자기가 열지 않은 포지션을 절대 자동 청산·자동 관리하지 않는다.** ∵ ProtectiveOrderManager가 보호 stop 없는 롱을 naked로 보고 EMERGENCY_EXIT 권고 → 정책 없으면 봇이 대표님 수동매수를 멋대로 매도/진입차단하는 사고. **기본=격리(quarantine: 자율매매·naked청산 양쪽서 제외, source=manual 태깅으로 전략 테이프 오염 차단) + 명시적 채택(opt-in: 심볼+손절 지정 시에만 R 합성해 TP/SL 관리).** 빙그레=opt-in 채택 첫 사례. naked-exit 로직은 "봇이 연 포지션"에만 적용하도록 게이트.
        - 🎯 **채택 UX(대표님 제안: 알림→OK/No 버튼→자동관리 등록): 채택하되 분리.** 함정3: ①**대시보드 불가**(read-only 불변식—write route 0, POST 405—OK 버튼은 상태변경 write라 위반) → Telegram inline 버튼 채널. ②**인바운드 제어 채널 신규 보안 surface**(현재 v3_trader는 Telegram outbound 전용) → chat_id allowlist + 액션 한정("탐지 포지션을 기본 손절로 채택"만, 임의 매수/매도 금지), 핵심 루프 검증 후 도입. ③**OK 시 손절**=기본 합성 손절(tier ATR/−%)을 알림에 표시하고 OK=동의; **대기 중엔 봇이 손 안 댐**(stop도 안 검—안 맡긴 포지션 임의 청산 방지, OK 전=대표님 책임/OK 후=봇 책임); 알림은 신규 탐지당 1회 dedupe. **시퀀싱: b2/b3=탐지+격리+outbound 알림+pending 레지스트리(인바운드 버튼 없음) → 별도 후속(b3 검증 후)=Telegram inline OK/No 인터랙티브 채택.**
      - 📌 **누적방지 감사(2026-05-29, 대표님 지시): band-aid 전수 grep.** ✅ kis_order_records avg_price `or 0.0`(qty>0 보유의 매입가 파싱불가→조용한 0 cost-basis 오염)=root fix(BalanceParseError fail-loud, 0-cost 무상증자만 허용). 정당 확인(band-aid 아님): atomic_json(cleanup+reraise)·main 부팅(fail-closed abort)·loader/kis_config(wrapping reraise)·telegram(graceful disable 기능). 정직 기록(숨김 아님, b4 전 확정): ⚠️paper_broker 수수료/세금률 placeholder→paper P&L 근사(실 KIS 요율 확정). ⚠️b3: kis_feed KisApiError→None이 *지속* 실패(인증死/잘못된 심볼)를 silent 무거래로 가림→지속 None은 DATA_STALE/halt 에스컬레이션 필수(영구 silent skip 금지). dashboard_state `or 0.0`은 read-only 표시층이라 수용.
      - 📌 **세션 phase 인식(빙그레 probe 실측 발견):** KR=개장동시호가 08:30–09:00 / 연속장 09:00–15:20 / 마감동시호가 15:20–15:30(단일가) / 시간외종가 15:40–16:00(종가고정) / 시간외단일가 16:00–18:00(희박). 빙그레 시장가가 15:19:50 투입→15:30 동시호가 체결(연속장 마감 직전이라 auction 편입, 체결 지연·체결가 불확실). **∴ 신규 진입은 연속장(09:00–15:20)에만, 마감 직전/동시호가/시간외엔 진입 금지·청산만 허용**(진입차단∧청산허용 분리와 정합). 시간외는 연속 가격발견 없음+유동성 게이트가 정당히 거름 → 알파 확장 아님(시간외 활용 비추천). 마감 동시호가는 EOD flatten 경로로만 유용.
    - **5D-2b-4(통제 실행):** 명칭 정정 = **모의투자 계좌 실주문(가상자금·소액·짧은 윈도우)**, "paper 테스트" 아님. end-to-end 검증(진입체결→보호커버→관리→청산→reconcile→대시보드), silent None/naked 감시. [실제 돈 계좌 소액실행은 Phase 6, 5D 아님]
  - ⚠️ **MINOR-defer(5A-2 Risk Reviewer): go-flat 부분체결 정합.** `_go_flat`은 `entry_fill.qty` 전량이 단일가로 매도됨을 가정(PaperBroker는 동기 전량체결이라 무해). KIS는 async/부분체결 가능 → 실제 매도수량 vs 매수수량 정합 안 하면 잔여 재고 또는 P&L 오차. KIS broker 배선 시 실 체결수량 기반 reconcile 필수
  - ⚠️ **MINOR-defer(5A-2 Risk Reviewer): exit-skipped-but-state-advanced.** `_manage_open_positions`의 `_execute_exit`가 비유한 qty/price면 매도를 skip하고 alert만 내지만, 직후 `_apply_manage_result`가 EXITED로 상태 전진 → 실(KIS) 재고가 안 팔린 채 `_positions`에서 제거되는 latent leak (PaperBroker엔 도달 불가). KIS 배선 시: skip된 exit는 EXITED로 전진 금지, 관리 유지

### 할일

#### OrderStateMachine
- [ ] `v3_trader/execution/order_state_machine.py`
  - 상태: CREATED / PENDING_SUBMIT / ACKNOWLEDGED / PARTIALLY_FILLED / FILLED / PENDING_CANCEL / CANCELLED / PENDING_REPLACE / REPLACED / REJECTED / EXPIRED / UNKNOWN / FAILED_SAFE_MODE
  - symbol-level lock, order-id lock, position-id lock, portfolio risk lock
  - 같은 symbol에 동시 order transition 2개 금지

#### ProtectiveOrderManager
- [ ] `v3_trader/execution/protective_order_manager.py`
  - 진입 체결 후 보호주문 없으면 → PROTECTIVE_ORDER_MISSING
  - 신규 주문 차단 + Telegram critical alert
  - 필요 시 emergency reduce/exit

#### Reconciler
- [ ] `v3_trader/execution/order_reconciler.py`
  - broker state = 최종 근거
  - local state = 운영 캐시
  - mismatch → UNKNOWN 전환 → 신규 주문 중지 → Telegram 경고

#### KIS Broker (Paper)
- [ ] `v3_trader/execution/kis_broker.py` (paper mode)
- [ ] KIS 관련 공통 모듈:
  - `v3_trader/execution/kis_config.py`
  - `v3_trader/execution/tr_id_map.py`
  - `v3_trader/execution/capability_matrix.py`
  - `v3_trader/execution/rate_limiter.py`
  - `v3_trader/execution/auth.py`

#### 라이브 루프 배선 (feed→Activation→Entry→Risk→Broker→PositionManager) — Phase 3 감사 발견 (2026-05-29)
> Phase 3 컴포넌트는 전부 순수 decider라 단위테스트는 끝났으나, 이들을 잇는 루프는 feed(seam③) 부재로 미배선. 배선 시 아래 3건을 반드시 지킬 것 — 모두 "조용한 손상" 유형이라 현재 코드는 통과하지만 R-math가 어긋난다.

- [ ] **MAJOR-W1: Position은 체결가(fill_price)로 재구성·재사이징해야 함.** `PaperBroker.fill_entry`는 ENTER_LIMIT_PULLBACK을 `limit_price`로, 시장가를 `entry_price+슬리피지`로 체결 → **두 경우 모두 `fill.fill_price ≠ decision.entry_price`**. 그런데 `decision.per_share_risk = entry_price − stop_loss`(현재가 기준)다. Phase 5 루프가 `Position(entry_price=fill_price, per_share_risk=decision.per_share_risk)`로 naive하게 만들면 `Position.__post_init__`은 `per_share_risk == entry_price−initial_stop`을 검증하지 않으므로 **불일치가 조용히 통과**하고, TP 타겟(`entry + k·per_share_risk`)·trail이 전부 어긋난다.
  - 배선 계약: `Position.entry_price = fill.fill_price`, `per_share_risk = fill.fill_price − decision.stop_loss`로 재계산.
  - ✅ 가드 적용(2026-05-29): `Position.__post_init__`이 `per_share_risk == entry_price − initial_stop`(math.isclose) 검증 → naive 복사 시 조용히 통과하던 게 이제 construction-time `PositionError`로 loud fail (Risk Reviewer APPLY-AS-IS). **Phase 5 fill→Position 생성부는 이 `PositionError`를 uncaught crash가 아닌 no-trade/alert fallback으로 try/except 감쌀 것**(R-1).
- [ ] **MAJOR-W2: 풀백 체결가가 사전 계산된 stop 아래로 내려갈 수 있음.** 풀백은 현재가보다 낮은 `limit_price`에서 체결되는데 `stop_loss`는 현재가 기준(`entry−atr_mult·atr`)으로 산정됨. 예: entry=100, stop=97, pullback limit=96 → 96에 체결되면 stop(97)이 체결가 위 → `Position.__post_init__`의 `initial_stop < entry_price` 위반으로 루프 중 crash, 혹은 즉시 손절. 배선 시 풀백 체결 후 **체결가 기준으로 stop 재산정(RiskSizer 재호출) 또는 `stop ≥ fill_price`면 진입 폐기** 가드 필수.
- [ ] **MINOR-W3: ActivationContext.signals 어셈블러 필요 — PriceSnapshot 단독으로 불충분.** 8개 조건이 요구하는 signal 키 12종(`price, vwap, spread_bps, sector_score, fear_index, ma20, orb_high, premarket_high, resistance, support, drift_pct, catalyst_age_sec`) 중 PriceSnapshot이 직접 제공하는 건 `price, vwap`(+`bid/ask`에서 `spread_bps` 파생)뿐. 나머지 9종은 candidate.v1 key_levels(resistance/support/orb_high/premarket_high), 스캐너 점수(sector_score), 계산 지표(ma20/drift_pct), 시장레짐 피드(fear_index), 뉴스 타임스탬프(catalyst_age_sec)에서 와야 함. Phase 5는 snapshot+candidate+지표+레짐을 flat `signals` map으로 병합하는 어셈블러를 둘 것.

#### 로그
- [ ] shared/logs/order_state_log.jsonl
- [ ] shared/logs/reconciliation_log.jsonl

#### 테스트
- [ ] tests/unit/test_order_state_machine.py — 전체 전환 케이스
- [ ] tests/unit/test_protective_order_missing.py
- [ ] tests/unit/test_reconciler.py — broker/local mismatch 케이스

### 서브 에이전트
- **Risk/Safety Reviewer** — OrderStateMachine 완성 후 필수 spawn
- **Risk/Safety Reviewer** — ProtectiveOrderManager 완성 후 필수 spawn
- **QA Tester** — 전체 주문 상태 전환 독립 테스트
- **Code Mapper** — V2 KIS API 구현 참조 시 (adapters/kis_orders/)

### 고려사항·주의
- ⚠️ KIS 모의투자는 주문 상태머신 테스트용 — 실전 주문 검증용 아님
- ⚠️ capability_matrix.py: paper/prod 별로 허용 TR_ID 명시적 분리
- ⚠️ **TR_ID 환경별 분기 필수**: 같은 기능도 실전/모의 TR_ID가 다름(예: 현금매수 실전 TTTC0802U vs 모의 VTTC0802U, 모의=V 프리픽스). tr_id_map이 KIS_ENV로 선택. 환경 불일치 TR_ID → KIS 거부. ⚠️ 모의 미지원 기능 목록(일부 실시간 시세/조회 TR/시간외)은 KIS Developers 문서로 5D 착수 시 대조(레포 내 근거 없음).
- ⚠️ rate_limiter: KIS 유량제한은 **앱키 단위**(IP/프로세스 아님). **실전 초당 ~20건 / 모의는 더 빡빡(~2~5건, 정확 수치 KIS 문서 확인)** → rate_limiter는 KIS_ENV별 한도 테이블을 가질 것. **v3_discord는 KIS 미호출(DiscordEnvGuard가 KIS 키 부팅 차단)이라 트레이더와 KIS 리미트 경합 없음** — 예산은 트레이더 프로세스 내부(시세조회+주문+잔고폴링)만 고려.
- ⚠️ **토큰 재사용 필수**: 접근토큰 24h 유효 → 호출마다 재발급 금지(발급도 유량제한 대상). auth.py가 토큰 캐시·만료 갱신.
- ⚠️ UNKNOWN 상태에서 절대 신규 주문 허용 금지

---

---

## 2026-06-12 P1–P9 실행 페이즈 재편 시 이관된 구 절 원본 (verbatim, sed 추출 — 원칙 A)

> PHASES.md가 P1–P9 실행 페이즈 체계로 재편되며 아래 구 절(완료 상세 포함)을 원문 그대로 보존.
> 미완 항목은 P 블록으로 흡수됨(매핑은 PHASES.md 하단 참조) — 아래는 역사 기록.

## 🚦 게이트 0 잔여 — 라이브 매매 점화 (= STAGE 1)

다른 모든 트랙의 안전 전제. → 상세·근거 archive §게이트 0 / §Phase 5.
> ✅ 완료분(archive): B-1-2 order_loop main 배선·B-1-6 kospi_trend_ok 게이트 슬라이스1-3 라이브 가동·셰이크아웃 음성경로 PASS(2026-06-09)·셰이크아웃 전 Codex 안전감사(MAX_POSITIONS 집행·crash-window naked 수정).

- [ ] **B-1-1** inquire-daily **paper** 응답 필드 라이브 잔여 probe (원칙 A, V2는 prod 기준)
- [ ] **B-1-3** 통제 셰이크아웃 **양성경로** — 상승장 attended·소액·`--enable-live-indicators`·`--max-ticks`로 **주문→체결→C3 합성스톱→build 실증**. runbook=`docs/shakeout_runbook.md`. (음성경로=하락장 0진입은 2026-06-09 PASS, 양성경로만 잔여)
- [ ] **B-1-4** launchd plist(order_loop) 활성 — main 엔트리 생긴 뒤. ⚠️ 자동화 전 one-shot confirmation/timebox/`--max-ticks` 가드 필수(무인 BUY 방지).
- [~] **B-1-5** sidecar 영속 = **prod 단계 연기**(paper working-order 조회불가=소비자 부재)
- [~] **B-1-6 잔여**(슬라이스1-3 라이브 가동 완료): ①stale 거래일 캘린더 근본수정(현재 11캘린더일 완화책=KR 장기연휴 커버, 근본=거래일 캘린더 부재, 원칙 C) ②specialist_runner가 rvol_confirm을 activation_required에 안 넣는 정책 재검토(진입 품질)

---

## 🔭 스캔 시스템 잔여

> ✅ SCAN-1~9 거의 완료(SCAN-6 분봉 provider·intraday_signals·SCAN-8 일봉 디텍터 매트릭스·SCAN-9 종가강도/sector RS 포함) → archive §스캔 시스템.

- [ ] **SCAN-2 NXT slice B**(NXT 활성): ⓐafter-hours 신호 펀넬 신규(거래대금 velocity·KRX종가 대비 이동·NXT 세션 윈도우 분봉[15:40-20:00 / 08:00-08:50] — intraday_signals 정규장 필터와 별도) ⓑ파일명 profile-키 전환(NXT_AFTER↔CLOSE_REVIEW 충돌 해소, scan.py·run_eod_verdict.py 읽기 경로+operator glob 갱신) ⓒNXT_AFTER `runnable=True` ⓓNXT_PRE 익일 장전 probe 선행 필수(원칙 A, 08:00-08:50 UN 분봉 미검증) ⓔ선행: /scan INTRADAY→INTRADAY_HOT 라우팅 별도 task
- [ ] **DART 펀더멘털 어댑터** (from-scratch API, kr_dart_pead FAIL 재설계 — 자체 설계 세션)
- [ ] **BOK 매크로 어댑터** (post-shakeout)
- [ ] **VKOSPI 공포지수 소스** (4소스 전멸=소스 확보 후, regime 공포 절반)
- 발전 제안(GPT Pro, 측정후가중 규율 하): ①confluence meta ②sector RS rotation ③event half-life ④regime-aware quota ⑤gap statistics warehouse

---

## 📡 대시보드 관찰 가시성 — 트레이딩 루프 실시간 패널 채우기 (2026-06-11, 대표님 지시)

> **배경**: 대시보드 '트레이딩 루프 실시간'이 계속 빈칸. 근본=observe_loop이 후보별 판단(activation/
> watcher/gate)을 만들지만 `log.info`로만 내보내고, 대시보드가 읽는 `shared/state/dashboard.json`은
> 오직 (휴면) paper orchestrator만 씀 → 라이브 관찰을 돌려도 패널에 안 닿음. 대표님 결정=**단계적**·
> **있는 것만 표시(빈칸 정직, 날조 금지=원칙 D)**.

- [x] **DASH-1** observe→dashboard 다리 잇기 ✅ **완료(2026-06-11)**: `build_observe_dashboard_state`
  (observe_loop.py, ObserveReport→DashboardState 계약 투영) + `run_observe_loop(dashboard_sink=)` 주입 +
  main()이 매 패스 루트 `shared/state/dashboard.json` 영속. 패널이 후보별 **state·score·판단(READY_ENTER/
  WATCH:/OBSERVING/BLOCKED)·spread·못 산 이유(unmet/gate reasons)**로 살아남(`loop_running=True`로 템플릿
  unblank). sl/tp/rr=정직 빈칸(dry-run 사이징 전). 읽기전용·주문0·order-path 무관. 8 테스트.
- [x] **DASH-2** 필드 확장(트레이더 측 가능분) ✅ **완료(2026-06-11)**: `WatchlistView`에 **현재가
  (current_price)·예상 지지라인(support=key_levels.support)·목표진입가(target_price=limit_price 풀백 타겟)**
  추가(optional·하위호환·정직 None blank). observe 빌더가 snapshot/candidate에서 채움 + 템플릿 stWatch에
  현재가·지지·목표진입·**미충족(missing_confirmations)** 컬럼 + 패널 라벨 정정. 라이브 검증(임시 state·port 9123):
  005930 현재가 55,700/지지 55,000/목표 55,000(WATCH:pullback). +2 테스트. **2885 passed**.
- [x] **DASH-2b** **포착시점 가격/거래량** ✅ **완료(2026-06-11)**: CandidateItem에 `capture_price`·`capture_volume`
  (optional·사실값·trade-inert·to_dict omit-when-None·파서 유한>0/≥0정수 강제) + 스캐너 candidate_writer가 스캔
  순간 `bar.close`/`bar.volume` 스탬프(무효=None 정직강등) + WatchlistView/observe 빌더/템플릿 stWatch 컬럼(포착가·
  포착거래량 → "포착 때 얼마, 지금 얼마"). 전 레이어 테스트(schema round-trip·writer bar 스탬프·observe 빌더). 하위호환
  (구파일/구 candidate=None blank). +7 테스트. **2902 passed**. (라이브: 다음 스캔부터 candidate에 스탬프 시작)
- [ ] **DASH-3** 예상 라인 dry-run 산출: sizer/decider를 주문 없이 돌려 **예상 손절/익절(sl/tp1/rr)** 채움.
  1·2·3차 진입라인은 분할진입(W-시리즈) 측정 통과 전이라 **'미산출' 정직 빈칸 유지**(대표님 결정).
- [x] **DASH-4** '못 산 이유' 일별 영속 → 데이터 축적 ✅ **완료(2026-06-11)**: **4a 영속**=`observation_history.py`
  (ObservationRecord + `update_observation_day` 순수 누적[passes·reason_counts·ever_ready latch·price range] +
  ObservationHistoryStore 일별 atomic JSON, WatchlistView 입력 재사용=단일소스). observe sink가 매 패스
  `<state>/observation_history/<date>.json` load→update→save(disk=accumulator·restart 재개·market_trading_date
  KR 키). **4b view**=`dashboard/observation_reader.py`(tolerant·미진입 사유 요약[ever_ready→"준비도달(관찰모드)"
  /최빈 blocking reason]·not-ready 우선정렬) + `/api/observation_history?date=` + 템플릿 '📊 관찰 이력—왜 그날 못
  샀나' 패널(준비도달·사유·최근판단·관측수·현재가/저가/고가·누적일수). 라이브 검증(임시 state·9124). **RG-M1이
  기다리는 데이터 누적 substrate 가동 시작**. 10 테스트. **2895 passed**.
- ⓘ **order_loop도 동형 배선 후보**(양성경로 점화 시 positions/mtm 포함 richer) — observe 빌더 재사용. 양성경로 점화 후.
- [x] **DASH-1b** 빈-watchlist 사유 노트 ✅ **완료(2026-06-11)**: 빈 패널이 "고장"이 아니라 "정상 대기"임을
  구분 — `DashboardState.watchlist_note`(observe가 is_kr_continuous_session으로 장중/장외 판정: "장중 아님(장전/
  마감 후)" vs "장중인데 관찰 후보 0건" vs "후보 있으나 이번 패스 0건") + `/api/status` 노출 + 템플릿 stWatchNote
  렌더. 마감 후 빈 화면("데이터 없음")이 헷갈린다는 대표님 피드백 반영. +4 테스트.
- [~] **DASH-OPS** observe launchd(데이터 자동누적) — **plist 작성 완료·설치 대기(owner 승인 경계)**. observe는
  읽기전용·주문0이라 스케줄 안전하나 `scripts/launchd/` 쓰기 + `--env-file env/trader.paper.env`(비밀) 로드가 둘 다
  보안 가드(owner deliberate 운영행위) → 자율 설치 불가. plist staging=`logs/com.stockbot.v3.trader.observe.plist`
  (평일 KST 09:00 기동·interval 120s×180패스≈장 세션·1 process/day·매 패스 dashboard.json+observation_history 영속).
  **대표님 설치**: `cp logs/com.stockbot.v3.trader.observe.plist ~/Library/LaunchAgents/` → `launchctl bootstrap gui/$(id -u)
  ~/Library/LaunchAgents/com.stockbot.v3.trader.observe.plist` → (테스트) `launchctl kickstart -k gui/$(id -u)/com.stockbot.v3.trader.observe`.
  설치 시 다음 평일 09:00부터 일별 자동누적 시작. 미설치 시에도 수동 observe 실행으로 누적 가능(대표님 env 보유).

## 🎯 적응형 관찰 cadence — 후보 확장 + 티어드 스케줄러 (2026-06-11, 대표님 spec·설계 워크플로우 9-agent)

> **대표님 비전**: 후보를 균일 관찰 X. (종목 타입 × 진입 근접도) 2축 차등 — 단타(INTRADAY)=타이트·스윙
> (SWING)=널널, 지지선/트리거 **근접=초단위(좋은 자리 놓침 방지)**·거리 멂=널널. 근접도 변하면 tier 재평가.
> **설계 워크플로우(매핑→설계→적대검증)가 실결함 4건 적발·수정** — 특히 풀백 하락접근이 prox=0(COLD)에 묶여
> 분할매수 자리 놓치던 결함을 등급화로 수정.

- [x] **AC-1** 후보 확장(scanner) ✅ **완료(`scan_runner.py`)**: top_n 10→`SCAN_TOP_N`(기본 60=scout-gate 통과
  ~44+여유) + 분봉 fetch 분리(`INTRADAY_FETCH_TOP_N` 기본 20=비싼 페이지네이션 독립 상한). 임의 top-10 컷 폐기,
  scout 기준 통과 전부 후보 등재(candidate=워치리스트 계약). env 튜닝.
- [x] **AC-2/3** 핵심 스케줄러 모듈 ✅ **완료(`observe_scheduler.py`, 순수·18 테스트)**: `compute_proximity`
  (WatchResult+price→[0,1], watcher 무변경=order-path 위험 회피, **풀백 하락접근 등급화 FIX**, crash-proof None)
  + `classify_tier`(actionable intent/activated/prox 경계, ARMED 아님 FIX) + `candidate_family`(INTRADAY/SWING)
  + cadence 테이블(HOT 2s/5s·WARM 10s/30s·COLD 30s/90s) + `ObserveScheduler`(next_check_at·예산 bound·HOT 우선·
  non-HOT 예약 공정성 FIX·실패 backoff·prune). measure-first(observe 전용·주문 무관·원칙 G).
- [x] **AC-4** observe 루프 배선 ✅ **완료(`observe_loop.py`)**: `run_observe_loop`에 `scheduler`/`mono_fn`/
  `max_runtime_sec` 추가 — scheduler 주입 시 매 패스 `select_due(now_mono, candidate_syms, held=())`로 예산-bound
  CANDIDATE 폴 선택(held는 observe_once가 force-poll, 예산 무소비), `_ShowAllCache`로 dashboard는 전 후보 표시
  (cached+fresh, flicker 방지·tier+last-seen-age). `observe_once`에 `poll_symbols`/`scheduler`/`now_mono`(None=전체
  =하위호환), held∪폴만 스냅샷, fetch 실패→record(fetch_ok=False) backoff. `_dry_run_entry`가 compute_proximity+
  classify_tier 계산→record + EntryEvalRow.proximity/tier. main()=with_depth=False(1콜/스냅샷)+ObserveScheduler
  (env `OBSERVE_CALLS_PER_TICK` 기본 8)+sink는 dashboard=merged·observation_history=fresh ONLY(stale 중복집계 차단).
  `--interval`=base tick(기본 2s) 재해석·plist staging 갱신(`--interval 2 --max-runtime-sec 23400`, ⚠️소유자
  bootout→bootstrap 재설치 필요). **검수=Codex /codex-safety(CRITICAL 0·order-path 구조적 부재 확인) + deep-review
  19-agent**: 둘 다 실결함 적발·수정 — MAJOR(held가 candidate 예산 잠식→`held=()`로 분리)·MINOR(merged가 fresh None
  스냅샷으로 cached good 덮어씀→non-None만 overlay)·candidate_symbols 매 패스 재계산(dropped 후보 linger 차단)·
  from_dict tier d.get 가드. **2937 passed**·ruff clean.
- [x] **AC-5** 대시보드 ✅ **완료(`index.html`)**: stWatch에 tier(🔴집중/🟡접근/🟢대기) + 갱신전(last-seen age,
  >120s=neg) 컬럼 + `WatchlistView.tier`(optional, to_dict/from_dict 라운드트립) + build_observe_dashboard_state
  `age_by_symbol`→data_age_sec. 라이브 preview 검증(temp state): hot/warm/cold 배지·age 버킷(방금/N초전/N분전) 정확
  렌더·API가 tier/age 서빙. (ObservationRecord에 tier 영속·관찰이력 tier별 집계는 미착수=불필요 — watchlist 패널이
  tier 소비, observation_history는 tier 없이 무손상).
- [x] **AC-6 observe 후보 라이브 reload + 만료 필터 ✅ 완료(`observe_loop.py`)**: deep-review 적발 frozen-snapshot
  MAJOR 해소. `run_observe_loop`에 `candidate_reloader`(매 패스 `reloader.current()`로 라이브 갱신=intraday 재스캔
  반영) + `now_fn`(wall-clock, 매 패스 `is_expired(expires_at, now_fn())`로 만료 후보 drop). active set이 폴/스케줄/
  cache/dashboard/observation_history 전부를 구동(ObservePassView.candidates로 sink가 active set 투영). main()이
  `_load_candidates` 1회고정→`CandidateReloader(settings)`. order_loop C1/C1a byte-동형(reloader 무가드=fail-soft
  current() 의존, clock 분리 wall vs mono). **검수=Codex(CRITICAL 0·order-path 부재) + deep-review 13-agent("구현
  정확·7 불변식 검증")**: 실결함 0(MINOR/NIT만)·문서 정직화(reloader 계약·`poll`→`current()`·"ALL"→"observed"
  candidates·now_fn 범위) + 만료 mid-session 전이 테스트·fresh⊆candidates 불변식 테스트 추가. **2940 passed**·ruff clean.
  **acknowledged(무수정)**: build_observe_dashboard_state:571 fail-open gate fallback=pre-existing·display-only(주문0)·
  correct-by-construction(entry_evals⊆gate_decisions). now_fn은 expiry 필터만 지배(sink는 자체 utc_now=프로덕션 일치).
- [ ] **AC-7(deep-review Point 3·최고 잔여위험·별도 슬라이스)** 빈-reload health 신호. **위험**: `CandidateReloader.current()`가
  read-error/부팅이 첫 스캔과 레이스/malformed 파일에 fail-soft `[]` 반환 → observe가 6.5h **0건 누적**(RG-M1 데이터
  하루 손실)인데 대시보드 노트는 "장중인데 관찰 후보 0건…observe는 정상 가동 중"으로 **정상처럼 오표시**(빈-스캔 vs
  reload-결함 구분 불가, 유일 신호=launchd 로그 log.warning). **수정 청사진**: reloader가 "직전 load 실패" 플래그 노출
  (현재 []는 빈-스캔/실패 양쪽) → 연속 빈-reload-실패 N회 시 `_empty_watchlist_note`가 "고장 의심" 분기(W3 인수인계
  "N스캔후 store 빈채로면 health 신호" 동형). 설계질문(N 임계·노트 문구) 포함이라 별도 슬라이스. order_loop도 동형 적용 검토.

## 🌐 Regime 안정수익(상승·하락·횡보) 보강 로드맵 (2026-06-11 조사·Codex 2-관점 토론 수렴)

> **배경**: 라이브 음성경로 검증서 `kospi_trend_ok`가 universal hard gate(conditions.py `price>ma20 ∧ ret>1%`)라
> 하락장 long 전략을 **측정조차 못 함** 적발. Codex 전략조사(regime=exposure router)↔measure-first 적대비평 토론
> → **수렴: 측정 먼저, 행동변경은 측정 통과 후**. ⛔ 측정 전 행동변경 금지(과적합 표면 경고 = 4 regime×8 type×9
> playbook whitelist만 68+ 자유도). regime별 multiplier·whitelist·인버스ETF는 DSR/PBO/≥2 disjoint cohort 통과
> 게이트 뒤. 대표님 우려("3 regime 안정수익")의 **전제 = regime별 edge 측정**(지금은 Track2가 regime 미분리).
> **스캔 진단(2026-06-11)**: top_n=10 하드코딩(candidate_writer.py)·랭킹=scout_score(RVOL+레벨)만·우량주/단타/스윙은
> 태그만 랭킹 무영향(family 비움, Stage-1 정직). = "측정 전이라 우선순위 미부여"가 의도된 현 상태.

### 즉시 (measurement-safe, 주문경로 무관 — 두 Codex 공통 허용)
- [ ] **RG-M1** Track2 **regime별 stratify** — reject_tracker/tag_verdict가 신호 forward edge를 상승/하락/횡보 regime별
  분리 집계. market-wide regime은 **file/report-level cohort metadata**(per-candidate engine_votes 금지 = 기존 가드
  scan_orchestrator.py:430·signal_enrichment.py 준수). 재사용=market_breadth·kospi_regime·tag_verdict. → "현 신호가
  regime별로 정말 다른 edge인가" 측정 = 3-regime 전략·우량주 우선순위 부여의 전제.
- [x] **RG-M2** Portfolio **gross exposure hard cap** ✅ **단계 A+B 완료(2026-06-11, Codex /codex-safety 4R + deep-review
  34-agent 병렬, 둘 다 GO 수렴)**. `MAX_GROSS_EXPOSURE_PCT`(env, 기본 100%=무레버리지) → `RiskEngine._chk_gross_exposure`
  (체인 max_positions 옆) → (committed_gross+proposed)/equity>cap → `GROSS_EXPOSURE_EXCEEDED` HARD BLOCK. 단계 A=
  `OrderTickReport.gross_exposure_krw/pct/priced_fully` 관측. risk_sizer 종목당 20%만이 못 막는 5×20%=100% 누적
  과노출을 RiskEngine 레벨서 집행. measure-first(regime multiplier 없음).
  - **★검증이 적발·수정한 실결함(매우 가치)**: ①**CRITICAL** `_compute_gross_exposure`가 managed만 합산 → naked/boot-blocked
    **보유분(balance 실재)** 0원 계산 → 타종목 진입 시 cap 우회 → **holdings−external(bot-owned held) 기반**으로 재설계
    (managed보다 권위 소스, naked 자동 포함). ②**MAJOR** held fallback이 broker `current_price`(prpr) 건너뛰고 avg로 →
    appreciated 보유분 과소 → fallback 체인 snapshot→last_price→current_price→avg. ③**MAJOR** resting-LIMIT가 스캔서
    빠지면 snapshot 無→stop floor 과소계산 → `OpenBuyIntent.commit_price`(limit/entry) durable 추가=결정론적 notional +
    snapshot watch list에 open_buys 포함(legacy 커버). ④**MAJOR fail-OPEN** `MAX_GROSS_EXPOSURE_PCT=nan/inf`면 `>nan`=항상
    False→cap 침묵 무력화 → `RiskParams.__post_init__` finite>0 검증(boot fail-closed) + 비유한 equity 가드(gross+liquidation).
    심볼별 MAX dedup(부분체결 held+working BUY 동시생존 중복 금지). 신규 19 테스트(단위+order_tick 통합+same-tick growth).
  - **잔여(정직 표기)·점화 preflight 조건**: ⓐ stale 양수 equity 분모(live_equity=None+fallback)=**선재 systemic**(sizer/
    daily-loss/drawdown 동일·C8 CRITICAL alert) → 점화 preflight=live equity 소싱 확인·`--account-equity 0`. ⓑ legacy
    open-buy intent(commit_price=None, 이번 배포 前 durable state)+snapshot 실패=stop floor 잔존(watch-list로 대부분 닫힘)
    → preflight=open_buys 전부 commit_price 보유(또는 in-flight 없는 cold boot). ⓒ **paper orchestrator gross 배선
    ✅ 완료(2026-06-11, Codex /codex-safety 3R GO)**: `TradingLoop._portfolio_state`가 `_gross_exposure_krw()`(managed
    `_positions` + go-flat 실패 `_unmanaged_inventory` naked 재고, `_gross_price` market-value fallback) 주입 → 섀도우도
    라이브와 동일 cap 집행. Codex가 적발한 fail-open(go-flat 실패 naked 재고 누락→cap 우회, faulted fill_price=nan→
    `NaN>cap` 침묵 무력화) 수정=`snapshot.price`(finite>0 보장) cost+qty≥1 가드. 신규 4테스트, 2883 passed. 데이터=
    paper 양성경로(상승장) 실제 분포 누적 후 대표님 cap 숫자 확정.

### 측정 라벨만 (행동 무영향)
- [ ] **RG-M3** 시장 regime **state 라벨** — KospiRegime(현 price/ma20/20d 숫자)을 BULL/SIDEWAYS/BEAR 3-state 라벨로
  (trend+breadth). PANIC은 VKOSPI 소스 부재(§스캔 VKOSPI)로 보류. report metadata만, 진입 게이트 미연결.

### 측정 통과 후 게이트 (⛔ 지금 켜기 금지 — improvement_loop DSR/PBO/≥2 disjoint cohort 통과 필수)
- [ ] **RG-G1** `kospi_trend_ok` opt-out/exposure-router — RG-M1 regime별 edge 통과 cohort 한정. quality_swing_design.md
  종목추세게이트 대체 연결. no-op subtractive opt-out scaffold부터·attended 점화. (두 Codex 토론: "scaffold도 측정 전이면 금지" → 측정 게이트 뒤로 확정)
- [ ] **RG-G2** **QUALITY_DEFENSIVE** archetype — VALUE_PULLBACK_COHORT(quality_reversal_cohort.py) 측정 통과 후 진입
  토큰화(현 soft tag→archetype). low-vol/배당/quality 방어 슬롯. (Codex: "BLUECHIP"보다 변동성·재무안정·유동성 본질)
- [ ] **RG-G3** mean-reversion **regime 제한** — STOCK_TREND_*×archetype forward edge 측정 후 range 전용 게이팅(현
  oversold=MA200 위 dip만, tail_reversion=tag-only).
- [ ] **RG-G4** sector/factor **집중 cap** — 측정 report 먼저 → 고정 hard concentration cap(alpha cap 아님). PortfolioState에
  sector/factor group 필드 신규. sector_rs·factor_momentum 재사용. (현재 MAX_POSITIONS 개수 cap만)
- [ ] **RG-G5** **volatility targeting** live sizing — closed-trade 누적 후 동적 atr_mult/risk fraction(현 ATR fixed-R, DEFER).
  Kelly는 full 금지·0.25 cap 또는 drawdown-scaled(Codex). 아래 아이디어큐 Kelly·vol 항목 통합.

### 별도 측정 트랙 (완전 신규·KR 현실 검증 필수)
- [ ] **RG-X1** 인버스 ETF 전략 — KODEX 인버스 등 long 매수로 하락장 노출(공매도 불가 KR 우회). ⚠️daily-reset·콘탱고·
  괴리·비용 = **별도 ETF universe+측정 트랙으로 분리**(현 schema 토큰 없음, candidate_schema 미등재). +EV 실증 전 진입
  금지 — 두 Codex 모두 "새 손실 경로 가능" 경고. 완전 신규.

---

## 트랙 A 잔여 — v3_discord (스캔/분석/브리핑)

> ✅ 완료분(archive §트랙 A): A-1 데이터 배선 전체·A-0 specialist 결선·A-2-2~4 일봉 디텍터(VCP/Oversold/Gapdown)·A-3-0 봇 상주·A-3-6 /scan 재스캔 일부.

- [ ] **A-2-5** L4 SPECIALIST: ORB / VWAP Reclaim (intraday — 분봉 provider 의존)
- [ ] **A-2-6** L5 Confluence 메타(specialist cross-validation → family_score_aggregator)
- [~] **A-2-7** DART/BOK soft context 어댑터(Naver 뉴스 velocity ✅ 라이브 완료. **잔여**: DART 재무·BOK 매크로 2종)
- [ ] **A-2-8** family score 가중 **calibration**(reject_tracker forward verdict 누적 후, 매직넘버 금지·원칙 G)
- ⚠️ 각 specialist fixture 50건+(정상/경계/이상)가 코드보다 비쌈 — 작업량에 fixture 포함
- [ ] **A-3 브리핑 시스템** (현재 embed formatter만. 7섹션·`CandidateBrief` 없음):
  - [ ] A-3-1 `common/contracts/candidate_brief.py` 신설(seam=common이어야 양쪽 import, to_dict/from_dict)
  - [ ] A-3-2 brief_writer(`shared/candidates/briefs/*.json` atomic, candidate_writer 통합/분리 결정)
  - [ ] A-3-3 7섹션 고정 양식(판단/선정근거/진입조건/무효화조건/주요리스크/데이터품질/다음관찰)
  - [ ] A-3-4 채널별 포맷터(Discord embed / Telegram / dashboard 동일 brief)
  - [ ] A-3-5 `/scan` 커맨드 brief 소비 확장(현재 읽기만)
- [ ] **A-4 Discord 명령어 이관** (V2 ~75 cog → V3 `/scan` 1개뿐. 02 감사 §4 MISSING·aibrain `AB-0005`(T7 운영표면) PHASES 분해. 프로세스 경계: 분석/가시성=v3_discord OK / trade-control[xbuy·xsell·autoexec·kill·buy·pos·tpanel·monitor]=v3_trader gated **제외**. 전부 read-only UX·측정후가중 무관):
  - [ ] A-4-1 워치리스트/funnel 조회(`/journal`·`/watchlist`) — thesis_store/tracker funnel(watching→ready→retired·days_tracked·score_history) read-only 노출. 쓰기(add/remove)는 thesis scanner-private라 제외. 데이터 이미 존재(`thesis_store.py`)=이식 최용이 [MED]
  - [ ] A-4-2 성과/손익/리스크 가시성(`/perf`·`/pnl`·`/health`·`/risk`) — `shared/state/dashboard.json`+`shared/logs/*.jsonl` tail, `dashboard/state_reader.py` 재사용. ⚠️STAGE1 paper 점화 후라야 데이터 채워짐(점화 전 빈 상태 정직표시) [MED]
  - [ ] A-4-3 종목 차트 이미지(`/chart`) — KIS read-only 시세·`daily_bar` OHLCV+MA(20/50/200)+RSI PNG. mplfinance 차팅 레이어만 신규(데이터는 있음) [MED]
  - [ ] A-4-4 종목 뉴스/공시(`/news`·`/disclosure`) — `naver_news.py`·`dart_client.py` per-ticker wrapper(KR 한정, US 애그리게이터·FinBERT 부재) [LOW]
  - [ ] A-4-5 예약 브리핑 채널 분배(V2 `BRIEFING_SCHEDULE` 17타이머·`_route_channel` 대체) — 08:00 kr_preopen·15:30 kr_close·16:00 daily_pnl 시각별 채널 push. **A-3 양식 완료 선행**. launchd/봇타이머 [MED]
  - [ ] A-4-6 MTF/비교/딥분석(`/mtf`·`/compare`·`/d`) — ⚠️통합 분석엔진 부재+단일100점 anti-pattern·측정후가중 충돌 회피 설계 선행 = **대기** [LOW]

---

## 트랙 B 잔여 — v3_trader (매매/텔레그램/운영)

> B-1 매매 점화 = §게이트 0. ✅ B-3-1 crypto 대시보드 커밋(`caa4beb`) → archive.

- [ ] **B-2 텔레그램 알림** (현재 인테이크 `notify_load_report` 1곳뿐, 라이브 루프 이벤트 알림 전무):
  - [ ] B-2-1 알림 발화 정책 확정((a)상태변화시만 (b)hourly digest (c)ARMED 임박 — calm=조용=정상). **발화 대상 후보: 후보 갱신·진입·체결·청산 + 포지션 상태 변동(스톱 raise·breakeven 이동·scale-out·EXTEND/PROMOTE)**(대표님 2026-06-11)
  - [ ] B-2-2 체결/청산/진입 알림(order_loop fill/exit 이벤트 → 텔레그램, 토큰 로깅 금지 유지)
  - [ ] B-2-3 CRITICAL 경보 라우팅(naked·daily-loss·DATA_STALE·kill-switch flip 즉시)
  - [ ] B-2-4 "마지막 체크 시각" 헬스 표시(봇 생존 확인)
  - [ ] B-2-5 브리핑 채널 연동(A-3 brief를 텔레그램으로)
- [ ] **B-3-2** 라이브 루프 → dashboard_state 실데이터 검증(게이트 0 후)
- [ ] **B-3-3** monitor cycle 명시·문서화(observe 5s / scan 30s 기존 유지)

