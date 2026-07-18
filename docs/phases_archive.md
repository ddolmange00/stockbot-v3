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


---

# aibrain STATUS 커서 아카이브 — 2026-07-02 컨텍스트 다이어트 이관 (verbatim)

> STATUS.md `현재:` 커서에 누적된 완료 블록을 verbatim 이관(원본 = git STATUS.md @ 88e610c 이전).
> 범위: 2026-06-21 engine/ 재구축 트랙 개시문 ~ 2026-06-30 대시보드 후속 + "─ 이하 직전 트랙(뼈대 통합·substrate)" history(2026-06-20).
> 완료 이관 규율(CLAUDE §Phase 3파일 체계)의 STATUS 커서 적용 — 커서는 지금/다음만, 완료 근거는 여기.

현재: **[2026-06-21 engine/ 단일 패키지 재구축 트랙 — discord+trader+common→단일 engine/ 12단계 갈아엎기 (대표님 /loop)]**
대표님 /loop: discord/trader 프로세스 경계 해체 → 단일 `engine/` 12단계 패키지(`shared`=common 흡수)·출력은
`discord/`·`telegram/`·`dashboard/` 분리·**shadow 매매**(실거래 API 키·모의계좌 X·단일 프로세스)·라이브=env 키 교체
+ENABLE_TRADING 플립(구조 불변). 작업 단위=engine 하위폴더 1개/루프(자료조사→구현계획→이동·보완→Codex+자체 검수
[order-path 최상]→pytest 회귀 0+ruff→완료보고서→커밋). **Stage 0 매니페스트 완료·승인**(`flow/MIGRATION.md` SSOT:
248파일 전수분류[4 병렬 에이전트 각 1차 Read]·**진짜중복 0·제거대상 0**["산으로 감"=배치 무질서, 삭제 아닌 재배치]·
미배선 substrate 4종 유지[portfolio_allocator·trade_journal_cohort·trade_journal·thesis_cohort, 제거 금지]·이동충격
핫스팟 models80/specialists77/datasources46). 결정 LOCKED: D1 flow_signals 신설·D3 overhead/limit_up 02잔류·D7
datasources→01/providers·D11 order_loop 분해=attended 후순위(나중에 제대로 처리). **Stage 1 `shared` 완료**(통째
이동 `git mv common engine/shared`·259 .py import 재배선·잔여 common 0·pytest 4323 회귀 0·ruff clean·import smoke OK·
prompt-drift/manifest 무결성 OK; Codex 적대검수 clean+부수 4건[Makefile·test_shadow_default·test_aibrain_state 정정,
validate_state regex+manifest re-bless=owner T1 deferred·MIGRATION §5]). shared는 cross-dep+516소비처라 통째=1유닛(예외).
**engine/ 패키지명=숫자 제거 결정**(대표님 2026-06-22: Python 숫자시작 패키지 import 불가[검증]→clean name:
discovery·signals·market_context·ranking·boundary·activation·risk·entry·position·exit_attribution·measurement·
orchestration; flow/ 문서 폴더는 01~12 유지·MIGRATION §1.5 매핑표). **Stage 2 `discovery/gates` 완료**(scanner/gates
4모듈 byte-identical·7 소비처 재배선·Codex clean). **`discovery/classify` 완료**(candidate_type_classifier 이동 +
보완[INTRADAY_VWAP 분기 vwap>0 가드=div-by-zero 차단·crash→skip·valid 불변]+신규테스트 → pytest **4324**·Codex clean).
가중/임계 동결[원칙 G]. **`discovery/providers` 완료**(scanner/datasources 20파일 rename→providers·41 재배선·Codex
이동 clean·4324 회귀 0·gates/universe_filter 과도기 ref 해소). ⚠️**Codex 배치 스캔이 데이터무결성 MAJOR 3건 적출**
(부분시장 KOSDAQ 빈응답 계약위반: krx_bar #1·krx_breadth #2[verified]·live_providers sector #3 → KOSPI-only가 KR-wide
둔갑·cohort 오염). **데이터무결성 보완 완료**(맹신 금지 2단계 검증): **#2 krx_breadth·#3 sector_rs(live_providers)
수정**(per-submarket/market non-empty→None·회귀테스트 3·Codex 재검 clean·#3 valid SectorClassRow 충실화)·**#1 krx_bar
=owner 정책결정**(REVERT — 실제 위험이나 계약부재+기존 test KOSDAQ={} 의존+universe 실패정책[fail-loud vs degraded]
=owner 판단·MIGRATION §5b). pytest **4327**(4324+3). **`discovery/orchestration` 완료**(scan_orchestrator 650줄+
provider_bundle+live_providers byte-identical 이동·Codex 이동 clean·순환 0; Codex C[ScanReport count vs writer
quarantine backfill 불일치·LOW]=05 candidate_writer 이동 시 수정·§5b). **⇒ discovery stage 완료**(gates·classify·
providers·orchestration ✅; 잔여 #1 krx_bar owner·C count 05). **02 signals 진입**: `signals/factors` 완료
(rs_rating·factor_momentum byte-identical R100·engine/signals 패키지 정착·Codex clean[lookahead/div0/NaN 가드 확인]·
4327 회귀 0). **`signals/flow_signals` 완료**(8 KR 수급/microstructure byte-identical R100·Codex 이동 clean; Codex
credit_balance lookahead 적출=`kis_credit_provider` FID_INPUT_DATE_1="" 파서 date-cap 부재·conditional MEDIUM·라이브
정상·**§5b D deferred**·이 unit 무관). **`signals/fundamentals` 완료**(piotroski·sue_pead·dart_disclosure byte-identical
R100·Codex 이동 clean; Codex E[SUE stale-EPS]·F[DART as_of=완료봉→주말 hard-risk 공시 fail-open·**설계결정 owner**]=인접
모듈·**§5b 추적**·이동 무관). **⚠️§5b backlog 5건 누적**(전부 providers/scan_runner/05 data-pipeline·이동과 무관 pre-existing:
#1 krx_bar owner·C count 05·D credit lookahead·E SUE stale·F DART as-of risk) → providers stage 후 **data-pipeline 하드닝
패스** 권고(owner 판단·F는 risk-relevant). **`signals/event` 완료**(news_velocity byte-identical R100·Codex clean).
**`signals/enrich` 완료**(signal_enrichment 패키지 6서브+enrich_runner R100·Codex clean·re-export 73 보존; ⚠️breadth
[03 소속] transitional 동거→03 market_context서 engine/market_context로 재이관·MIGRATION 03 노트). **`signals/route` 완료**
(engine_router·specialist_runner R100·Codex 이동 clean·패키지-import 처리). **`signals/indicator_feed` 완료**(첫 v3_trader
이동·kis_indicator_feed R100·**Codex /codex-safety clean**). **`signals/specialists` 완료**(최대 유닛 45파일 R100·Codex
이동 clean·순환 0; Codex **I lookahead 적출**=6 디텍터[head_shoulders_top·triple_bottom·symmetrical_triangle·price_channel·
descending_triangle·vcp]가 최신봉을 pivot 확정∧breakout 동시사용=circular leak·repro+precedent[double_top/rectangle은
base[:-1]] 검증). **⇒ 02 signals stage 완료**(8 하위폴더 ✅). **lookahead 보완 I 완료**(6 디텍터 구조 확정을 base[:-1]/
bars[:-1]로 정렬·최신봉=breakout 트리거만; Codex 2R 검증=R1 pivot 6 정확·repro 무효화→잔여 leak 2건[price_channel
containment·vcp base_vols] 적발→R2 수정; 회귀테스트 2[head_shoulders·triple_bottom]·**pytest 4329**). **03 market_context
진입**: `breadth 재이관 완료`(engine/signals/enrich/breadth → engine/market_context/breadth·R100·Codex clean·enrich __init__
re-export market_context로 repoint·engine/market_context 패키지 정착). **market_breadth ✅**(scanner→market_context·R100·
breadth 과도기 ref 해소·Codex clean). **sector_rs ✅**(scanner→market_context·R100·소비처 3+test[live_providers·krx_sector·
enrich/momentum]·cross-stage engine→engine forward dep 정상·Codex clean). **theme_cluster ✅**(scanner→market_context·R100·
measure-first substrate[P8-2 dangling by design]·substrate inventory 경로 갱신·count pin 불변·Codex 코드 clean). **market_context_builder ✅**
(scanner/pipeline→market_context flat·R100·소비처 2[scan_orchestrator·test]·자기 import 이미 engine.*·순환 없음[TYPE_CHECKING]·Codex clean). **kospi_regime ✅**
(v3_trader/activation→market_context·R100·**첫 v3_trader→engine 이동**·소비처 5[kospi_regime_feed:25 + 4 test]·order_loop/observe_loop **무변경**[regime=report
LABEL only·activation gate 아님]·/codex-safety[xhigh] clean·StrEnum 값 byte-identical·lookahead 없음). **kospi_regime_feed ✅**
(v3_trader/execution→market_context·R100 SHA-256·소비처 3[order_loop:108·observe_loop:81 import-only·test]·자기 import kis_client/kis_index_records
=engine→v3_trader 과도기 backward ref[순환 0 검증]·/codex-safety[xhigh] clean). **kis_index_records ✅**(v3_trader/execution→market_context·
R100 SHA-256·소비처 2[kospi_regime_feed:32·test]·kospi_regime_feed 과도기 ref **engine→engine 해소**·자기 import kis_order_records._to_float
과도기 유지[순환 0]·Codex clean·계약 가드[빈 output2→[]·OHLC 양수·날짜 오름차순·lookahead b.date<td]). **⇒ 03 market_context stage 종료(8/8).**
**04 ranking 진입**(engine/ranking/·flat·신설). **family_score_aggregator ✅**(scanner/pipeline→engine/ranking·R100·engine/ranking 패키지
신설[빈 __init__]·소비처 2[candidate_ranker:27·test]·자기 import scanner.models 과도기·순환 0·Codex 이동 clean; Codex B 2건=이동 무관 latent→
§5b[H None-vote 재확인·J aggregate 0-100 self-validate 부재]·byte-identity 우선 보류). **candidate_ranker ✅**(scanner 핵심 랭킹기·
scanner/pipeline→engine/ranking·R100 SHA 동일·239줄·소비처 3[scan_orchestrator:66·test·verdict_runner:51]·순환 import 0[3 backward ref
activation_policy/models/quality_reversal_cohort=docstring 언급만]·family={} 동결 유지[정렬=(-context_score,symbol)·aggregate emit-only]·
Codex clean·§5b-H 무접촉). **activation_policy ✅**(scanner→engine/ranking·R100 SHA-256·소비처 3[candidate_ranker:26·test_activation_policy·
test_shadow_default]·candidate_ranker 과도기 ref engine→engine 해소·순환 0·Codex clean). **⇒ 04/ranking work-unit 완료(3 ✅).**
**04/thesis 진행**: **thesis_store ✅**(scanner→engine/ranking·R100 SHA·소비처 12 재배선[scan_orchestrator·ops·scan_runner·candidate_writer·
thesis_cohort·thesis_tracker + 6 test]·순환 0·Codex 이동 clean; B-1 MAJOR=load() corrupt-file 예외 정규화 누락[JSONDecodeError만]→**§5b-K**·
byte-identity 우선 기각). **thesis_tracker ✅**(scanner→engine/ranking·R100 blob SHA·소비처 2[scan_orchestrator:76·test]·내부 import 둘 다
engine.*[thesis_store·candidate_schema]·과도기 ref 0·순환 0·lookahead 없음·Codex clean). **thesis_classifier ✅**(scanner/pipeline→engine/ranking·
R100 SHA·소비처 2[candidate_writer:27·test]·내부 import 둘 다 engine.*[candidate_schema·kr_tick]·순환 0·geometry 가드[_first_finite·entry>stop·
target>entry]·order-path 소비 없음·Codex clean). **⇒ 04/thesis work-unit 완료(3 ✅).** **quality_reversal_cohort ✅**(scanner→engine/ranking·
R100 blob SHA·소비처 3[candidate_ranker:28·test 2]·candidate_ranker 과도기 ref **engine→engine 해소**[잔여=scanner.models만]·내부 import 전부
engine.signals.*·순환 0·family inert·Codex clean). **⇒ 04 ranking_scenario stage 종료(04/ranking·04/thesis·04/cohorts 3 work-unit ✅).**
**05 boundary stage 종료**(engine/boundary 신설): **candidate_writer ✅** — ①이동 R100 byte-identical(`9d2c0f9`·소비처 2 재배선·scanner.models 과도기)
②**§5b-C fix**(write_candidate_file→`CandidateWriteResult(path, written_count)`·orchestrator candidate_count=written_count[파일 기록 수 truthful]·
회귀테스트 2·**baseline 4329→4331**·Codex A/B clean). **§5b-C 해소**. ⚠️**§5b-C2 신규 deferred**(Codex 채택·맹신 금지 ①사실검증: reject
UniverseBaseline.accepted_count/RANK_QUOTA[ranked[top_n:]]도 실제 written set 기준이어야=accepted_hit_rate 분모/분류 왜곡[verdict_runner:364]·
내 "reorder 불가" 오판 정정[market_breadth:404<write:430→reject를 write 後 재배치 feasible]·근본=writer accepted_symbols 노출=measure-integrity
재설계·focused/owner). **baseline pytest = 4331**.
**06 activation 진입**(engine/activation 신설). **06/candidate_loader 패키지 이동 ✅**(trader/candidate_loader{loader,models,__init__}
통째→engine/activation/candidate_loader·models R100·소비처 6 재배선[observe_loop:1065-1066 lazy import·main:33·alerts:31·test 2]·
/codex-safety[xhigh] clean·순환 0; ⏳candidate_state reducer+observe_loop CandidateReloader 이관[위치결합]=byte-identity 초과 별도 슬라이스 보류).
**06/activation ✅**(trader/activation 6파일 통째→engine/activation/activation·전부 R100·order-path 소비처[order_loop:94-95·observe_loop:66-70·
entry_decider:45·orchestrator:50-51] import-only·로직 0·rvol_band→v3_trader.adaptive 과도기 backward ref[순환 0]·/codex-safety[xhigh] clean·
게이트 계약 보존[unwired→pending·RVOL 경계 불변]). **06/watch ✅**(trader/watch 6파일 통째→engine/activation/watch·engine_lens/invalidation/
models R100·order-path[order_loop:178·observe_loop:117-119·orchestrator·observe_scheduler] import-only·watch→v3_trader.entry/feed 과도기 backward
ref[순환 0·역참조 없음·dashboard_state=주석만]·/codex-safety[xhigh] clean·invalidation veto 위치 불변[order_loop:1974 sizing 전]). **⇒ 06
activation_watch stage 종료(candidate_loader·activation·watch 3 ✅).** **07 risk 진입**(engine/risk·flat 채택[07 충돌-free·risk/risk 회피]).
**07/risk ✅**(trader/risk 5모듈 flat→engine/risk·4 byte-identical+risk_engine intra-import·order-path[order_loop:135-139·entry_decider·orchestrator]
import-only·risk_score_tracker→v3_trader.adaptive 과도기[순환 0]·**/codex-safety+/codex-redteam[xhigh] clean**: hard-block 체인 순서 보존·
kill_switch fail-safe[missing=false·unreadable=true]·trading_arm MAX_ARM_MINUTES=720·kill_switch 파일경로 무손상; +drift audit 적출
.claude/commands/codex-safety.md kill_switch 경로 engine/risk 갱신[test 강제]). **07/sizing ✅**(risk_sizer trader/position→engine/risk·R100 SHA256·★D14·
order-path[order_loop:144·entry_decider·orchestrator·observe_loop·position __init__ re-export] import-only·SL↔수량 역비례+1R 고정·tier 경계 불변·
/codex-safety clean). **07/capital 진행**: **capital_accounting ✅**(trader/runtime→engine/risk·byte-identical cmp_exit=0·gross SSOT·
order_loop:145 import-only·feed.models/position_store 과도기 backward ref[순환 0]·/codex-safety clean·14 passed). **portfolio_allocator ✅**
(engine.shared.quant→engine/risk·engine-내·R100 SHA-256 cmp_exit=0·measure-first substrate·소비처 test만·risk_metrics/slippage 잔류[forward dep]·
순환 0·계약 fail-loud[0예산→0cap·dup/ADV0/NaN→ValueError]·Codex clean·20 passed). **⇒ 07 risk_allocation stage 종료(risk·sizing·capital 3 ✅).**
**08 entry_execution 진입**(engine/entry 신설). **08/entry ✅**(trader/entry 패키지 통째→engine/entry·entry_decider R100·로직 byte-identical·
order-path[order_loop:109·observe_loop:75·orchestrator·observe_scheduler] import-only·entry_decider 의존 전부 engine.*[과도기 0]·**watch
과도기 ref engine→engine 해소**·순환 0·/codex-safety+/codex-redteam: migration clean·B-1 MAJOR=**§5b-L**[entry_decider:185 trigger fail-open·
pre-existing·현 Watcher enum→unreachable·order-path fail-open MAJOR·권고 fail-closed]). **08/execution 진행**(파일별·bases-first→engine/entry/execution/
sub-package): **paper_broker ✅**(R100·base·engine.shared.*만·25 소비처[order_loop:125·execution 형제 10·__init__ re-export] import-only·구경로 잔여 0·
/codex-safety+/codex-redteam A/B clean; #2/#3/#4 입력검증 갭[음수 limit/fill·float qty·과대 slippage]=pre-existing byte-identical→**§5b-M**·owner 하드닝).
⚠️**execution=20파일**: 11 order-path→engine/entry/execution·**8 KIS read-only stack**(kis_auth/client/config/transport/feed/daily_records/minute_feed/
order_records)=**architecture.md대로 잔류**(engine/shared/kis 승격=discord 라이브피드 배선과 묶어 deferred·선제이동 dangling 금지).
**order_state_machine ✅**(OSM·R100·12 소비처·전이 계약 보존·/codex-safety+/codex-redteam clean). **broker_order_view ✅**(R100 SHA256·base·7 소비처
import-only·/codex-safety+/codex-redteam clean). **order_reconciler ✅**(R100 SHA256·512줄·5 소비처 import-only·PRICE_UNAVAILABLE
fail-closed·divergence blocked-set·naked guard 보존·codex-safety.md 경로 갱신·/codex-safety+/codex-redteam clean). **order_sidecar ✅**(R100 blob·271줄·2 소비처 import-only·kis_paper_broker_view 과도기 backward ref[순환 0]·/codex-safety+/codex-redteam clean). **protective_order_manager ✅**(R100 SHA256·348줄·미배선[test만]·Codex 이동 clean·B-1 check_all staleness→§5b-N). **entry_gate ✅**(R100 SHA256·76줄·자기완결·4 소비처 import-only·naked 차단 합집합 보존·/codex-safety+/codex-redteam clean). **position_ownership ✅**(R100 hash·76줄·5 소비처 import-only·kis_order_records 과도기[shim·순환 0]·/codex-safety+/codex-redteam clean). **kis_order_view ✅**(R100 SHA·test만·순환 0·Codex clean). **kis_paper_broker_view ✅**(R100·order_sidecar 과도기 ref engine→engine 해소·순환 0·green·/codex-safety+/codex-redteam[xhigh] clean·CRITICAL/MAJOR 0·byte-identity 확정[old/new blob 동일·diff exit0]·순환·re-export·exit-view 행위 불변 검증; MINOR=문서 stale ref 2건[AGENTS.md:149·module_map.md:134 구경로]→migration-end 일괄). **kis_order_client ✅**(R100·gated submit·소비처 4 재배선[order_loop:124+test 3]·kis_auth/config/transport 과도기 backward ref[engine→v3_trader·순환 0]·codex-safety.md+kis_client/__init__ docstring 경로 갱신·/codex-safety+/codex-redteam[xhigh] clean·CRITICAL/MAJOR 0·byte-identity 확정[blob 동일]·게이트 불변[env!=paper·enable_trading·매호출 재검사]·tick[buy↓sell↑]·no-retry·fail-closed 보존).
**⇒ 08/execution sub-package 종료(11 order-path 모듈 ✅·8 KIS read-only stack 잔류=architecture.md·engine/shared/kis 승격 deferred).
**08/assembly ✅**(trader/loop/{position_factory,signals_assembler}→engine/entry/assembly/·R100·소비처 4 재배선[orchestrator·order_loop:135·observe_loop·test]·position.models/feed.models 과도기 backward ref[순환 0]·/codex-safety+/codex-redteam[xhigh] clean·build_position W1/W2/typed-reject 불변·signals W3 보존·pytest 4331; ⚠️validate_state.py:81 PATH_IMPACT regex position_factory 경로 stale→owner T1 거버넌스 regex 일괄·docs stale→migration-end).
**09 position_management 진입**(engine/position 신설). **09/position ✅**(`b3a1a10`·trader/position/{models,position_manager,stop_manager,take_profit_manager,time_stop}→engine/position·git mv 패키지 통째·5파일 **R100 byte-identical**[import 경로/정렬만·AST-without-imports 항등 Codex 독립확인]·소비처 6 재배선[order_loop·orchestrator·position_store·position_factory·event_logs·dashboard_producer] import-only+test 12·**08/assembly 과도기 ref engine→engine 해소**[position_factory→position.models]·순환 0[engine.shared/risk/contracts 미참조]·불변식 보존[롱 stop raise-only·보호stop 우선·scale-out floor→HOLD·time_stop INITIAL_RISK-only+MFE 게이트·fail-loud]·pytest **4331** 회귀 0·ruff clean·import smoke OK·**/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]**; relocation byte-identity 증명→deep-review 생략[prior relocation 선례]·잔여 stale ref=validate_state.py:79 주석·docs/module_map·phases_archive→migration-end/owner T1). **09/position_store ✅**(`8f98380`·trader/runtime/position_store→engine/position·git mv 단일파일·**R100 SHA-256 byte-identical·편집 0**[self-ref 없음·engine.position.models 이미 engine·Holding 과도기 backward ref]·소비처 6 재배선[capital_accounting·order_loop+test 4] import-only·**★07/capital 과도기 ref engine→engine 해소**·순환 0[capital_accounting→engine.position.__init__→engine.risk.risk_sizer deadlock 없음·risk/__init__ 빈·import smoke green·Codex trace]·durable-state 계약 보존[RuntimeStateStore fail-loud vs cold-boot·build_rehydrate_plan 6버킷 fail-closed]·drift codex-safety.md 경로 갱신[test_prompt_drift 강제]·pytest **4331** 회귀 0·ruff clean·**/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]**; 부수 b3a1a10 test 7파일 I001 ruff 정정[직전 ruff 범위 tests/ 누락 미스]). **⇒ 09 position_management stage 종료(position·position_store 2 ✅).** **11 measurement_promotion 진입**(engine/measurement 신설). **11/reject_tracker ✅**(`1b94ae4`·scanner/reject_tracker/* 17파일→engine/measurement/reject_tracker·git mv 패키지 통째 18파일·**전부 import-only**[AST-without-imports 항등 Codex 독립확인·models·signal_unit_registry 순수 rename·나머지 경로/정렬만]·측정 무결성[verdict·forward·cohort·stratified·FDR·look-ahead] 로직 무변경·소비처 재배선[scan_orchestrator ★engine→engine·scan_runner·thesis_cohort·run_eod_verdict+test 17]·과도기 backward ref 1건[improvement_loop:907 deferred 함수내부 historical_replay=미래 11/cohort·순환 0]·순환 0·git ls-files로 worktree 무접촉·pytest **4331** 회귀 0·touched-set ruff clean·**Codex 적대검수 clean[측정 무결성 0]**·__init__ stale 주석 정정; 무관 pre-existing scripts/probe_*.py I001 6건 별도). **11/cohort ✅**(`26a2922`·scanner/{thesis_cohort,historical_replay}+trader/{adaptive/dynamic_threshold,audit/event_logs,runtime/observation_history} 5파일→engine/measurement flat·**전부 R100 byte-identical·편집 0**[self-ref 없음]·빈 패키지 2개[adaptive·audit] __init__ git rm·소비처 재배선 import-only[dynamic_threshold 패키지-레벨 `from v3_trader.adaptive import`→engine.measurement.dynamic_threshold=**★risk_score_tracker·rvol_band 과도기 ref engine→engine 해소**·event_logs·observation_history·test 10]·**★improvement_loop:907 deferred historical_replay 과도기 ref engine→engine 해소**·순환 0[measurement/__init__ docstring-only=reject_tracker eager load 없음·smoke green·Codex trace]·git ls-files로 worktree 무접촉·pytest **4331** 회귀 0·touched-set ruff clean·**Codex 적대검수 clean[C/M/m 0]**). **⇒ 11 measurement_promotion stage 종료(reject_tracker·cohort 2 ✅).** **12/orchestration scanner-config 완료**(`0f83c39`·engine/orchestration 신설·engine_registry+scan_profile 2파일 R100 byte-identical·소비처 재배선 import-only[engine.discovery·signals·v3_discord·test 7]·순환 0[__init__ docstring-only]·pytest 4331 회귀 0·Codex clean; **orchestrator.py 연기**=미이동 v3_trader.feed/loop 참조+order-path 인접→feed/loop 후/attended). **출력폴더 dashboard/ 완료**(`1ede7d0`·loop/dashboard_producer→dashboard/·기존 first-party 패키지 합류·R100 byte-identical·소비처 1[orchestrator] import-only·순환 0·pytest 4331 회귀 0·Codex clean). 🚨**출력폴더 telegram/·discord/ 네이밍 충돌 발견(owner 결정 대기)**: pyproject가 discord.py·python-telegram-bot을 의존성 설치(known-first-party 제외)·sys.path[0]=''가 site-packages 앞 → 최상위 `discord/`(v3_discord가 discord.py 실사용=**하드브레이크**)·`telegram/`(python-telegram-bot shadow) 패키지가 설치본을 가린다·dashboard는 안전. **비충돌 이름 필요**(out_discord·notifiers 등). **네이밍 owner 결정 완료(대표님 2026-06-22): 출력폴더=out_telegram·out_discord**(PyPI telegram/discord shadow 회피·dashboard 안전 유지). **out_telegram/ 완료**(`3fcaf9a`·trader/interface/telegram→out_telegram/·alerts R100·interface 제거·pyproject src+first-party 등록·소비처 import-only[order_loop 등]·충돌 해소 확인·pytest 4331 회귀 0·Codex clean). **scanner.models 핫스팟 완료**(`281edde`·v3_discord/scanner/models.py→engine/shared/contracts/scanner_models·매니페스트 "펀넬 DTO shared 합류"·R100 byte-identical·소비처 38 import-only·★다수 과도기 backward ref engine→shared 해소[historical_replay BarData 등]·순환 0·pytest 4331 회귀 0·Codex clean[docstring MINOR 정정]). **feed/models.py(PriceSnapshot) shared 합류 완료**(`dcfffaa`→engine/shared/contracts/feed_models·R100 byte-identical·소비처 17 import-only[order_loop·observe_loop·orchestrator·kis_feed·capital_accounting·watch·signals_assembler]·과도기 backward ref 다수 해소·replay_feed/feed/__init__ 잔류[매니페스트=models.py만]·capital_accounting docstring 정정[원칙 A]·pytest 4331 회귀 0·Codex clean). **출력폴더 out_discord 완료**(`997e101`·v3_discord/interface/*+scanner/brief_writer→out_discord/·9 R100+3 RM[내부 ref만]·★discord.py shadow 회피 검증[import discord→site-packages·out_discord.ext 오염 0]·소비처 import-only[main.py 잔류·test 5]·pyproject 등록·pytest 4331 회귀 0·Codex clean). **⇒ 출력폴더 3종 완료(dashboard·out_telegram·out_discord).** **★봇-off 자율 relocation 사실상 소진** — 남은 단위 전부 **attended**(order_loop 분해 묶음·실거래 안전 게이트): 08 order_loop 분해[733줄]·10 attribution exit sink 신설·orchestrator[feed/loop 의존]·12/runtime(observe_loop/supervisor+order_loop 12-part)/boot(main.py)·execution/kis read-only 스택(engine/shared/kis 승격=discord 라이브피드 배선 묶음). **→ 자율 루프가 attended 결정 지점 도달**(대표님 봇 가동/attended 착수 결정 필요). 잔여 봇-off 후보=v3_discord/scan_runner·scanner/pipeline(orchestration 인접)·소소한 docs migration-end.

**[2026-06-23 attended 착수 — 대표님 "1번 진행하자" = 08 order_loop 분해]**: order_tick 733줄 god-function을 4-phase verbatim 추출(byte-identity·order-path 최상·tail-first ENTRY→ASSESS→PROTECT→SYNC). **step1 ENTRY ✅**(`2a3eb47`·G 진입게이트+H 진입제출 루프+RG-M2 gross 관측→`_tick_entry(...)->EntryPhaseResult`·헬퍼 파라미터명=로컬명이라 본문 char-identical[HEAD 2744-2877 vs 헬퍼 Codex 직접비교 "134 lines identical True"]·managed/ledger 동일 참조[in-tick ledger.open_buys 성장·MAX_POSITIONS·RG-M2 gross cap 단조성 지속]·5 출력 unpack→REPORT 무변경·early-return 0·CX-2 순서 보존[protect→MTM→kill→holiday→entry→REPORT]·GrossExposure import·order_tick 734→618줄·pytest **4331** 회귀 0·ruff clean·**/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0·보조 Newton/Hegel clean]**). **step2 ASSESS ✅**(`acdecf8`·MTM mark-to-market+daily-loss alert/gate-inert+C8 equity-stale+A3 cumulative drawdown+G-0 kill-vs-resting+B-1-6 holiday→`_tick_assess(...)->AssessPhaseResult`·verbatim 본문 SHA-256 동일[Codex 확인]·**session_open 입력↔출력**[holiday flip→return→rebind→entry/report]·ledger 동일 참조[peak_equity·*_alerted 변형 지속]·7 출력 unpack→ENTRY/REPORT 동일·CX-2 순서 보존·order_tick 618→474줄·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]). **step3 PROTECT ✅**(`aec5d4e`·F manage+execute[_manage_position per managed·합성스톱·보호 SELL·_stale_protection backstop]·deferred/unknown escalation·last_price/staleness prune→`_tick_protect(...)->ProtectPhaseResult`·verbatim 본문 SHA-256 동일[Codex raw_equal True·112줄]·**managed in-place 변형 보존**[동일 dict 참조·_manage_position Position 교체·FULL_EXIT는 deferred SELL만·pop은 다음 틱 _apply_exit_fills·F 루프 list(managed.items()) snapshot 불변]·보호 SELL 제출 횟수/시퀀스 불변·ledger 참조[last_price/staleness/*_ticks 변형 지속]·2 출력 unpack[manage_evals·exit_submissions]→REPORT·CX-2 순서 보존·order_tick 474→371줄·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M 0·MINOR docstring 정정]). **step4 SYNC ✅(분해 완료)**(`3f618b6`·daily-reset·A auth·B balance·C ownership·E snapshot/poll budget·D reconcile·D' build/grow fill·D'' apply exit·working-sets·naked·prune intents→`_tick_sync(...)->SyncPhaseResult`[16 출력]·verbatim 본문/preamble/post-SYNC tail **3구간 SHA-256 동일**[Codex 직접확인]·**16 출력 재주입 1:1**·account_equity 입력↔출력[live_equity overwrite→rebind→assess/entry]·managed/ledger 동일 참조[D' build·D'' apply·daily-reset·prune intents 변형 후속 phase 지속]·**fail-loud 보존**[_tick_sync/order_tick AST try-block 0=auth KisAuthError·balance BalanceParseError·exit_context 예외 헬퍼→order_tick 전파·durable save는 order_tick 반환 後에만]·AccountCash import·order_tick 371→198줄·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0·서브에이전트 적대검토 일치]). **⇒⇒ flow/08 order_tick god-function(733줄) 4-phase composition 분해 완료**(_tick_sync·_tick_protect·_tick_assess·_tick_entry·order_tick **734→198줄**·동작 1bit 불변·각 단계 SHA-256 byte-identity+Codex 검증). **다음 attended**: 10/attribution exit sink 신설(order_loop fill 경로 emit·flow/10 plan e123717·학습루프 물리 배선)·12/runtime(observe_loop/supervisor+order_loop 시간축 12-part·order_loop의 engine/ 이관)·orchestrator·12/boot. 또는 대표님 봇 가동 결정. 잔여 backward ref: historical_replay→scanner.models(미래)·dynamic_threshold 소비처 등 docs prose→migration-end. **AB-0008**(PM Allocator)·**AB-0009**(확신도×과열도 진입 매트릭스+단타/스윙 차별화)=봇 가동 시 배선.

**[2026-06-23 attended 설계 — Multi-Sleeve Book 아키텍처 (대표님 토론 → Phase 1 이론설계 완료)]**: 대표님
아이디어 = 스캔 후보를 **단타/스윙 독립 sleeve(팀)**에 전달, 각자 독립 매매·독립 데이터 축적, 수익 단타→스윙
승격. 자료조사(LEAN·nautilus·pod-shop, agent-reach github/web)로 **production 표준 검증** = 대표님 모델이
LEAN Algorithm Framework(공유 universe→독립 alpha→portfolio construction→global risk)+nautilus
NETTING `{instrument}-{strategy}` (종목×sleeve 포지션 키잉)과 독립 수렴. **철학 정정(대표님 지적)**: 옛
measure-first(관찰-전용·off 묵힘) **폐기** → 뼈대 트랙대로 **theory-complete + 실매매경로 배선**, 봇 가동 후
**스치값만** 실데이터 튜닝(research prior 시작·0/off 금지). **owner 결정 2개 확정**: (a)**동적 메타-배분기**
(risk-parity 베이스 + ¼-Kelly 엣지틸트 + 레짐 조건화 + 드로다운 즉시회수·일 리밸런스·bounded) (b)**종목충돌
= 공존 + 글로벌 종목 cap**((종목×sleeve) 별개 포지션, 거버너가 종목별 합산 노출 상한). **설계문서 SSOT
신설**: `flow/MULTI_SLEEVE_BOOK.md`(9 불변식·아키텍처·2결정 메커니즘·substrate 매핑·구현 순서·잔여리스크·
출처). **AB-0009 확장 연결**(multi-sleeve book=상위 SSOT, entry_matrix_policy.md=진입-측 슬롯). 합의된
규율: 진입문턱=쓰레기 거르기만(soft-gate)·진입=계획 분할(tranche_plan anti-martingale 1R)·관리=매 틱 재평가
+ratchet 기준선(latch 금지)·무효화=확인기반 4조건(사전규칙·사이즈↓·재난 backstop·측정)·승격=비대칭(승자만,
패자 라벨갈이 금지)·안전 거버너 글로벌(kill/gross/daily-loss/종목 cap=계좌단위). 코드 무변경(설계·backlog만·
pytest 4331 무영향). **⇒ 다음 세션 = Phase 2 구현**(봇-off 실경로 배선): ①`sleeve_id` 전 경로 관통
②day/swing 스코어링 포크(candidate_ranker.py:229-231 동일복사 `context_score==swing_context_score==
scout_score` 해소) ③portfolio_allocator → sleeve 위 메타-배분기 확장. 그 후 Phase 3(order-path: (종목×sleeve)
원장+KIS reconcile[최난]·tranche 배선·확인무효화·연속재평가 manage·승격) = attended+봇 가동 게이트. 한 세션
=한 작업단위 규율로 Phase 2부터 새 세션.
**[2026-06-23 Phase 2-1 ✅ sleeve_id 관통 — 후보 라우팅 슬라이스 (`a7b752e`)]**: 대표님 "1번"(sleeve_id 관통).
**owner 결정 확정: sleeve_id ≠ style**(별도 position-level 차원=독립 매매팀, style=단일 셋업 힌트). 근거: 공존
§3-b·승격 §4-E가 *같은 종목이 두 sleeve에 독립 존재*를 전제→후보당 단일 style론 구조적으로 깨짐. **scope 경계
정직**: sleeve_id 자연 소비처 거의 전부 Phase 3/order-path(포지션키)·sink(cohort=EntrySnapshot)·단위3(예산) →
단위 1의 봇-off·non-order-path·비-dangling 부분 = **후보→sleeve 라우팅 계약뿐**(style/thesis/scenario 추가 선례
동형). 구현: candidate_schema `SLEEVES` frozenset + `CandidateItem.eligible_sleeves`(optional·byte-stable·집합
계약 fail-loud[non-list/unknown/중복]) · thesis_classifier `_derive_eligible_sleeves`(candidate_types/primary
**union**=style의 SWING-collapse와 달리 둘 다 보존→공존) + ThesisMeta 필드 + SSOT 가드 · candidate_writer 스탬프.
신규 테스트 11(routing 6·schema 5) → **pytest 4342** 회귀 0·ruff clean. **Codex 적대검수 clean**(CRITICAL/MAJOR
0; MINOR[중복 sleeve 허용] 채택→파서 fail-loud, NIT[module_map drift]=구경로 stale row→migration-end 연기).
trade-inert 독립 grep 검증(order-path/ranker 누수 0).
**[2026-06-23 Phase 2-② 스코어링 포크 — 설계 SOP 풀루프 완료(코드0·구현 S0 다음 세션)]**: owner 결정=①차별화
입력 파이프라인 신설 ②**이론 prior로 채움**(데이터 안쌓고 설계하며 "데이터 채운다"는 논리모순 회피→논문/실코드 근거
이론값+섀도우 사후검증·"대충 아닌 제대로"). **자료조사 3종**(V3 내부 신호 인벤토리 day/swing 분류·GPT Pro codex 방법론
[factor edge·부호반전·정규화·가중·KR caveat]·qlib/alphalens 실코드·맹신금지 검증 agent 9/9[codex Choi-Choi-Kang
1211.6517 환각 적출+KR reversal 우세 보정점]). **설계 SSOT=`flow/04_ranking_scenario/plan/day_swing_scoring.md`**.
**박사토론 5렌즈(wf_3c069c20)·Codex 2라운드(thread 019ef292) 모두 REFINE→v3 확정**: family_scores 통로 비구현
(frozen 8필드·max·음수소멸)→**신규 SpecialistVote.raw_factors 채널**·per-factor IC substrate 부재→**측정순서 역전
(snapshot 먼저)**·None vs score float 0-100 계약충돌(score 0-100 유지·None은 측정 snapshot만)·"안정 universe"가 ranker에
실재無(rank()=scout survivor만)→**factor별 universe scope(clean_ohlcv/scout_survivors/intraday_top_cap·DAY는
intraday_top_cap 내부rank)**·cardinal 22수치=과적합→**equal-within-family+부호/카테고리만 prior**·KR momentum↓
reversion↑ 2-prior pre-register·OBI 강등(static≠OFI)·외인기관 수급 분리.
**[Phase 2-② S0 측정 snapshot ✅ 완료 (`262f152`)]**: `engine/measurement/factor_snapshot.py`
FactorSnapshot(full ranked·top_n 절단 전·byte-identical·trade-inert·측정 전용) + scan_orchestrator
`factor_snapshot_sink` 배선(forward-IC substrate 토대; 기존 reject record snapshot은 quota-cut만 담아 full
ranked per-factor 측정 불가였음). **Codex 적대검수 NO-GO→MAJOR 2 반영**: ①fail-soft(sink 예외가 candidate
production 막지 않게 try/except 격리·market_breadth 선례) ②now_iso 게이트(asof wall-clock fallback 제거·
hidden-clock 금지·reject_tracker 동형·replay join 오염 차단)+MINOR byte-identity 테스트 강화. 신규 6테스트·
**pytest 4348** 회귀 0·ruff clean.
**[S1 raw_factors 채널 ✅ 완료 (`702014b`)]**: SpecialistVote.raw_factors 채널 + intraday **measurement-only vote**
(votes=[]·signal 있으면 votes 무관 raw 수집[vwap_dev_pct·orb_vol_ratio·buy_strength_pct])로 full ranked snapshot 병합.
**Codex NO-GO→GO**: 초안(intraday_vote에 raw 직접)이 selection-conditioned 편향[positive-tag 후보에만 raw→S2 분포
위로 편향] 적출(MAJOR)→raw 수집을 vote 생성과 **분리**(measurement vote: votes=[]·family={})로 해소·below-vwap/neutral도
raw snapshot 도달·byte-identity(빈 vote _merge/aggregate/tag/writer 무기여·랭킹 불변). 신규 테스트 4(편향 차단 회귀 포함)·
pytest **4351** 회귀 0·ruff clean.
**[S2+S3 ✅ 완료 (`1b80cb1`) — day score 분리·229-230 해소]**: S2 `factor_normalize.py`(normalize_batch 횡단면
mid-rank pct·market_regime._percentile_rank 재사용·N≥30 None·zero-disp None·결정론 · combine_profile available-weight
재정규화·coverage<0.6 None·양수 weight만)·S3 candidate_ranker `_apply_profile_scores`(rank()서 횡단면 batch +
DAY_PROFILE[intraday raw equal-within-family] 결합 → intraday_potential_score 실제 분리·context_score=scout 유지[정렬·
top_n·reject 불변·drift-guard 5]·fail-soft·None→scout fallback). **Codex GO-able(C/M/m 0)**. 신규 테스트 14·pytest **4365**
회귀 0. ⚠️swing_context_score는 SWING_PROFILE 빈(swing raw 부재·S1 intraday만) → scout fallback(231 미해소). **다음 =
S3b swing measurement vote**(swing 신호 rs_rating·factor_momentum·trend_state·htf 등 raw emit → SWING_PROFILE 채움 →
swing_context_score 분리·231 해소·day/swing 완전 분리=대표님 목표)→S4 forward IC runner(기존 stratified/FDR/DSR 재사용).
그 후 Phase 2-③ 메타-배분기(portfolio_allocator→sleeve risk-parity+¼-Kelly).
**[S3b-1~7 ✅ swing family 스코어링 완료 — 231 해소·day/swing 완전 분리 (`ea911af`→`3880baf`)]**: swing은
day의 linear mid-rank로 못 쓰는 비단조/categorical/percentile 신호라 **family 2-level 합성**(family 내/간
available-mean·§156·`_swing_family_scores`·coverage 게이트 없음=단일-factor 무회귀)으로 분리. **5/6 family
완료**: ①reversion(connors band half-open·pullback band closed·`reversion_band` hi_inclusive) ②trend_quality
(trend_state equal-step ordinal·기존 cohort vote 단일 compute 재사용) ③support_structure(SUPPORT_ZONE 태그
ordinal·engine_votes READ·재compute 0) ④value_quality(piotroski/SUE coarse 태그 2-level binary) ⑤momentum
(rs_rating affine `((r-1)/98)*100`·**BYPASS normalize**=per-candidate scorer라 횡단면 재rank 0·rs_rating_vote
rating raw unconditional emit). 전부 sign-only·frozen 경계·신규 매직 0(§169)·context_score(정렬) 불변·day
byte-identical·trade-inert·각 Codex /codex-quant[xhigh] GO(C/M 0). 신규 태그→ordinal `_TAG_ORDINAL_FACTORS`
테이블. **pytest 4401**(4329→4401·회귀 0)·ruff clean. **⛔ 6번째 family accumulation = owner #5 명시
defer**(flow/OBI·Phase 3 sleeve 소비는 flow 검증 후)·**S4 forward IC = owner #1 defer**(봇-off·forward
데이터 부재·shadow 가동 필요)·**SUE monotone-rank·quantile-bucket·KR D2 2-prior = §177 후속**. ⚠️momentum
provider(KrxRsRatingProvider)는 live PREMARKET_DAILY만 배선→measurement_close 경로는 momentum absent→
fallback(graceful·S4 forward 측정엔 measurement 경로 rs_rating 배선 필요=forward 후속). **⇒ /loop s1~s4
swing 스코어링 substrate 봇-off ceiling 도달**(theory-complete 5/6 family)·잔여는 전부 owner/봇-가동 게이트.
**다음(owner 결정)**: accumulation flow 배선 / S4 forward IC(measurement 경로 provider) / Phase 2-③
메타-배분기(portfolio_allocator→sleeve) / 봇 가동(shadow forward 시작). SSOT=flow/04_ranking_scenario/plan/
day_swing_scoring.md §10.
**[2026-06-26 봇 가동 런처 + shadow 결정 — attended 착수 대기 (대표님 "봇 켜고 attended 배선[10→12→orchestrator] 착수")]**:
봇 실행 명령어 신설 `scripts/restart_bot.sh`(CRYPTO_PROJECT UX: start/--force/--stop/--status/scan/sweep). **세 진입점은
이미 완전 배선·하드닝**(`v3_discord.main`·`v3_trader.runtime.observe_loop`·`order_loop` main()+`__main__`→run_supervised_order_loop·
KST 09:00–15:20 세션게이트[is_kr_continuous_session] 내장; STATUS "12 runtime attended"=engine/ **재배치** 미완일 뿐 실행은 가능—
초기 "미배선" 판단은 grep head 절단 오류·정정). order-path 코드 변경 0 = 순수 셸 런처. **자동 스캔 스케줄러 내장**(KST 08:30
장전·10:00/11:30 장중·16:10 측정 자동 → scan_runner→shared/candidates→CandidateReloader 자동 픽업·**윈도우 게이트**[15시 기동
시 밀린 4개 일괄실행 안 함·해당 윈도우 슬롯만·분당 1스캔]·**catch-up**[8:30 이후 켜면 즉시]·**재시작 dedup**[.run/ 마커 날짜별
디스크 영속→stop_all은 *.pid만 삭제→재시작 중복스캔 0]·3회실패 포기·지난날 마커 청소). 자체 blind 적대 서브에이전트 검수
(Codex 미호출=owner 지시) GO-with-fixes→MAJOR(orphan sweep 과살상=무관 매매루프 SIGKILL→자동sweep 제거·명시 `sweep` 분리)·
MINOR(PID재사용 ps cross-check·중복기동 거부·로그 10MB 로테이션) 반영·정직표기 **no cross-model**. **봇 가동 방식 owner 결정=
shadow 기본**(대표님: paper=KIS 모의 호가창=가짜 체결→실거래와 다름 지적; shadow=observe_loop 실시세 would_trigger 반사실 기록·
주문/체결 0·ENABLE_TRADING 불필요=실거래 환경에 충실). 런처 default paper→shadow 전환(`MODE=shadow|paper`). 정직 한계:
observe=**진입-측** shadow(체결無→포지션 관리/청산 라이프사이클 시뮬 안 함)→**풀-라이프사이클 faithful shadow(관리·청산까지
반사실·실데이터·가짜체결 없이)는 stage 10 + ATTENDED_PROGRAM step4(governor SHADOW) 구축 대상**. `.py` 변경 0→pytest **4401**
무영향. 미커밋→이 세션 커밋. **다음 세션(owner 지시)=stage 10 통째**(flow/10 학습 sink·order-path·자체 적대검수[Codex 금지]):
순서=공유계약 `entry_finalized`+ManageContext 메타(bars_held·mfe_r·atr) → `map_exit_reason` 순수+`build_closed_trades` 빌더
(order_loop 무접촉·순수·단위테스트) → order_loop 4-phase(`_tick_entry`/`_tick_protect`/`_tick_sync`)에 TradeEvent 가산 emit
(byte-identity·멱등 make_event_id·fail-soft·look-ahead 구조분리). 그 후 12 runtime(loops→engine 이관)/orchestrator. SSOT=
`flow/ATTENDED_PROGRAM.md`+`flow/10_exit_attribution/plan/01_sink_builder.md`. (flow/08 분해는 이미 완료 `3f618b6`.)
**[2026-06-26 stage 10 PURE 슬라이스 ✅ (`c1f7842`)]**: order_loop 무접촉 순수 조각 먼저(zero order-path 위험·완전 단위테스트).
`engine/exit_attribution/` 신설 — `map_exit_reason`(position_manager 실 reason verbatim grep→ExitReason/tier·stop_hit
current==initial isclose[raise-only]→PROTECTIVE/TRAILING·비청산→None·미매핑→honest UNKNOWN·governor typed override) +
`build_closed_trades`(TradeEvent→ClosedTrade[]·멱등 dedup·correction_of supersede·페어링·OPEN 포함·malformed honest-skip+
경고·결정론). **계약 갭 해소**: `TradeEventType.ENTRY_SNAPSHOT` 추가(additive·payload=EntrySnapshot.to_dict()·"어느 event가
snapshot 담는지 규약 부재" 해소). 신규 테스트 16·**pytest 4401→4417** 회귀 0·ruff clean·import smoke·순환 0·자체 적대검수
(thinking-models 렌즈)clean. ⚠️**모델-독립 교차 없음**(owner Codex 금지 지시)·PURE라 잔여 낮음.
**[2026-06-26 sink writer ✅ (`59ec00a`)]**: `TradeJournalWriter`(engine/exit_attribution/journal_writer·TradeEvent→
trade_events.jsonl append·event_logs.EventLogWriter 패턴+append_jsonl 재사용·원칙 D·세션 멱등 2층·order_loop 무접촉).
신규 테스트 4(append·멱등·**round-trip writer→파일→read→builder→ClosedTrade**=학습루프 물리 경로 증명)·**pytest 4421**
회귀 0·ruff clean. **owner 검수 결정=자체 스택만(Codex 계속 금지)**. **⇒ order_loop 무접촉 조각 전부 완료**(map_exit_reason·
build_closed_trades·TradeJournalWriter·ENTRY_SNAPSHOT 계약·round-trip 증명). **⇒⇒ 잔여 stage 10 = ONLY order_loop
call-site emit 배선**(byte-identity critical·최고위험): 공유계약 `entry_finalized`+ManageContext 확장(bars_held·mfe_r·atr) +
4-phase emit 지점(_build_position_on_fill/_grow_position=FILL·_tick_protect manage=STOP_MOVED/EXIT_SIGNAL·entry-terminal=
EntrySnapshot[has_working_buy=False gate]·_apply_exit_fills 완전청산=TRADE_CLOSED+ClosedOutcome[excursions from high_water·
holding_seconds·compute_pnl_attribution]) + fail-soft try/except. **다음 세션=이 한 슬라이스 집중**(2641줄 order_loop 정독·
byte-identity 증명·deep-review 하니스·자체 스택). git diff로 주문/체결/realized 경로 1bit 무변경 실증.
⚠️models.py 충돌→sub-package 유지. §5b 추가: L(entry trigger fail-open)·M(paper_broker 입력검증).
⚠️교훈: 신규 engine 패키지=mkdir+__init__ 선생성 후 git mv. 봇 off. 문서 구경로=migration-end 일괄.

**[2026-06-27 stage 10 order_loop call-site emit 배선 ✅ — flow/10 학습루프 물리 완결 (attended·order-path 최고위험)]**:
대표님 "1번으로 가자"(emit 배선 착수). order_loop fill/manage/exit 경로 → TradeEvent sink 배선. **아키텍처=order-path
helper 3종 본문 완전 무접촉(byte-identical)**: `_build_position_on_fill`·`_apply_exit_fills`·`_manage_position` 편집 0
(diff hunk 전부 helper 밖=import·_tick_sync·_tick_protect·order_tick·run_order_loop). 모든 emit=신규
`v3_trader/runtime/trade_journal_sink.py`(`TradeJournalSink`) + phase 합성층 가산·fail-soft 호출(2중 try/except)로 격리.
5 emit: FILL(주문-terminal 1회·sum-correct)·ENTRY_SNAPSHOT(terminal·최종 VWAP+decision provenance)·STOP_MOVED
(new>prev raise·TP1 breakeven 포함)·EXIT_SIGNAL(map_exit_reason)·TRADE_CLOSED+ClosedOutcome(pre_exit 스냅샷
capture-before-pop+leg 누적). cross-tick: exit_reason를 SELL order_id로 운반(SELL sidecar decision=None 실측)·trade_id=
진입 BUY order_id(LoopLedger 무변경·sink 보유). **결정: ManageContext 메타(bars_held/mfe_r/atr) governor 슬라이스로
보류**(원칙 D·소비자 부재·MFE는 high_water 직접 파생=ATTENDED §2.2; owner 통지). **검수=자체 7렌즈 deep-review
(find→refute→completeness)+thinking-models, Codex 금지(owner)**: 적출→반영 ①scale-out realized 누락(MAJOR)=전 leg
누적 fix ②cumulative-fill double-count=terminal-only fix(자체 선적발→refute NOT_A_BUG) ③orphan/restart 페어링(MAJOR)=
untracked-skip로 메커니즘 무력화(refute MINOR) ④STOP_MOVED breakeven 누락=broaden ⑤exit_reason unbounded=prune
⑥entry_decision_ts 비대칭=guard. **정직 한계(post-launch 후속)**: 물리경로(writer→file→builder→ClosedTrade)는 E2E 증명·
**cohort→04 환류는 비활성**(setup_archetype 미plumb+KR 비용 미배선→realized_r None→build_cohort_stats 0)·
cross-restart/swing 미저널(day-sleeve intraday 완전동작)·excursions None(경로 미보존)·모델-독립 교차 없음(Codex 금지).
신규 17 테스트(sink E2E 학습경로·order_tick 실 pop TRADE_CLOSED·scale-out·fail-soft 2층·멱등·honest-None). **pytest
4421→4438 회귀 0·ruff clean·byte-identity git diff 실증**. SSOT=flow/10/plan/02_emit_wiring.md. **⇒⇒ stage 10
exit_attribution 물리 배선 완결**(map_exit_reason·build_closed_trades·writer·sink·order_loop emit·round-trip). 다음
attended=12 runtime(observe_loop/supervisor+order_loop의 engine/ 이관)·orchestrator, 또는 봇 가동(shadow)→cohort 활성
(setup_archetype plumbing+비용 배선=measure 슬라이스).
**[2026-06-27 cohort 환류 봇-게이트 프레이밍 정정 (대표님 지적)]**: 제가 "배선(wiring)"과 "측정(data)"을 뭉쳐 틀리게
말함. **봇은 코드 완성이 아니라 실거래 trade(숫자)를 만드는 역할일 뿐**. 봇-off 완성 가능(뼈대 flesh): ①setup_archetype
배선(candidate→decision→EntrySnapshot) ②KR 비용 모델(결정론적 요율→realized_net/R) ③cross-restart/swing durable
페어링 bridge. 봇/백테스트 데이터 필요(이론 불가): 실제 셋업별 edge **숫자** + family 가중 활성(원칙 G·multi-sleeve
철학=research prior 시작·0/off 금지). → **archetype·비용·durable 페어링 = 봇-off flesh backlog**(후속 flow/10).
**[2026-06-27 12/runtime leaf 인프라 이관 ✅ (대표님 "12 runtime 진행하자")]**: trader/runtime → `engine/orchestration/
runtime/`(sub-package·docstring-only __init__). **leaf 7파일**(heartbeat·heartbeat_check·run_mode·run_context·
observe_scheduler·candidate_state·supervisor) git mv R100·**로직 byte-identical**(원본 blob 대비 비-import/비-pathref
변경 0)·intra-deps engine→engine clean·transitional backward ref 0·소비처 15 재배선 import-only·codex-safety.md
supervisor 경로 갱신(drift test 강제)·순환 0·import smoke·pytest 4438 회귀 0·ruff clean·자체검수(Codex 금지=owner).
**live_boot ✅**(git mv R100·로직 byte-identical·run_context/run_mode 이미 engine·v3_trader.execution.kis_* transitional
backward ref[순환 0]·소비처 11 재배선 import-only·rate_limiter docstring 갱신·pytest 4438 회귀 0·ruff clean).
**observe_loop ✅**(`266a808`·shadow 관측 루프 1350줄 git mv R100·**SHA-256 byte-identical·편집 0**·소비처 8 재배선
import-only[order_loop forward ref engine←v3_trader·테스트 7 monkeypatch setattr 문자열 경로 포함]·transitional backward
ref 잔류=KIS read-only stack(kis_client/kis_feed/kis_order_records)+main.py boot[function-local]=architecture.md·live_boot
선례 동형[순환 0]·drift guard 0·import smoke·ruff clean·pytest 4438 회귀 0·자체검수[owner=Codex 금지·relocation
byte-identity 증명→deep-review 생략]).
**order_loop+trade_journal_sink ✅ (★order-path crown 이관 완료·byte-identity 최후 난관 해소)**: order_loop.py(4058줄)
+trade_journal_sink.py(400줄) 상호참조 쌍을 동반 `git mv`로 v3_trader/runtime→engine/orchestration/runtime 이관.
**코드 로직 1bit 불변=AST-without-imports 항등 기계증명**(Python ast로 import 노드 제거 후 SHA-256 비교: order_loop
38040a1d·sink 7e46799c 둘 다 HEAD원본=현재 완전일치 → 주문경로·합성스톱·MTM·build/apply-exit-fill·naked·resurrection
가드 전부 무접촉; import는 경로/정렬만[ruff I001 자동정렬=sink import가 engine 블록·TYPE_CHECKING 내 정렬, 본문 0변경
diff 사전확인]). 내부 상호 import 2건 engine→engine 재배선(order_loop:179 sink·sink:58 order_loop TYPE_CHECKING=런타임
순환 0). transitional backward ref 잔류=KIS read-only stack(kis_auth/client/order_records/transport)+replay_feed
(NullIndicatorFeed)+loop.orchestrator(LoopParams)=architecture.md·observe_loop 선례 동형[순환 0 검증: orchestrator의
order_loop 언급은 전부 docstring·실 import 0]. 소비처 재배선 import-only: 테스트 9파일(점·슬래시 양 패턴)+restart_bot.sh
(order_loop+★이전 세션 누락분 observe_loop module 경로 동반수정=실행깨짐 방지·원칙D)+codex-safety.md:8 drift+잔여
빈 패키지 v3_trader/runtime/__init__.py `git rm`(직접 import 0 확인). 전역 잔여 v3_trader.runtime 참조 0. import
smoke·순환 0·pytest **4438 회귀 0**·ruff clean·drift guard 통과. **자체검수[owner 결정=Codex 금지·선례 일관·relocation
AST-항등 증명→deep-review 생략]**. **⇒⇒ 12/runtime order-path crown 이관 완결**(v3_trader/runtime 패키지 소멸).
**orchestrator+boot ✅ (12 stage 완전 종료)**: STATUS의 "feed/loop 의존" 표현은 stale — orchestrator.py(652줄)는
이전 stage들(feed.models·paper_broker·position 등 engine 이관)로 v3_trader 참조가 **이미 0**이었음(import 전부
engine.*+dashboard.dashboard_producer[출력 forward 의존]). **orchestrator ✅**(v3_trader/loop/orchestrator→
engine/orchestration/orchestrator·flat·engine_registry/scan_profile 동거·**SHA-256 완전일치=편집 0·완전 R100**·소비처 2
재배선[test_trading_loop·★order_loop:179 LoopParams engine→engine 해소=crown transitional ref 추가 해소]·dashboard→
orchestration 역참조 0=순환 0·v3_trader/loop/__init__ git rm[직접 import 0]). **boot(main.py) ✅**(owner 결정 A=
engine/orchestration/runtime/main.py[order_loop·observe_loop·live_boot 형제 진입점과 동거; main.py는 그 둘과 100% 동급
실행 진입점=python -m·main()·__main__]·import 전부 engine.*+out_telegram.alerts[출력 forward]·**SHA-256 완전일치=편집 0**·
소비처 2 재배선[test_trader_main·★observe_loop:1067 function-local main import engine→engine 해소]·out_telegram→
orchestration 역참조 0=순환 0). order_loop LoopParams import 정렬 ruff I001 후속(AST-without-imports 항등 38040a1d=코드
1bit 불변). 전역 코드/실행경로 잔여 v3_trader.{loop,main} 참조 0(잔여 3건=docstring/거버넌스 regex prose→migration-end/
owner T1). import smoke·순환 0·pytest **4438 회귀 0**·ruff clean. **자체검수[order_loop crown owner 결정 일관 적용·
relocation AST-항등 증명→deep-review 생략]**. **⇒⇒⇒ flow/12 time_orchestration stage 완전 종료**(runtime 12파일+
orchestration 3+boot 1; v3_trader/{runtime,loop} 패키지 소멸).
**엔진 이관 트랙 잔여**(전부 deferred/attended): KIS read-only stack(engine/shared/kis 승격=discord 라이브피드 배선
묶음)·v3_trader/{execution,feed,interface,risk} 잔류[architecture.md]·v3_discord/scan_runner·scanner/pipeline(봇-off
후보)·docs migration-end 일괄.

**[2026-06-27 생성데이터 라이프사이클 구체화 단계 진입 (대표님: 주말·봇 가동 금지[뼈대+살 완성 전·봇은 연결테스트용]·
지금=뼈대+살+생성데이터 정리/처리 구체화)]**: 현 데이터 실태 병렬 조사 2건(general-purpose·실코드 검증)+메인 직접
핵심단절 4건 재검(맹신금지). **현황 진단**: ①데이터 루트=shared/·2 분리 방화벽 작동[RunMode 파티션 run_mode.py·
measurement 스캔분리 scan_runner ValueError fail-closed] ②**물리 생성→파일 ✅·"집계→파라미터 환류" 마지막 고리 전부
단절**[trade_events.jsonl✅→build_cohort_stats ❌호출자0→04 환류❌; 병목=setup_archetype=None(sink:301 loop 미plumb)
+realized_net/R=None(cost_model.py·slippage.py 존재하나 미배선)·셋 다 봇-off 결정론 해소가능] ③**retention 정책 사실상
0**[thesis 30일 prune 하나뿐·모든 JSONL 무한증식·housekeeping.py 수동·미스케줄·jsonl 미접촉] ④구조부채[shared/events
고아 writer0·dashboard producer↔consumer 불일치(order_loop=trade_events 쓰는데 dashboard=옛 paper_order_log 읽음)·
measurement 이중누적]. **owner 결정=데이터 라이프사이클 통합 설계부터**(얽힌 항목 한번에·산발 구현 방지). **설계 SSOT
신설 `flow/DATA_LIFECYCLE.md`**(데이터 운영 관점=저장 카탈로그·retention·정리·스키마·추적메타; 환류 마스터플랜은
00_OVERVIEW §1·§3 포인터·중복회피). 7 결정항목 D1~D7[D1 setup_archetype taxonomy=선결·D2 KR 비용모델·D3 cohort
runner·D4 retention 정책·D5 추적메타·D6 구조정리·D7 durable 페어링]·봇off/게이트 구분·구현순서. **코드 변경 0(조사+설계
문서만)·pytest 무영향**. **⇒ 다음 세션=DATA_LIFECYCLE 풀 SOP**(자료조사[KR 거래비용 요율·retention 표준·archetype
사례]→다관점 토론→Codex 검수→D1~D7 구체값 확정)→그 다음 봇-off 순차 구현(D1→D2→D3→D4/D6).

**[2026-06-27 codex 일몰 대비 검수 자급 스택 + CRYPTO 흡수/aibrain 양방향 환류 (대표님: codex 막힘→무료 대안 탐색→자급 전환)]**:
codex 막힘/쿼터 대안 탐색(트위터 좋아요 조사 agent-reach)→**외부 무료 LLM 폐기**(Cloudflare GLM-5.2 HTTP408·qwen-coder-32b
약함[비결함 finding]·gpt-oss-120b reasoning-dump=전부 frontier 미달 + Claude Code classifier가 repo 코드송출 hard-block
[api.cloudflare.com 포함·사용자 승인 무관])→**자체 deep-review 일원화 확정**. 산출 4: ①**deep-review 강화**(`5372d3b`·
`/deep-review` 슬래시 커맨드 신설+loop-until-dry+멀티보트 refute[order-path MAJOR+ 3 다수결]+고위험 렌즈 effort high;
⚠️검증서 228 agent·6.7M 토큰 폭발 즉시 교정[대표님 지적]=라운드 축소[order-path 2R·기타 1R]·멀티보트 MAJOR+ 한정·NIT
refute skip) ②**/indie-review 흡수**(`b19437e`·CRYPTO `scripts/llm/independent_review.py`→로컬 ollama deepseek-r1 전용·
외부0·유출0·urllib 의존성0·S0~S3 등급·맹신금지 3분류; groq 외부옵션 제거=STOCKBOT 외부폐기 정책 정합. deep-review
[맥락독립·모델공유]+indie-review[모델독립·추론약함]=순수 가산. 검증: kill_switch 로컬검수 작동·품질약함[S0 오판=7B 한계]
→맹신금지로 거름) ③**안전 hook 물리집행**(`96e677e`·CRYPTO hook 흡수: PostToolUse `posttooluse_pycheck`[.py 편집후
py_compile 자동검증] + PreToolUse `guard_live_trading_code`[실행코드 ENABLE_TRADING truthy 하드코딩·시크릿 실값 리터럴
도입 DENY·boot guard 런타임 앞단 defense-in-depth]·fail-open·trade-inert·false-positive 0[현코드 전부 env-read]·tests/
scope밖·prod 도메인은 기존상수 충돌로 제외[후속]·⚠️다음 세션부터 활성[settings 변경=세션시작 로드]·검증 deny/통과/
py_compile/scope·test_aibrain_state 7 passed) ④**aibrain 양방향 환류 가동**(대표님 비전: ~/aibrain library를 stockbot/
crypto 두 자매봇 **공통 아카이브**로·환류↔흡수 복리발전·crypto=운영 파일럿[봇가동·net-R 환류 실가동·앞섬]. library/
ABSORPTION_LEDGER §1-c 3행 등록: indie-review 흡수 + 검수자급 교훈[외부LLM 폐기 실측] + 안전hook 흡수). engine/.py
로직 변경 0(hook=.claude·script=scripts/llm standalone)→**pytest 4438 baseline 무영향**(test_aibrain_state 7 passed로 검증·
전체 생략=토큰). memory 신설 2[reference-codex-free-alternative-20260627·project-aibrain-shared-archive]+갱신. 잔여 이식
후보(crypto→stockbot): weekly_trade_review 양식(봇가동후)·flow↔engine 1:1 미러(**조사결과 부적합=STOCKBOT 숫자순서 가치·
MIGRATION/STATUS/PHASES가 이미 동등기능·재배치 마찰→권하지 않음**). **다음 우선순위=DATA_LIFECYCLE 풀 SOP**(D1
setup_archetype taxonomy 선결→D2 KR비용→D3 cohort runner; `flow/DATA_LIFECYCLE.md` SSOT·§5 7결정·§7 순서)=**새 세션
집중**(이 세션 4작업으로 길어져 분리·세션분리 규율).
**⚠️§5b backlog**(owner 검토): #1 krx_bar·**C count ✅해소(05)**·**C2 reject accepted_count/RANK_QUOTA(MED·measure-integrity·deferred)**·D credit·E SUE·F DART risk·**G specialist fail-soft[MAJOR avail]**·H None-vote(Codex 재확인 04)·J aggregate 0-100 self-validate·K thesis_store load() corrupt-file 예외 정규화(MAJOR contract)·**L entry_decider trigger fail-open(MAJOR order-path·unreachable)**·
**I lookahead[fix ✅·4 drift-guard 후속(sym/channel/desc/vcp 테스트 커버리지)]**. owner T1(§5)도. G+K+data-pipeline 하드닝 패스 권고.

**[2026-06-27 DATA_LIFECYCLE 풀 SOP 확정 — D0~D7 결정 (대표님 "진행하자"·설계만·코드 0)]**: 생성데이터
라이프사이클 D1~D7 풀 SOP. **SOP 실행**: 자료조사 2건(①KR 비용 1차출처 ②archetype 입도 표본통계·각 agent-reach+Codex
교차) + 적대 검토 1건(pre-mortem·실코드 file:line 대조). 메인이 핵심 사실 직접 재검(맹신 금지·원칙 A). **적대검수가
프레이밍 재구성**: CRITICAL 1·MAJOR 3·MEDIUM 4 반영. ⚠️**Codex 쿼터 소진=모델-독립 교차 0**(맥락-독립 self만·정직표기).
**🔑 CRITICAL 적출 → owner 결정**: `TradeJournalSink`는 `order_loop.py:3367`(=paper)에만 존재·`observe_loop`(런처 기본
shadow)엔 **부재**(grep 검증) → **shadow는 trade_events·청산 생성 0** → D1/D2/D3 배선해도 shadow cohort 데이터 0.
paper는 가짜 호가창=대표님 거부. **owner 결정=신규 D0 faithful-shadow 청산경로 구축**(observe_loop 반사실 관리·청산+sink·
실관측가 fill·ATTENDED_PROGRAM step4 governor SHADOW 영역·D1~D3 선결). **확정 결정 7+1**(SSOT=`flow/DATA_LIFECYCLE.md`
§5): **D0**=faithful-shadow exit lifecycle(선결). **D1**=setup_archetype←candidate.allowed_playbooks[0](9-value 최고입도
저장)·가중키 계층 shrinkage `global→style(DAY/SWING/EVENT)→playbook(9)`[MAJOR 반영: watcher 3-archetype(_PLAYBOOK_SPEC
9→3 total 검증)은 *트리거 역학*이라 SWING_BREAKOUT↔INTRADAY_ORB 무관엣지 풀링=alpha오염→style 부모가 정직]·sleeve 차원
=Phase3 봇게이트 후·plumbing=sidecar/observe native stamp(EntryDecision 계약 변경 회피[MAJOR: decide() candidate 미보유]·
trade-inert). **D2**=수수료 0.015%/side 유지(KIS BanKIS 정합)·증권거래세 0.20% 2026정확·slippage 5bps flat=소형주 낙관적
(틱≥10bps)→size-aware 우선·공유기본값 이동 금지(paper-fill 결합)·**realized_net=commission+tax만 차감**[MEDIUM 확정:
slippage 미차감=trade_attribution.py:202·paper fill_price에 이미 내재→재차감=이중계상]. **D3**=cohort runner(계층 shrinkage
신규·launchd EOD 03:00 KST·측정/리포트까지 봇off·weight-flip=봇게이트 원칙G). **D4**=retention 클래스별 티어(체결 무한+압축·
reject 90-180d 집계후삭제·날짜파티션 cross-day span 인지·launchd 멱등배치). **D5**=추적메타 일관각인. **D6**=events 고아제거·
dashboard 모드확정 후 정합·dedup. **D7**=durable 페어링(**swing cohort 선결→D3 앞 이동**[MAJOR: in-memory 페어링→swing
overnight orphan skip→영구 OPEN→cohort 제외]). **구현순서 D0→D7→D1→D2→D3→D4/D6**(D0 선결·한슬라이스/세션). 코드 변경
0(설계문서만)→pytest 4438 무영향·git status=flow/DATA_LIFECYCLE.md만. **다음 세션=D0 faithful-shadow 청산경로 plan**(자료조사
→구현계획→observe_loop 반사실 라이프사이클+sink; order-path 인접→Codex 가용 시 적대검수 가산 필수).

**[2026-06-27 D0 faithful-shadow 청산경로 plan 완료 (대표님 "진행"·설계만·코드 0)]**: DATA_LIFECYCLE §5 D0 구현계획.
실코드 정밀 매핑(메인 직접 정독 sink/observe/run_mode/live_boot/candidate_schema + Explore 2건 order_loop 라이프사이클·
engine/position deciders 순수성). **확정 사실**: ①observe=순수 진입-측 shadow(positions=()·청산 0·`observe_loop.py:761,846`)
②`TradeJournalSink`은 `order_loop.py:3367` 단1곳(paper)·observe 부재 ③position deciders 전부 broker-free 순수
(`PositionManager.manage(Position,ManageContext(last_price,data_ok))`) ④기존 sink `observe_sync/protect`은 order_loop
구조(OSM/sidecar/*Row) 결합 ⑤observe `main()`이 `build_live_runtime`→**mode=PAPER 하드코딩**(`live_boot.py:169`).
**설계 결정 4(plan SSOT=`flow/10_exit_attribution/plan/03_faithful_shadow_lifecycle.md`)**: DD-1 순수 deciders
**그대로** 재사용(time_stop/arm_breakeven은 order_loop도 미배선→D0 제외=현 라이브의 충실한 거울·flow/09 governor는 별도)·
DD-2 신규 thin shadow 이미터(order_loop-결합 sink 메서드 회피·TradeJournalWriter+계약+compute_pnl/map_exit_reason만
재사용→D1 archetype/D2 비용 native stamp 가능)·DD-3 반사실 fill=실관측가(시뮬 broker 금지·DD owner 결정)·DD-4 in-memory
book(cross-restart/swing=D7). 🚨**owner 결정 필요(§3 안전-크리티컬·V2 死 교훈)**: observe=PAPER 파티션→반사실 trade_events가
실 paper `trade_events.jsonl`과 같은 경로 충돌(dual-ledger 오염)→**권고=COUNTERFACTUAL 파티션 라우팅**(정의 확장
"offline replay"→"실주문0 모든 반사실"·build_live_runtime mode 파라미터화·런처 MODE=shadow→counterfactual). 충격 작음
(observe partition write=reconcile/alerts뿐·dashboard/obs_history/heartbeat=shared ROOT·rvol_band는 read-only).
**구현 슬라이스 3**(D0-S1 파티션+진입·D0-S2 관리/청산·D0-S3 observe 배선+round-trip+회귀0)·각 order-path 인접 검수 최상.
**맹신금지 직접 검증 2건(load-bearing)**: ✅DD-1 order_loop `_manage_position` 호출 = `ManageContext(last_price=
snapshot.price,data_ok=True)` byte-identical(`order_loop.py:964`·position_manager time_stop 미호출 확정) ✅§5 cohort
`build_cohort_stats` 전부 `realized_r_multiple`(qty-독립·비용도 qty 소거→scale-invariant·`trade_journal_cohort.py:72`).
⚠️**Codex 쿼터 소진→모델-독립 교차 0**(자체 맥락-독립 self만·정직표기·DATA_LIFECYCLE §203 예측대로). 코드 0→pytest
**4438 무영향**·git=flow/10/plan/03_*.md만. **다음 세션=①owner 파티션 결정(§3) → ②D0-S1 구현**(counterfactual 파티션+
ShadowBook 골격+진입 emit·order-path 인접→Codex/gemini 가용 시 적대검수 가산 필수).

**[2026-06-27 D0-S1 구현 완료 — 파티션 mode 파라미터 + ShadowBook 진입 (대표님 "COUNTERFACTUAL 파티션으로 진행해")]**:
owner 파티션 결정=COUNTERFACTUAL 승인. **2 변경**: ①`build_live_runtime`에 `mode: RunMode=RunMode.PAPER` 파라미터
추가(default PAPER=order_loop 부팅 **byte-identical**·config는 여전히 paper read-only 자격증명·mode는 run_id stamp+
파티션만 변경·주문/데이터소스 불변). observe faithful-shadow의 trade_events가 paper 원장과 물리 disjoint 파티션
(`<root>/counterfactual/`)에 닿게=V2 dual-ledger 死 방화벽 보존. ②신규 `engine/orchestration/runtime/shadow_lifecycle.py`
`ShadowBook.consider_entry`: would_trigger 후보→반사실 Position(실관측가 진입·initial_stop=scenario_stop·
per_share_risk=entry−stop>0 가드)+ENTRY_SNAPSHOT/FILL emit(counterfactual 파티션 writer). **주문 0**(order client/broker
구조적 부재·grep 검증)·nominal fixed-R 사이징(floor(budget/per_share_risk)=risk_sizer 핵심식·equity 무·cohort
R-scale-invariant)·**setup_archetype=allowed_playbooks[0] D1 native stamp**(shadow는 candidate 보유=sink None 대비 이점)·
결정론 trade_id(run_id:sym:seq)·event_id ts제외 멱등·fail-soft·종목당 1(already-managed 거울)·in-memory(swing=D7)·
honest-None(net/cost=D2·policy_version git_sha=D5). **스코프 조정**: observe main() counterfactual 전환+shadow 주입은
S3에서 원자적(중간상태 회피)→S1은 순수 가산(mode 파라미터 default PAPER·신규 모듈, 실행 프로세스 무변경). 신규 17테스트
(진입 양성/음성·사이징 parametrize·결정론·look-ahead-safe·fail-soft·생성자 가드 + build_live_runtime counterfactual
파티션 disjoint/default-paper byte-identical). **pytest 4438→4455 회귀 0**·ruff clean·import smoke·PAPER byte-identity
실증(order_loop 테스트 전부 통과). ⚠️**Codex 쿼터 소진→모델-독립 교차 0**(자체 맥락-독립만·정직표기·S2/S3 고위험은
full deep-review+Codex 가용 시 대상). SSOT=flow/10_exit_attribution/plan/03_faithful_shadow_lifecycle.md §6.
**다음 세션=D0-S2**(관리·청산: PositionManager.manage 재사용→STOP_MOVED/TRAIL/PARTIAL/FULL exit 반사실+EXIT_SIGNAL+
TRADE_CLOSED+ClosedOutcome gross·order-path 인접 검수 최상). 그 후 S3(observe 배선+counterfactual 전환+round-trip).

**[2026-06-28 D0-S2 구현 완료 — 반사실 관리·청산 라이프사이클 (대표님 "다음 진행하자")]**: `ShadowBook.consider_manage`
신설(shadow_lifecycle.py). **faithful mirror**: order_loop과 **동일한 `PositionManager.manage(pos, ManageContext(
last_price=snap.price, data_ok=...))`** 재사용(stop_hit/tp1/tp2/trail·default ManageParams). order_loop은 청산이
deferred(submit→reconcile→_apply_exit_fills)지만 반사실엔 broker/OSM 없으므로 manage 결과를 **즉시 관측가 체결**
(_manage_position stop/state/high + _apply_exit_fills qty감소·realized를 한 틱에·실제도 market SELL 초단위 관측가 근처
체결이라 충실). **DD-3**: 반사실 체결가 = 관측가(snap.price)·manage exit_price(tp_target/stop)는 트리거 레벨일 뿐(테스트:
tp1 체결 74500 관측가≠74000 target·stop_hit 69000≠70000 stop). emit: stop 상향 STOP_MOVED·청산 EXIT_SIGNAL+관측가 exit
FILL·완전청산(new_qty≤0) TRADE_CLOSED+ClosedOutcome(전 leg 누적 closed_qty/exit VWAP=부분익절 winner 왜곡 차단·
realized_gross·net/R None=비용 D2). map_exit_reason(적용-前 pos current/initial stop)·excursions None(경로 미보존)·
holding_seconds(진입ts→청산ts). 신규 10테스트(noop·HOLD high_water·stop_hit FULL·DD-3 관측가·tp1 partial+breakeven·
trail STOP_MOVED·multi-leg 3-leg 누적 VWAP·non-finite HOLD·**round-trip events→build_closed_trades→ClosedTrade**
[setup_archetype 보존]·fail-soft). **pytest 4455→4465 회귀 0**·ruff clean·import smoke. 자체 7점 적대검토(multi-leg/
DD-3/PARTIAL-empties/stop_hit≠STOP_MOVED/map pre-apply/replace 불변식/fail-soft). ⚠️**Codex 쿼터 소진→모델-독립 교차 0**
(자체 맥락-독립만·정직). **다음 세션=D0-S3**(observe_loop 배선: run_observe_loop에 shadow_sink 주입[dashboard_sink 패턴]·
observe main() COUNTERFACTUAL 전환[원자적·중간상태 회피]·consider_entry/consider_manage 패스 호출·fail-soft 2층·
manage_params를 order_loop과 동일 env에서 주입·E2E round-trip·회귀 0). order-path 인접 라이브 배선=full deep-review+
Codex 가용 시 적대검수 가산 필수. SSOT=flow/10/plan/03_*.md §6.

**[2026-06-28 D0-S3 구현 완료 — observe_loop faithful-shadow 라이브 배선 + counterfactual 전환 (대표님 "진행")]**:
**⇒ D0 반사실 라이프사이클 배선 완결(S1 진입·S2 관리/청산·S3 observe 구동)**. ①observe `main()`=`build_live_runtime(
mode=RunMode.COUNTERFACTUAL)` → 반사실 trade_events가 paper 원장과 물리 disjoint `<root>/counterfactual/`(V2 死
방화벽)·config는 paper read-only 유지. ShadowBook을 env-tuned ManageParams(order_loop과 동일 TP1_R/TP1_FRACTION/
TP2_R/TP2_FRACTION/TRAIL_R)+nominal R예산(SHADOW_RISK_BUDGET_KRW)으로 생성. ②observe_once에 `shadow_book`/`now`
파라미터(가산)·shadow 포지션 symbol **force-poll**(watch에 추가→후보 drop돼도 관리 유지)·report 생성 後 `_run_shadow_step`
(fail-soft try/except). ③`_run_shadow_step`: **manage-before-entry**(order_loop PROTECT-then-ENTRY 거울)·진입 게이트
=**would_trigger ∧ ¬invalidated**(order_loop 무효화 veto 충실 미러: observe는 would_trigger에 veto 미포함→
would_trigger∧invalidated=INVALIDATED 라벨=order_loop 진입 안 함)·price-gap skip. ④run_observe_loop shadow_book
관통(now=wall_now). **shadow_book=None → byte-identical**(기존 94 observe 테스트 통과+명시 no-shadow 테스트로 trade_events
미생성 실증). 신규 10테스트(_run_shadow_step 배선 6 + observe_once E2E[counterfactual boot·진입·저가패스 청산·
build_closed_trades round-trip·byte-identity·fail-soft] 4). **pytest 4465→4475 회귀 0**·ruff clean·import smoke. 자체
맥락-독립 10점 검토(byte-identity/주문0/파티션/fail-soft/invalidation veto/manage순서/force-poll/manage_params parity/
결정론/in-memory). ⚠️**Codex 쿼터 소진→모델-독립 교차 0**(정직·재시도 ~7/27).
🚨**정직 한계(다음=D0-S4, 대표님 목표 "shadow 실제 가동"의 게이트)**: observe dry-run은 `raw_rvol=_DRY_RUN_RAW_RVOL=0.0`
(producer 부재·observe_loop:684,694)→`rvol_confirm` activation 미충족→**실 후보 대부분 would_trigger=False→shadow 진입
sparse**. order_loop은 라이브 `KisIndicatorFeed` 기본 보유(order_loop:280,358,395). **배선은 완성·정상 작동하나 shadow가
실제 trade(데이터)를 생성하려면 observe dry-run에 동일 rvol/atr producer 배선 필요(D0-S4=faithful 충실도)**. 그 후 D7
durable 페어링→D1 archetype native(이미 S1 stamp)→D2 비용→D3 cohort runner. SSOT=flow/10/plan/03_*.md.

**[2026-06-28 D0-S4 라이브 rvol 배선 완료 ⇒⇒ D0 faithful-shadow 완료·shadow 가동 가능 (대표님 "진행")]**: S3 정직
한계(observe dry-run raw_rvol=0.0 sentinel→rvol_confirm 미충족→would_trigger sparse) 해소. observe dry-run에 라이브
rvol producer 배선 → would_trigger가 order_loop과 **parity**. ①`build_observe_runtime`에 `enable_live_indicators`
옵트인(observe main()=True·enable_kospi_regime 선례)+`indicators` 주입(테스트). paper면 `KisIndicatorFeed(quote_client
or client)` 빌드·default NullIndicatorFeed(rvol None→미충족→**pre-S4 byte-identical**). ②`ObserveRuntime.indicators`
필드. ③`_dry_run_entry` order_loop 패턴 미러: `raw_rvol_opt=get_rvol(sym, today_volume=snapshot.volume)`(**추가
price 호출 0**·daily-bar 일별 캐싱=후보당 일1회)→activation엔 `_finite_or_zero`(0 rvol=미충족·날조 없음)·invalidation엔
raw_opt(None=생산자 없음·F2 honest). `_finite_or_zero` 헬퍼 복제(순환 회피). ④main() enable_live_indicators=True.
신규 5테스트(_finite_or_zero·null→unmet[byte-identical]·라이브 rvol≥임계 2.0→would_trigger True+snapshot volume
1M parity·weak 1.0→unmet·**E2E shadow는 라이브 rvol일 때만 진입**). **pytest 4475→4480 회귀 0**·ruff clean·기존 79
observe 테스트 통과(no-producer byte-identity). 자체 6점 검토. ⚠️Codex 쿼터소진→모델독립교차0(정직). 정직 잔여:
KisIndicatorFeed fetch 실패→honest-None(under-count·false entry 아님)·alert 미배선(silent·conservative·옵션 하드닝).
**⇒⇒⇒ D0 faithful-shadow 완료**(S1 진입·S2 관리/청산·S3 observe 배선·S4 rvol parity). **런처 `MODE=shadow` →
observe가 counterfactual 파티션+라이브 rvol로 부팅 → would_trigger order_loop parity → 반사실 진입→관리→청산 →
`shared/logs/counterfactual/trade_events.jsonl` → build_closed_trades. 실제 shadow 매매 가동 가능**(대표님 목표 달성).
**다음(DATA_LIFECYCLE §7 순서)**: D7 durable 페어링(swing cohort 선결·재시작/overnight)→D2 KR 비용모델(realized_net=
commission+tax)→D3 cohort runner(계층 shrinkage·launchd EOD). 또는 대표님 **봇 가동(shadow)** 결정→forward 데이터 축적.
SSOT=flow/DATA_LIFECYCLE.md §5·§7·flow/10/plan/03.

**[2026-06-28 봇 가동 전 데이터 위생감사 + events 고아 제거 (대표님 "데이터 엉뚱한곳/중복/지저분 점검·깔끔히 처리")]**:
실코드 전수 grep(writer 전수)+서브에이전트 흐름매핑(producer→file→consumer)+메인 직접 검증(맹신금지). **핵심 결론(안심)**:
봇이 실제 쓰는 데이터(Gen2 `trade_events`)는 **올바른 파티션(`shared/{state,logs}/<mode>/`)에·격리(paper↔counterfactual
물리 disjoint)·gitignore되어** 저장 — **엉뚱한 곳/누수/오배치 0**(gitignore 43-50줄이 `state/**`·`logs/**`·
`dashboard_cache/`·`.run_mode` 전부 커버·git 추적=.gitkeep 3개뿐·런타임 데이터 0 추적). **정리 실행**: ①`shared/events/`
고아 디렉토리 **제거 완료**(`9a3a66a`·writer/reader 0 재확인·`/api/events` 라우트는 event_logs를 log_dir서 읽음=무관·
dir+.gitkeep git rm+gitignore 2라인). **확정 발견**: ②**체결기록 2세대 공존** — Gen1(옛 `TradingLoop`→`EventLogWriter`→
4 event_logs `entry_decision/position_action/paper_order/missed_winner_log`) **라이브 死**(`TradingLoop(` 인스턴스화
production 0·test만; order_loop은 `LoopParams`만 import)인데 **dashboard가 Gen1을 읽음**(state_reader/shadow_reader·
ROOT log_dir) → 라이브 주문/이벤트/섀도우-성과 패널 **영구 빈 소스**. Gen2(`trade_events`)가 라이브 writer·consumer는
D3. ③`dashboard.json` paper-모드 미생산(observe만 write). ④`reconciliation`/`alerts`=durable audit sink(reader 없음=
의도·고아 아님). ⑤measurement_* 미러=의도된 측정 방화벽(중복 아님). **⇒ 잔여 정리=D6 슬라이스**(Gen1 retire[LoopParams
보존]+dashboard reader Gen2[trade_events→build_closed_trades]·파티션 log_dir축 이주+paper dashboard.json owner 결정)
— ⚠️**shadow 가동엔 비차단**(shadow 데이터 흐름 정상·격리; observation/watchlist 대시보드 작동·주문패널만 빔=shadow는
실주문0). 코드 .py 변경 0→**pytest 4480 무영향**. DATA_LIFECYCLE.md §0/§2/§3-3/§6 갱신(file:line). Codex 미호출(read-only
감사). **다음**: 대표님 결정 — (a)봇 가동 shadow(데이터 흐름 정상이라 켜도 됨) / (b)D6 dashboard Gen2 이주(흐름 완전
정합) / (c)D7→D2→D3(학습루프 완성). SSOT=flow/DATA_LIFECYCLE.md.

**[2026-06-28 주식 대시보드 재설계 프로그램 착수 + S1 Gen2 성과 reader (대표님 "다 너무 좋다 전부 진행")]**:
owner 방향=**크립토는 그대로 두고**(나중 크립토 세션서 CRYPTO_PROJECT 이전·완벽해 아까움·크립토 트레이딩 뷰가 실은
주식 레포에 있음=CRYPTO_PROJECT/ops/dashboard.md 확정) **주식만 개선**. 조사: V2(`/Users/ljm/STOCKBOT_V2`·
V3_DASHBOARD_PLAN.md 포함) 기능 채굴 + V3 주식 대시보드 문제점 감사(2 Explore). 후보 메뉴 "전부 진행". **SSOT 신설
`docs/dashboard_redesign.md`**(슬라이스 S1~S6·확정 후보). 철학="후보 잘 뽑아도 매매 못하면 꽝"→실매매 성과 핵심+
후보→매매 전환율. **제거**=채택후보 성과그래프·게이트 기회비용 막대·Gen1 주문/이벤트 행·시기상조패널('측정'탭 접기).
**추가**=PnL그래프+성장추세3(크립토 ct 차용)·운영KPI·반사실 오픈/청산 피드·전환율·playbook별·히트맵·AI Reasoning·진입위치차트.
**S1 완료(`3a4e353`·토대)**: `dashboard/shadow_perf_reader.py` — shadow가 counterfactual 파티션에 쓴 trade_events(Gen2)→
build_closed_trades→실매매 성과 집계(KPI 승률/gross R 기대값/PF/MaxDD/SQN·P&L 일별·누적 시계열·오픈 포지션·청산 피드·
archetype별)·`/api/shadow_perf` 라우트. 옛 Gen1 paper_order_log(死) 대체. gross 전용(net/R=D2 None 정직)·offline-honest·
malformed skip. 신규 6테스트(E2E ShadowBook→trade_events→reader)·**pytest 4480→4486 회귀 0**·ruff clean. read-only(주문
무관). **다음=S2**(index.html 주식 프론트 수술: 제거+시기상조 '측정'탭+💰 패널을 shadow_perf_reader에 연결·크립토 무접촉).
그 후 S3(PnL/성장 3그래프)·S4(전환율+오픈/청산)·S5(playbook/히트맵)·S6(AI Reasoning/진입위치차트). SSOT=docs/dashboard_redesign.md.

**[2026-06-28 주식 대시보드 재설계 S2~S6 전부 완료 (대표님 "순서대로 진행하자")]**: index.html 주식 부분만 수술(크립토
무접촉·read-only 불변). **S2**(`8bb4995` 프론트 수술): 💰 패널→Gen2 `/api/shadow_perf`(신규 `paintShadowPerf`·gross
KPI 8종·`renderStockPnl` gross 적응) · 제거(채택후보 성과 spQualKpis/spTrendChart+paintScannerQuality/renderPerfTrend·
게이트 막대 shGateChart+renderGateChart·Gen1 stOrders/stEvents) · "자세한 진단"→"측정" 탭 개명(시기상조 과필터·게이트표·
forward lift·promotion 통합·과필터는 핵심진단→측정 이동) · 죽은 /api/orders·/api/events 소비 제거(라우트는 D6 retire).
**S3**(`8757208`): PnL 일/주/월 토글(crypto aggregatePnl 재사용) + 성장추세 3그래프(누적 gross R/롤링20 gross-R/언더워터
R·crypto growthLine 차용·reader 신규 `_growth`=R-multiple equity curve 시드 무관 Van Tharp). 운영 KPI는 S2 spfKpis로
충족(중복 미신설). **S4**(`ec9f218`): 후보→매매 전환 퍼널(reader 신규 `_entries`·오늘 후보 vs 반사실 진입 누적·정직노트
동일기간 아님) + 반사실 오픈 포지션 표 + 반사실 청산 피드(reasonBadge에 Gen2 ExitReason 6종 추가). **S5**(`010de74`):
셋업(playbook)별 성과 표(by_archetype) + 일별 수익률 히트맵(GitHub식 달력·pnl_series만·reader 무변경). **S6a**(`63626e6`):
AI Reasoning 진입 근거 피드(reader 신규 `_reasoning_feed`=EntrySnapshot.feature_snapshot provenance·candidate_types/
playbooks/scenario/결과·카드 R:R). **S6b**(`7d5b21e`): 진입 위치 차트 — 신규 `dashboard/stock_chart_reader.py`
StockChartReader(pykrx 무인증 일봉·ticker_names 동형 백그라운드 캐시·fetch 주입가능·시크릿 0=no-secrets 불변 보존) +
`/api/stock/chart` 라우트 + Lightweight Charts renderStockEntryChart(일봉 캔들 + 반사실 진입▲/청산▼/오픈 마커·
closed_row에 entry_ts 추가). **검증**: 각 슬라이스 전체 pytest 회귀 0(4480→**4497**·reader/chart/route 테스트 11 추가)·
ruff clean·`node --check` JS OK·import smoke OK·제거 식별자 grep 0. **봇-off 한계(정직)**: 모든 패널은 shadow 가동 후
trade_events 누적돼야 데이터 표시(현재 빈 상태 honest)·net/비용=D2 후(현 gross R)·진입위치차트는 실 매매종목 있어야 차트.
**잔여 후속(데이터/봇 게이트)**: 동일일 후보↔진입 전환율 일별링크·오픈포지션 현재가/MFE 라이브 join(섀도우 in-memory
persist)·swing 청산일 정밀화(D7)·net 비용(D2). SSOT=docs/dashboard_redesign.md. **⇒ 대시보드 재설계 프로그램 완료.**
**다음(대표님 결정)**: 봇 가동(shadow)→대시보드에 실데이터 채우기 / DATA_LIFECYCLE D7→D2→D3(학습루프 완성) / D6
dashboard Gen2 백엔드 retire(흐름 완전정합).

**[2026-06-29 학습루프 D7+D2 완료 (대표님 "D7→D2→D3 / D6 진행하자")]**: DATA_LIFECYCLE §7 순서 구현(D0 완료 후).
**D7 durable 페어링 ✅**(`fe727ad`·swing/재시작 cohort 선결): `ShadowBook`(observe/counterfactual·현 가동 경로)에
in-memory book 영속+boot 복원 — `_persist()`(진입·관리 후 atomic write `<log_dir>/shadow_book.json`·fail-soft)·
`_restore()`(boot 복원·손상→빈 book fail-soft). 복원 포지션은 **이전 run trade_id 보존** → 새 run 청산 시 TRADE_CLOSED
가 그 trade_id 로 emit → build_closed_trades 가 ENTRY(run A)↔CLOSE(run B) 페어링 → CLOSED·cohort 편입(orphan 차단).
full Position(high_water/stop/qty/state) 보존. observe_loop 무변경(자체완결)·gitignore `shared/logs/**/*.json` 추가.
7테스트(cross-restart E2E·high_water·corrupt/persist fail-soft·full-exit 제거·재진입 dedup). **D2 KR 비용모델 ✅**
(`434642c`·realized_net/R 배선): `_build_closed_outcome` 가 compute_pnl_attribution 에 비용 전달 → net/R 산출(이전
None). commission=rate*(entry+exit notional 양측)·증권거래세=rate*exit notional(매도)·surtax=0(농특세 0.20% 번들·
이중계상 금지). slippage 미차감(DD-3 관측가 체결·paper 이중계상 차단; size-aware=봇-가동 후·원칙 G). cost_model 주입가능
(default DEFAULT_KR_COST). 3테스트+기존 stop_hit net=None→D2값 갱신. **pytest 4497→4507**(D7 +7·D2 +3)·회귀 0·ruff
clean·import smoke OK. 검수=self-reviewed, no cross-model(Codex 영구중단 2026-06-28). **다음=D3 cohort runner**(⚠️
최고위험·측정 크리티컬·세션분리): trade_events→build_closed_trades→build_cohort_stats + **계층 shrinkage 신규**
(global→style(DAY/SWING/EVENT)→playbook) + launchd EOD ~03:00 KST. ⚠️**D1 의존성 owner 결정 필요**: 계층 shrinkage 는
style 부모 키(playbook→style 매핑=D1 taxonomy)가 선결 — setup_archetype 자체는 이미 stamp(D0-S1)되나 *계층 키 파생*은
미구현. → D3 전에 D1(계층 키) 먼저 / 또는 D3-flat(기존 단일 shrinkage)부터. 그 후 D4 retention + D6 구조정리(Gen1 retire+
dashboard Gen2 이주). 잔여: paper 경로 비용/durable=paper 가동 시·대시보드 net 노출=별도 슬라이스. SSOT=flow/DATA_LIFECYCLE.md.

**[2026-06-29 학습루프 D3-flat cohort runner 완료 (대표님 "②D3-flat 먼저·실데이터 쌓이면 계층은 표본 늘어난 뒤")]**:
owner 결정=계층 shrinkage 없이 **기존 flat 1단 shrinkage 먼저**(표본 적은 지금 계층화 무의미·"shrinkage 는 정보를
만들지 못한다"·D1 taxonomy 선결 회피). 학습루프 마지막 고리의 **측정·리포트 절반** 물리 배선(trade_events→
build_closed_trades→build_cohort_stats→리포트). **신규 `engine/exit_attribution/cohort_report.py`**: `read_trade_events`
(jsonl→TradeEvent[]·read_jsonl 재사용 원칙D·**파일손상 raise**[무결성 표면화]·개별 record 구조위반 honest-skip+count)
+ `build_cohort_report`(**순수·결정론**·build_closed_trades+build_cohort_stats[flat shrinkage_k=10] 합성·D5 메타 각인
[run_id·git_sha·asof_session·created_at·mode]·summary funnel[total/closed/open/eligible/cohort_count/malformed]=빈-cohort
진단·**weights_applied=False**+note[원칙 G·measure-then-weight·가중 반영 봇-게이트]). **신규 launchd 래퍼 `scripts/
run_eod_cohort.py`**(--mode 기본 counterfactual=섀도우 활성·resolve_partition→`<log_root>/<mode>/trade_events.jsonl`·
**부재 no-op exit0**·출력=파티션 정합 `cohort_report_<date>.json`·봇-off read-only·네트워크/KIS/주문 무접촉·누적 원장
전체 집계 date=asof 스탬프). launchd plist `com.stockbot.v3.trader.cohort.plist`(평일 03:00 KST·§D3 오프타임) =
**🚨주인님 승인 대기**(scripts/launchd 보호경로·스크래치패드 보존·내용 완료보고). exit_attribution __init__ 가산 export.
신규 테스트 15(round-trip writer→reader·malformed skip+count·corrupt raise·2-setup 집계·OPEN/realized_r결손/None-setup
제외·결정론·shrinkage passthrough·script E2E 리포트쓰기/no-op/invalid-mode). **pytest 4507→4522 회귀 0**·ruff clean·
import smoke OK·no-op 스모크 실증·trade-inert grep(ranker/family/order 무접촉). 검수=self-reviewed, no cross-model
(Codex 영구중단·order_loop 무접촉 offline analyzer 잔여위험 낮음). SSOT=flow/10/plan/04_cohort_runner.md·DATA_LIFECYCLE
§5 D3. **다음(DATA_LIFECYCLE §7)**: D4 retention(클래스별 티어·날짜파티션 cross-day span·launchd 멱등배치) + D6 구조정리
(Gen1 retire+dashboard Gen2 이주). ⚠️**잔여**: 계층 shrinkage(D1 taxonomy 선결+표본 누적 후)·weight-flip(forward
유의성 셋업당 n≥100·봇-게이트)·paper 경로 동형 cohort(paper 가동 시). 또는 대표님 봇 가동(shadow)→forward 데이터 축적.
**+ launchd plist 설치 완료**(`com.stockbot.v3.trader.cohort` 평일 03:00 KST·주인님 승인·bootstrap+kickstart 검증 no-op exit0).

**[2026-06-29 D4 retention 구현계획 작성 (대표님 "D4 날짜파티션 retention" 선택·코드0 plan만)]**: D3 다음 = §7 D4.
자료조사(실코드): 트레이더 jsonl **전부 단일 누적 append 파일**(trade_events·alerts·risk_score_log·rvol_band_log·
reconciliation_log) → 클래스별 age-retention **구조적 불가**(파일 일부삭제 불가·활성파일 압축=append race). 기존
housekeeping.py=jsonl 미접촉·수동·미스케줄. **owner 결정=날짜파티션 방식**(`<name>-YYYY-MM-DD.jsonl`→닫힌 날짜
immutable→안전 압축/cutoff). ⚠️**활성 섀도우 sink 쓰기경로+cohort reader(D3)+D7 ShadowBook 인접=신중·byte-동작
보존·새 세션**. **plan SSOT=`flow/10/plan/05_retention_partition.md`**: ①writer 캡슐화(파티션을 writer 내부·call-site
무변경→order_loop/observe/shadow emit byte-동작 보존)·★date 소스=session_date(KST) 주입(hidden-clock 금지·결정론)
②reader span-glob(legacy 단일 ∪ 신규 `*-<date>.jsonl`·build_closed_trades 멱등 dedup·transition-safe 순서)
③scope 1차=trade_events만(학습루프·D3/D7/대시보드 의존)·나머지 로그=2차 ④retention 배치 `run_retention.py`+launchd
03:00(멱등 `.done`·압축은 닫힌 날짜만·trade_events 무한보존 삭제금지). 구현순서 D4-S1 reader 관용화+S2 writer 파티션
(원자적·order-path 인접 검수 최상)→S3 배치+launchd→후속 나머지 클래스. gitignore `*.gz` 미커버=S3서 추가. **코드
변경 0(plan 문서만)·pytest 4522 무영향**. **다음 세션=D4-S1+S2 구현**(reader span-glob+trade_events writer 날짜파티션·
byte-동작 보존·round-trip·자체 deep-review order-path 렌즈). 또는 대표님 D6/봇 가동 선택.

**[2026-06-29 D4-S1+S2 구현 완료 — trade_events 날짜파티션 writer + reader span-glob (`0a7023a`·대표님 /goal D4→D6)]**:
reader 관용화(S1)+writer 날짜파티션(S2) 원자적(전환-안전). **journal_writer**: `trade_events_filename(session_date)`
파일명 1소스(date 포맷 검증 fail-loud)·`TradeJournalWriter` session_date 키워드(**None=legacy byte-identical default**).
**cohort_report**: `trade_event_partition_paths`(legacy 단일 + `*-<date>.jsonl`·결정론 정렬·.gz 미포함=raw-only) +
`read_trade_events_span`(파일별 malformed 합산·손상 raise). **date 소스 = run context trading_date(KST)**: ①order_loop=
부팅 sink None 생성 + **order_tick 매 틱 `journal.bind_session_date(trading_date)`**(이미 산출한 trading_date 재사용=
now_fn 추가 read 0·per-tick 1-read 불변식 보존·cross-midnight 자동 회전·순수 경로 스왑 I/O 0·same-date no-op=_seen 보존)
②ShadowBook=부팅 초기값 + **consider_entry/manage 매 패스 `_rotate_partition(now)`**(★observe 24/7 데몬=session gate 는
entry 만·consider_manage 는 매 패스→overnight swing 관리 자정 횡단→회전 필수·`now` 주입 결정론). 소비처 전환: run_eod_cohort
(span)·dashboard ShadowPerfReader(span·라이브 UI 라 손상 honest-skip 유지=cohort raise 와 대비). **order-path 가산성**:
주문/체결/realized 무변경(sink 파일명만 회전)·`test_journal_sink_does_not_change_order_path`(rep_a==rep_b). **검수=자체
v3-safety-reviewer(order-path blind·5 claim 전부 confirmed·CRITICAL/MAJOR 0·byte-additive·ShadowBook no-rotate MINOR→
per-pass 회전으로 해소)**; `self-reviewed, no cross-model`(Codex 영구중단 [[feedback-no-codex-20260628]]). 신규 테스트 28
(filename·partition discovery·span·cross-day 페어링·sink bind 회전·ShadowBook D4xD7 E2E·dashboard span/corrupt-tolerant)·
**pytest 4522→4549 회귀 0**·ruff clean·import smoke. 정직 잔여: D7 ShadowBook 복원은 shadow_book.json(단일 state) read=
trade_events span 무관(plan §2 표현 정정). SSOT=flow/10/plan/05·DATA_LIFECYCLE §5 D4. **남은 D4=S3 retention 배치+
launchd(압축/cutoff·멱등·trade_events 삭제금지·dry-run·활성 파티션 mtime 가드)·나머지 로그 클래스 파티션·reject parquet**.
**다음(대표님 /goal)=D6**(Gen1 retire[TradingLoop→EventLogWriter 4 event_logs·라이브 死] + dashboard Gen2 백엔드 이주[옛
state_reader/shadow_reader paper_order_log → trade_events]·대시보드에 섀도우 데이터 표시). 또는 봇 가동(shadow).

**[2026-06-29 D6 Gen1 retire 완료 — 죽은 TradingLoop/EventLogWriter + dashboard 라우트 제거 (`427c73b`·대표님 /goal "전체
retire 이번 세션")]**: ⚠️**프레이밍 정정**: 대표님 D6 목표 "대시보드에 섀도우 데이터 표시"는 **이미 D4로 충족**(dashboard
`/api/shadow_perf`→`ShadowPerfReader`가 Gen2 trade_events 읽고·D4 span-glob 으로 전 파티션 픽업). 남은 D6 = **검증된-죽은
Gen1 hygiene**. **삭제 전 맹신금지 검증**(원칙 E·grep): `TradingLoop(`·`EventLogWriter(` production 인스턴스화 0(tests-only)·
`/api/orders`·`/api/events` 프론트 소비 0(index.html grep 0). **제거**: ①orchestrator.py TradingLoop(520줄)+TickReport+
frozensets+무거운 import 19개 → **`LoopParams`만**(라이브 order_loop import·stable path 보존·docstring 갱신) ②event_logs.py
`EventLogWriter` 제거 → MissedWinner 계약+4 log-name 상수 보존(shadow_reader/state_reader 가 상수 참조) ③dashboard 죽은
라우트 `/api/orders`·`/api/events`+`DashboardReader.orders()/events()`+`_EVENT_SOURCES`+`_tail`+`DEFAULT_EVENT_LIMIT` 제거
(state()만 잔존) ④죽은 테스트: `test_trading_loop.py` 삭제·`test_event_logs.py`=MissedWinner 계약만·`test_dashboard_routes.py`
=orders/events 제거. risk/models.py 스테일 주석(TradingLoop→capital_accounting) 정정. **검수=자체**(dead-code retire·order-path
무관·full suite+import smoke+residual-ref grep 가 검증): **pytest 4549→4524**(−25=삭제된 dead-code 테스트·회귀 0)·ruff clean·
import smoke OK·`self-reviewed, no cross-model`(Codex 영구중단). 잔여 ref grep 클린(OrderTickReport=별개 라이브 심볼). SSOT=
DATA_LIFECYCLE §5 D6. **⇒ D4-S1+S2 + D6 (대표님 /goal) 완료.** **다음(대표님 결정)**: D4-S3 retention 배치+launchd(압축/
cutoff·trade_events 삭제금지·활성 파티션 mtime 가드)·나머지 로그 클래스 파티션·reject parquet / 또는 봇 가동(shadow)→
forward 데이터 축적 → 대시보드 실데이터 채우기.

**[2026-06-29 D4-S3 retention 배치 완료 — trade_events 날짜파티션 gzip 압축 (`97e79fc`·대표님 /goal)]**: 순수 planner
`engine/exit_attribution/retention.py`(`RetentionPolicy`·`plan_file`/`plan_partition_dir`·결정론·I/O 무접촉) + 래퍼
`scripts/run_retention.py`(os.stat mtime + gzip/unlink·**dry-run 기본**·`--apply` 시만 변경·`--today` 주입 결정론·.done 멱등
마커·전 RunMode 파티션 순회·READ 외 네트워크/주문 무접촉). **trade_events 삭제 금지 코드-집행**: `TRADE_EVENTS_POLICY.
delete_after_days=None` → DELETE 액션 0(+`plan_partition_dir` assert 로 영구보존 불변식 재확인)·90d後 gzip 압축만(가역·
gunzip 복구). **활성 가드 2중**: 파일명 date >= today **OR** mtime date >= today → SKIP_ACTIVE(장수명 데몬이 닫힌-date 파티션
append 방어). **legacy 미접촉**(date 없는 `trade_events.jsonl`=닫힘 판정 불가·planner 미매칭). **.gz=아카이브**(raw-only reader
미포함=90d+ 데이터 rolling cohort 밖·plan §39 결정). gitignore `shared/logs/**/*.gz`+`.retention/` 추가. 안전 self-review:
유일 unlink 2경로=`_compress`(.gz 기록 後·데이터 보존)+DELETE 분기(trade_events 미진입). 신규 28테스트(policy 검증·planner
전 분기·script dry-run/apply/active-guard[오늘 date+최근 mtime]/never-delete/멱등 .done/legacy/no-op/invalid)·**pytest
4524→4552 회귀 0**·ruff clean·import smoke·실 shared/logs dry-run no-op(compress=0=90d+ 데이터 없음). 검수=`self-reviewed,
no cross-model`(Codex 영구중단·order-path 무관 batch·never-delete 불변식 테스트+assert+dry-run 기본). 🚨**launchd plist=
주인님 승인 대기**(스크래치패드 `com.stockbot.v3.trader.retention.plist`·평일 03:30 KST=cohort 03:00 後 순서보장·--apply·
scripts/launchd 보호경로). **남은 D4=나머지 로그 클래스(alerts/risk_score/rvol_band/reconciliation) 날짜파티션 + reject
parquet 롤업(후속 슬라이스)**. SSOT=flow/10/plan/05·DATA_LIFECYCLE §5 D4. **다음(대표님)**: 나머지 로그 클래스 retention /
봇 가동(shadow)→forward 데이터 축적 / plist 승인. **+ launchd plist 설치 완료**(주인님 승인·bootstrap+kickstart 검증
runs=1·exit0·no-op compress=0).

**[2026-06-29 D4 후속 — 나머지 로그 클래스(4) 날짜파티션 + reject gzip retention (대표님 /goal·owner "4개 전부+reject gzip")]**:
3 커밋. **공통 헬퍼 `engine/shared/utils/log_partition.py` 1소스화**(`886e294`): dated_log_filename/partition_paths·
kst_partition_date(UTC→KST·naive/bad→None)·dated_partition_path·append_dated_jsonl(record-ts 자기-라우팅). trade_events_filename/
trade_event_partition_paths 위임(behavior-preserving·기존 테스트 가드). ①**risk_score/rvol_band**(`886e294`): DynamicThresholdTracker
record(partition_date=trading_date) 날짜파티션 write + get_threshold/sample_count span read(legacy+날짜 chronological·
rolling-window `[-window:]` 선택 불변 → **threshold 값 불변** test_threshold_invariant_partitioned_vs_single 증명)·호출부
RiskScoreTracker/RvolBandClassifier partition_date 전달·RISK_SCORE/RVOL_BAND_POLICY(compress30/delete90·텔레메트리 raw drop·
rolling-window 라 최근 미압축만 읽어 임계 무영향). **order/activation-adjacent**(risk 사이징·rvol activation 게이트)이나 threshold
불변=동작 보존. ②**alerts/reconciliation**(`04def7b`): write-only audit를 **record-ts 자기-라우팅**(append_dated_jsonl=write
시점 at_utc stamp + 그 KST 날짜 파티션·**per-tick bind 불요**·24/7 데몬 cross-midnight 자동 정확)·make_alert_sink(out_telegram·
fail-soft 보존)+order_loop/observe reconcile finding_sink·ALERTS(c7/d30)·RECONCILIATION(c30/no-delete)·기존 알림 테스트 span
읽기 갱신. ③**reject_records**(`8813f75`): 이미 KR_<date>.jsonl 파티션 → RetentionPolicy.separator("_") 일반화 + REJECT_POLICY
(c90/d180)·run_retention (디렉토리,정책) targets 재구조[모드파티션×log정책 + reject_dir(--reject-dir·모드무관)]·gitignore
reject .gz·parquet=후속(pyarrow dep·owner gzip 우선). 신규 28테스트(log_partition 12·threshold 불변·alerts/reconcile partition·
multi-class+reject retention)·**pytest 4552→4578 회귀 0**·ruff clean·import smoke. 검수=`self-reviewed, no cross-model`
(Codex 영구중단·threshold-invariance 테스트가 order-adjacent 안전 증명). ④**reject parquet 롤업 ✅(`9650fe2`·graceful-optional)**:
goal 'reject parquet 롤업' 충족 — owner gzip dep-free 결정 존중 위해 **pyarrow 선택 의존**(`reject_rollup.py`: 순수
build_reject_rows[중첩→JSON 평탄화]·merge_dedup[first-wins·scan_id/symbol/reject_time 결정론] + parquet I/O[pyarrow lazy];
run_retention `--parquet-rollup` 옵트인·압축/삭제 前 실행=raw 보존 後 cutoff·pyarrow_available 선체크 → **미설치 graceful
skip**=배치 생존·exit0·gzip 그대로). 누적+dedup 으로 **180d raw drop 後에도 parquet 이력 보존**. gitignore .parquet. 신규
6테스트(평탄화·non-dict skip·merge first-wins·누적 보존[importorskip]·graceful skip·pyarrow write)·**pytest 4578→4582
(+2 skip pyarrow)**·ruff clean·실 dry-run graceful 확인. parquet 활성화=`pip install pyarrow`(owner 선택). **⇒⇒⇒ D4 retention
완전 완료**(S1 reader·S2 writer·S3 배치+launchd·후속 5 로그 클래스·reject parquet 롤업). SSOT=flow/10/plan/05·DATA_LIFECYCLE
§5 D4. **남은**: 계층 shrinkage(D1 taxonomy·optional). **다음(대표님)**: 봇 가동(shadow)→forward 데이터 축적 / D6 잔여 / 새 트랙.

**[2026-06-29 섀도우 봇 가동 점검 → 진입 제약 진단 → 슬라이스 1 완료 (대표님 "봇 가동시키면서 체크")]**: shadow
모드 가동(`restart_bot.sh start`·MODE=shadow)으로 observe_loop 실시세 점검. **부팅 전 경로 정상**(discord_bot Gateway·
trader_observe KIS 인증 auth_ok·counterfactual 파티션·주문 0·kospi_regime bull·자동스캔 catch-up→후보 37). 🚨**진입
0 진단**: 모든 후보 would_trigger=False. 근본원인 2(코드+로그+데이터 추적): **①activation_required union(AND) 차단** —
`activation_policy.baseline_conditions`가 후보의 여러 candidate_type 게이트를 union → 멀티-type 후보(INTRADAY_ORB+
SWING_BREAKOUT+EVENT_DRIVEN…)가 orb_hold(orb_high 0/37 부재)·catalyst_confirm(catalyst_age_sec assemble_signals
미배선)까지 required → 영구 NA(activation_engine: required 중 non-PASS면 PENDING) → would_trigger 영구 False. 후보는
'ORB 또는 스윙'(OR)인데 게이트는 AND. **②spread_ok 호가 미배선** — observe `with_depth=False`(observe_loop:1381·
rate-limit 절약) → snapshot.bid/ask None → spread_bps None → spread_ok 영구 NA(order_loop도 동일 게이트). 둘 다 NA라
모든 후보 영구 차단 = "시스템 전체 진입 불가"(observe만 문제 아님). 대표님 결정: type별 차별화 + 호가 함께 배선, 슬라이스
1→2→3(대시보드 시나리오 명시)→4(종목코드→한글명) 순서. **슬라이스 1 ✅ (`150d3f0`·order-path 진입로직 무변경=scanner-시점
게이팅·최저위험)**: merge_activation_conditions/baseline_conditions에 `available_levels` 게이팅 — 신호-의존 트리거
(orb_hold←orb_high·pre_range_hold←premarket_high·catalyst_confirm←catalyst_age_sec)는 그 정적 신호가 후보 key_levels에
실제 있을 때만 required(없으면 영구 NA 차단 방지). **안전 게이트 spread_ok는 게이팅 대상 아님**(항상 유지·무력화 금지·
호가는 슬라이스2). 라이브 트리거(rvol_confirm/vwap_control) 무관(진입 시점 평가). available_levels=None=기존 동작(하위호환).
catalyst 인프라 생기면 자동 부활(AB-0004). candidate_ranker:381이 frozenset(key_levels) 전달. 신규 테스트 5·**pytest
4582→4587 회귀 0**·ruff clean. 자체 narrow-verifier 4 불변식 TRUE(하위호환·spread_ok 항상유지·orb_high 유무별 orb_hold·
existing 게이팅)·self-reviewed, no cross-model([[feedback-no-codex-20260628]]). **통합 검증(원칙 G·재스캔)**: orb_hold
37→0·catalyst_confirm 12→0, spread_ok/rvol_confirm/level_respect 유지. **다음 세션=슬라이스 2 호가(bid/ask) 배선**(observe
with_depth=True→spread_ok 실제 평가→진입 열림·poll budget 2배 rate-limit 관리·order-path 인접 deep-review 최상). 그 후
슬라이스 3(대시보드 시나리오 유무 명시)·4(종목코드→한글명). 봇은 점검 후 정지(진입 0이라 데이터 무축적).

**[2026-06-29 진입게이트 슬라이스 2 ✅ 호가 배선 + shadow MAX_POSITIONS 캡 (대표님 "deep-review 최상 강도 진행")]**:
observe `with_depth=False→True`(observe_loop main()). snapshot.bid/ask 라이브 폴링 → assemble_signals spread_bps 도출
→ **universal spread_ok 실제 평가**(이전 영구 NA → activation PENDING → would_trigger 영구 False). order_loop은 이미
with_depth=True → **parity 맞추기**. **order_loop.py(실 주문경로) 무접촉 diff 0**(observe=read-only/counterfactual·주문/
체결/사이징 코드 없음). 폴 예산 env `OBSERVE_CALLS_PER_TICK`→`OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK` 개명(레거시 폴백·
기본 8·단위=스냅샷·depth면 콜 2배). **🔑 결정적 통찰(deep-review 적출)**: with_depth 플립이 그동안 휴면
(would_trigger 영구 False → shadow_lifecycle 한 번도 실행 안 됨)이던 **shadow 반사실 거래 경로 전체를 처음 가동**.
**deep-review 최상(자체 하니스 53 agent·order-path 렌즈·멀티보트 refute·loop-until-dry·self-reviewed no cross-model
[Codex 영구중단]) → 11 confirmed(MAJOR 2·MINOR 4·NIT 5)**, 전부 맹신금지 실코드 대조. **대표님 결정=권장안(캡+테스트
지금·나머지 전용 후속)**. ⟶ **지금 수정 4건**: ①ShadowBook **MAX_POSITIONS 캡**(shadow_lifecycle.py consider_entry·
order_loop `RiskEngine._chk_max_positions` 정확한 미러[새 심볼∧open≥max 차단·consider_manage 무영향]·env MAX_POSITIONS/
RiskParams 단일소스·**MAJOR-1 무한누적+force-poll HOT-cadence starve 근원 차단**·MINOR shadow parity 동시 해소)
②main() 콜사이트 테스트(with_depth=True+env 체인 캡처·build_observe_runtime default True라 revert해도 green이던 갭 차단)
③주석 정확성(rate-limiter=reactive backstop·proactive cap OFF·sequential latency가 실제 pacing) ④spread 테스트 과결정
would_trigger assert 정리(rvol NA가 강제 → spread 신호 0). **pytest 4587→4597**(신규 10: spread 3·main 4·cap 3)·ruff
clean·import smoke OK·order_loop.py diff 0 실증. **다음=슬라이스 2.5(라이브 shadow 가동 전 필수 게이트·전용 세션) =
shadow 충실도 하드닝**: ⓐ**PULLBACK_LIMIT 시장가 진입**(MAJOR-2·`_TRIGGERING_INTENTS`에 PULLBACK_LIMIT → would_trigger →
shadow가 snapshot.price[앵커 위] 즉시 진입; order_loop은 앵커 resting limit·풀백 시만 체결 → 팬텀 진입+per_share_risk
오가격→풀백 cohort 양방향 왜곡) → resting-limit 반사실 모델링(stateful) ⓑ**emit-before-persist 재시작 청산 이중계상**
(MINOR·D7·event_id가 관측 fill 가격 포함→replay dedup 실패) → deterministic event_id ⓒ**kill-switch 빈 워치리스트 거짓
표시**(MINOR·pre-existing 대시보드·depth 무관). NIT 5(레거시 env 재해석·depth 실패 backoff 부재 등)=수용/주석. ⚠️봇 정지
상태라 즉시 데이터 오염 없으나, 라이브 shadow 전 슬라이스 2.5 안 하면 cohort 오염(원칙 G). 그 후 3 대시보드 시나리오·4 한글명.

**[2026-06-29 진입게이트 슬라이스 2.5 ✅ PULLBACK_LIMIT resting-limit 모델링 (대표님 "풀 resting 모델링 강행")]**:
deep-review가 슬라이스 2(호가)를 검수하며 with_depth 플립이 휴면 shadow 거래경로를 처음 가동시킴을 적출 → 잔여
MAJOR-2 = PULLBACK_LIMIT을 shadow가 snapshot.price(앵커 위)에 즉시 진입+오사이징(order_loop은 앵커 resting limit·
limit으로 사이징·풀백 시 체결). **대표님이 ground-truth 2회 이의제기(order_loop도 paper에선 limit~즉시체결·진짜 resting
L3는 probe-gated·원칙A) 후에도 "풀 resting 모델링 강행" 선택** → 원칙A 지키며(관측가 기반 체결·기존 limit_reaper 재사용·
명시 env 파라미터) 충실 구현. **신규**: `consider_arm_limit`(would_trigger PULLBACK_LIMIT→앵커에 `PendingLimit` ARM·
**round_to_kr_tick down 후 limit으로 사이징**=order_loop:2004 동형·즉시진입X·trade_events 0)·`consider_pending`(매 틱:
stale reap→풀백[price≤anchor] 시 앵커 체결[`_open` 공유·canonical 체결가]→보류)·MAX_POSITIONS=positions+pending
(committed·order_loop committed_open 미러)·D7 persist/restore pending+`PendingLimit.__post_init__` 검증·observe
force-poll(positions+pending)·`_run_shadow_step` 라우팅(manage→pending→arm/immediate). **deep-review 2R(53→90 agent·
order-path 렌즈·멀티보트·loop-until-dry) 27 confirmed(MAJOR 6) → 도입결함 5건 맹신금지 대조 후 수정**: ①**plan-invalidation
reap 제거**(buy LIMIT은 stop까지 가려면 limit 먼저 통과=이미 체결 → price≤stop을 '취소'로 처리하면 gap-down 손실 trade를
cohort서 삭제=상방편향[invariant④]·order_loop 2099-2111 확인 → 이제 price≤limit이면 체결, gap-down은 체결 후 manage가
stop-out=손실 기록) ②**per-symbol isolation**(`_run_shadow_step` `_guard` 래퍼 — 한 종목 poisoned 레코드가 전체 shadow
step을 매 패스 죽이지 않게·플랜 §5.4 계약) ③**clock-skew self-heal**(decide_stale_timeout이 미래 submitted_at에 raise→
consider_pending이 corrupt로 reap·poison-pill 영구화 차단) ④**PendingLimit.__post_init__**(손상 복원 거부) ⑤**호가단위
내림 적용**("exactly order_loop" 주석을 참으로). 신규 22테스트·**pytest 4597→4619 회귀 0**·ruff clean·import smoke·
**order_loop.py 무접촉(diff 0)**·기존 38 shadow 테스트 통과(IMMEDIATE byte-동작 보존). 검수=self-reviewed, no cross-model
(Codex 영구중단). SSOT=flow/10/plan/03·MULTI_SLEEVE_BOOK. **다음=슬라이스 2.6(라이브 shadow 가동 전 잔여 충실도 sweep·
전부 pre-existing D0 갭·deep-review 적출·봇 정지라 즉시 위험 0)**: ⓐ**session/holiday gate 미적용**(MAJOR·observe가
is_kr_continuous_session을 노트로만 쓰고 진입 게이트 미적용→마감auction/공휴일 진입·order_loop은 hard-block) ⓑ**frozen
position on perpetual price gap**(MAJOR·영구 가격결손 포지션이 manage/청산 안 됨→영구 OPEN+MAX_POSITIONS 슬롯 누수·
pending side는 2.5서 해소·position side 잔존) ⓒ**stop-source scenario vs ATR**(MINOR·shadow=scenario_stop, order_loop=
ATR sizer stop+support_floor→per_share_risk/R 발산·cohort 핵심지표) ⓓ**emit-before-persist 재시작 이중계상**(MINOR·D7·
deterministic event_id) ⓔ**zero slippage net-R 낙관**(MINOR·D2) ⓕ**exit-fill event_id collision**(MINOR·동일 qty·price
leg dedup·aggregate 무영향·per-leg audit만) ⓖ**kill-switch 빈 워치리스트 거짓표시**(MINOR·대시보드 derivation). 그 후
슬라이스 3(대시보드 시나리오 명시)·4(종목코드→한글명).

**[2026-06-29 슬라이스 2.6 6항목 완료 — shadow 실거래-충실 sweep (대표님 /goal "이순서로 2.6 착수 진행 완벽하게")]**:
north-star=[[feedback-shadow-faithful-to-live-20260629]] shadow 충실도 타깃=실거래(live)지 paper 아님(paper 가짜체결
버림)·net-R 좋으면 소액 실계좌 전환. 확정 순서 ③ slippage → ④ stop-source → ①② gate/lifecycle → ⑤⑥.
**③ slippage ✅ (`5417b2b`)**: MARKET 체결에 실거래 slippage(IMMEDIATE 진입↑·청산 SELL↓·LIMIT 0)·half-spread(라이브
bid/ask)+Almgren taker·flat fallback·Bouchaud size항 ADV부재 보류·net-R 이중계상0(체결가 내재)·apply_slippage 기본
False=byte-identical·main()=True. narrow-verifier 7/7 TRUE·신규5·pytest 4624. **④ stop-source ✅ (`5417b2b` 다음 미커밋→이 커밋)**: shadow가
scenario_stop 대신 order_loop과 동일 ATR sizer stop(`size_long`·atr_mult x atr·support_floor lowering·notional cap)
사용 → cohort R 분모(per_share_risk) 실거래 일치. ATR=obs.indicators.get_atr(D0-S4 가용)·support_floor=watch·
EntryEvalRow plumb·RiskSizer+SizingParams(SIZING_* env order_loop 동일 빌드)·nominal_equity(risk_amount=nominal R 예산
환산)·`_resolve_stop_qty`(sizer 주입=ATR / 미주입=scenario_stop byte-identical)·ATR 부재→no entry(order_loop 동형).
cohort R-multiple이라 qty 불변. ③④ 조합(프로덕션=slippage+sizer) 테스트 포함·신규8·pytest 4629·order_loop 무접촉.
**① session/holiday gate ✅ (`3af4572`)**: shadow entry/fill 을 _shadow_session_open(is_kr_continuous_session ∧
거래일캘린더 비휴장·fail-soft)으로 게이트(order_loop session_open 미러)·manage/reap 은 세션무관·ObserveRuntime.
trading_calendar(KrTradingCalendar opt-in·main True)·consider_pending session_open·신규4·pytest 4633.
**② stale-protection ✅ (`cf3d471`)**: ShadowPosition staleness+last_seen_price·consider_stale(blind 틱++·stale_ticks
이상 ∧ last danger zone[stop<last<=stop+proximity_r*R]면 _force_full_exit[DATA_STALE_FORCED_EXIT·마지막 관측가]·
아니면 held=order_loop _stale_protection ticks3·proximity_r0.5 미러)·_run_shadow_step blind→consider_stale·
_build_closed_outcome(exit_reason/tier 인자화 리팩터)·신규5·pytest 4638. **⑥ kill-switch ✅ (`b0a2510`)**: ObserveReport.
kill_switch_active 권위값 직접(gate reasons 역산 폐기·0후보 거짓표시 해소)·신규2·pytest 4639. **⑤ exit event_id 결정성
✅ (`14f17c8`)**: ShadowPosition.exit_leg_seq·청산 event_id (trade_id,leg) keying·price=None(가격독립)→replay dedup+
collision 해소·_emit_fill leg 파라미터·신규3·pytest 4642. **⇒⇒ 슬라이스 2.6 6항목 전부 완료**(③④①②⑥⑤·전부
order_loop.py 무접촉·apply_slippage/sizing_params 기본값 byte-identical=기존 테스트 보존·D7 persist 확장[staleness/
last_seen_price/exit_leg_seq]·검수=self-reviewed[③ narrow-verifier 7/7]). **⇒ 전체 2.6 통합 deep-review 완료
(`425f033`·94 agent·order-path·28 confirmed) → 도입/직결 결함 수정**: ①**MAJOR kill-switch 소스 미배선**(⑥는
report 권위값화만 했고 observe main 이 run_observe_loop 에 실 콜러블 미주입→default lambda:False→kill 영구 무시·
대시보드 OFF·shadow 가 kill 중 진입; order_loop처럼 매 패스 read_active(kill_switch.json) 콜러블 주입으로 해소)
②**MINOR stale 강제청산 slippage**(②_force_full_exit 무비용→③와 비일관·flat fallback 적용) ③**정직**(consider_stale
주석 "cohort 누락 차단" 과claim→DATA_STALE∈ALPHA_EXCLUDED 라 trade 기록되나 alpha 엣지 제외=order_loop 동형 정정).
신규2·pytest 4644. **2.7 잔여(전부 MINOR/pre-existing·봇 정지라 즉시 위험 0)**: daily-loss/cumulative-drawdown/gross
진입게이트(nominal-equity P&L 모델)·entry crash-before-persist orphan+divergent-replay double-leg(dual-write 하드닝)·
entry_arrival=slipped fill(slippage 귀속)·nominal_equity notional-cap 선택편향·테스트 커버리지(D7 partial-exit restart·
production config 통합·blind-stale wiring). **다음=2.7 잔여 / 슬라이스 3(대시보드 시나리오 명시)·4(종목코드→한글명)**.
봇 정지(데이터 무축적·라이브 shadow 전 충실도 sweep 완료=대표님 "결과 좋으면 소액 실계좌 전환" 게이트 충족 방향).

**[2026-06-30 전략 결정 — 국장 알파 살 붙이기 트랙 진입 (크립토 비교 후 대표님 결정)]**: 크립토 자매봇 매매과정
정밀 매핑(Explore+직접 정독)·비교. **결론**: 둘 다 7계층(observe→decide→risk→execute→manage→learn) 동일 골격이나
크립토는 **딥리서치→설계→구현으로 알파 살을 다 붙이고 가동**(graded conviction 진입·Half-Kelly+shrinkage·18 관리모듈
LIVE 배선·닫힌 학습루프). 주식봇은 **뼈대(engine/ 갈아엎기)+측정충실 shadow(슬라이스 2~2.6)까지·알파 살 미착수**.
⚠️**프레이밍 정정**(대표님 지적): 크립토가 "build-fast"가 아니라 *조기 가동→오염 데이터→갈아엎기* 중 = 조기가동이
실수(V2 사망·원칙 G와 동일). → 제 "봇 가동 먼저" 추천 **철회**. **옳은 방법=뼈대→딥리서치→설계→구현(살)→가동.**
**대표님 결정**: ①국장 알파 살 완성 → ②shadow 가동 실제작동 확인 → ③미장(별도 설계·V2 참조·시간대/API 성격 달라
국장에 끼워넣지 않음). 미장 지금 손대면 이도저도. **국장 살 프로그램**(foundational-first·한 세션 1컴포넌트·SSOT=
memory project-kr-alpha-flesh-track-20260630): **A graded conviction 진입+사이징**(고정-R→연속등급×fractional-Kelly+
소표본 shrinkage+scout tier=AB-0009/0008·크립토 grade/kelly ref·**시작 추천**)→B 능동관리 거버너(flow/09 배선+dynamic-TP
재앵커/reverse/persona·크립토 18 manage)→C scale-in/pyramiding(tranche_plan)→D multi-sleeve→E 학습 폐회로(shadow 가동
후 Stage-2). **2-Stage**(구조=문헌 prior 딥리서치→shadow 가동→실데이터 정합·크립토식)·살은 **shared decider 계층**에
지어 shadow+order_loop 공용·검수=자체 deep-review(Codex 영구중단). 코드 변경 0(전략 결정·memory/STATUS만). **다음=
A graded conviction 진입 딥리서치(대표님 시작점 확정 시).** 2.7 잔여(daily-loss/drawdown gate 등)는 살 프로그램 B/E에 흡수.

**[2026-06-30 뼈대 1:1 심층감사 + cosmetic 정리 (대표님 /goal "계층별 1:1 심층감사 4에이전트 + 빈디렉토리/validate_state regex
정리·완벽하게 문제없도록")]**: 크립토 동형 4-에이전트 병렬 계층별 design↔code 1:1 감사(①discovery/signals/market_context
②ranking/boundary/activation ③risk/entry/position/exit ④orchestration/measurement/shared/output). **총평=뼈대 구조 견고**:
HIGH 0·기능드리프트/placeholder/naked/fail-open/TODO 0·order-path 안전불변식 전수확인·출력채널(out_discord/out_telegram PyPI
shadow 회피·alert 비차단)·공유계약(candidate 금지필드 방화벽·trade_journal emit↔builder)·라이프사이클(retention/cohort/D2비용/
D7페어링) 정합. **적출=MED 1·LOW ~10**(거의 doc/comment drift). **맹신금지로 agent over-flag 2건 기각**(rvol_band docstring/
property=corroboration 메커니즘 activation_engine:114-147 실배선·tested accessor). **보완 완료(`95d65db`)**: conditions
죽은 _DEFAULT_TIER 제거·classify "overrides"→additive 주석·kospi_regime_feed+kis_index_records docstring(kospi_trend_ok
게이트 영구제거 반영·sibling 정합)·factor_snapshot 계약 정직화. ruff clean·테스트 무회귀. **🚨owner 액션 2건 → 둘 다 owner 승인으로 해소 완료**: ①**MED
factor_snapshot producer 배선 완료(`0719f1b`)**=scan_runner.run_scan_once/run_measurement_scan_once에 factor_snapshot_dir
파라미터(None=배선 전 byte-identical no-op) + build_jsonl_factor_snapshot_sink → durable 경로(capture_rejects)서 주입.
코호트 분리(reject 동일 규율): 거래=shared/factor_snapshots·측정 M-INTAKE=shared/measurement_factor_snapshots. orchestrator
now_iso 게이트+fail-soft 그대로·trade-inert. gitignore 추가·신규 테스트 2·전체 pytest exit 0·ruff clean. forward-IC
소비자(S4)는 봇 가동 후(measure-first·원칙 G). ②**validate_state.py PATH_IMPACT regex 정정 완료(`f098471`)**=stale
v3_trader/common→engine/ 경로(risk_sizer/position_manager/shadow_lifecycle/entry_decider under-tag 해소). validate_state.py가
manifest 해시-추적이라 owner가 manifest 재bless(owner-T1 승인경계·`!`로 직접 `manifest.py --generate` 실행)로 새 baseline
확정 → manifest --verify OK·test_aibrain_state green. (패치 보존본 scratchpad/validate_state_regex_fix.patch=적용됨). **🔭알파-살 트랙 최우선 기능항목 플래그**: level_respect가 resistance/support 둘 다 부재 시 NA 반환(conditions.py:252)
→ SWING_BREAKOUT/PULLBACK 후보가 레벨 없이 오면 영구차단 가능=slice-1 orb_hold 동형 over-block(대표님 "과한 차단게이트" 우려
직결·단 multi-key 의존이라 order-path-인접 기능변경=전체검수 단계 처리). 빈 디렉토리 정리(v3_trader/{runtime,loop,adaptive,
audit,risk,interface}=__pycache__ cruft 제거·git 무영향). 검수=self-reviewed, no cross-model. **⇒ 감사 + owner 액션 2건
(factor_snapshot 배선·validate_state regex+bless) 전부 해소·흠 0.** **다음=A graded conviction 진입 딥리서치(알파-살 트랙·
대표님 시작 확정 시).**

**[2026-06-30 대시보드 오픈 포지션 현재가+미실현손익 (대표님 요청·`2e35e38`)]**: shadow 진입 확인 후 대표님이 오픈
포지션에 현재가·수익/손실 표시 요청. ShadowPerfReader 가 shadow_book.json(ShadowBook D7 영속)의 last_seen_price
(observe 루프 관측 실시간 KIS가)를 trade_id 로 join → 현재가/미실현손익(gross)/미실현R/수익률% 산출. **별도 시세 피드 0**
(no-secrets 불변 보존). 현재가/entry 둘 다 유한값일 때만 산출·아니면 None(봇off·진입직후 미관측=정직). gross 전용
(net=D2 후) 정합·파일 부재/손상 fail-soft. index.html spOpenPos 컬럼 추가(cls/rBadge). 신규 테스트 2(round-trip·honest-None)·
ruff clean·node --check JS OK·import smoke. dashboard-redesign 잔여 "오픈포지션 현재가 라이브 join" 해소. 검수=self-reviewed,
no cross-model.
**[2026-06-30 대시보드 "—"/종목코드 후속 (대표님 버그 리포트)]**: ①**"—" 원인 = 대시보드 프로세스가 stale**(python -m
dashboard.app PID 월요일 기동 = 커밋 前 옛 ShadowPerfReader → current_price_krw 키 부재 → 프론트 "—"). reader 는 실
shadow_book.json 으로 정상 산출 검증(041830 인바디 +13731·111710 남화산업 +22534·trade_id 매칭 완벽) → **대시보드
재시작이면 해소**(코드 변경 불요). ②**종목코드→한글명 (`a4eb291`)**: TickerNameResolver(pykrx 무인증·시크릿 0·ScanReader
공유)를 ShadowPerfReader 주입 → 오픈/청산/근거 행 name 부착(미해결/무resolver=코드 fallback·백그라운드 채움)·index.html
symLbl(한글명+작은 코드). pykrx 실해결 확인(인바디·파마리서치·남화산업). 신규 테스트 2·ruff·JS·dashboard green.
**⚠️ 대시보드 재시작 필요**(두 수정 다 새 코드라 재시작 전엔 미반영). **다음=A graded conviction 진입 딥리서치(알파-살 트랙).**

─ 이하 직전 트랙(뼈대 통합·substrate) 산출 history ─
[2026-06-20 뼈대 통합 트랙 — flow SSOT 정착 + 지침 절차주의 폐기 (대표님 /goal)]
대표님 /goal: 봇 데이터수집 중단(결함 많은 상태선 무의미), **이론-완벽 뼈대 먼저**. 흩어진 거 다이어그램대로
연결→살→돌리며 사후튜닝. 목표=**최고 수익률**(안전 추구 아님). 단계 워크플로우=자료조사(flow/NN/research)→
구현계획(flow/NN/plan)→갈아엎기→검수(Codex+자체 둘 다 꼼꼼히)→보완→재검수. **이번 산출**: ①**진단**(발굴
스캐너=건강[엉킴 2: _build_ranked 다책임·시장맥락 5곳 분산], 실행=order_tick 733줄 god-function 압착,
**수익학습 루프[19 청산→attribution→04 환류] 물리 단절**[trade_journal·shared/events 부재], MISSING=시장맥락
단일레이어/Allocator/time-stop/carry-seed) ②**flow/ 12단계 체계 + 마스터플랜 SSOT**(`flow/00_OVERVIEW.md`:
뼈대지도·진단·통합순서·워크플로우·§7 골든불변식; Codex gpt-5.5 xhigh 검수로 사실오류 5건 정정[env 방화벽=활성
fail-closed·11 verdict배선·4-job명칭·9 WRITE 명시·Allocator 범위]) ③**자료조사 무기고**(twitter CLI·yt-dlp·
ollama웹검색·deep-research·GPT Pro·Massive Market Data)+**검수단**(Codex 5종·gemini·gpt-structure·deep-review·
narrow-verifier·서브에이전트)를 마스터플랜 §4에 박음 ④**검수 규율 3 SSOT**(`_SHARED_DOCTRINE`·`internal_review`·
`workflow.md`) 정리=검수 강화(order-path 강도 최상)·**attended 점화게이트/order-path 후순위/measure-first 절차주의
제거**(Codex 일괄검수 CRITICAL 0·검수 약화 0 확인 + MAJOR 보완 반영: _SHARED_DOCTRINE §5·internal_review §3/§6/§7·flow §0).
**03 진행**: 자투리 보완·커밋 완료 → 03 자료조사 2 Workflow(market_context 6 + 하락장 4주제, 2.2M토큰, `fd9ffef`) →
대표님 4결정(Q1 매물대유지·Q2 보수weight·Q4 board필드·Q3 하락장=차단X 긴TF지지 분할매수) → **market_context 1차 PR
완료·커밋(`6ca95fb`)**: scan-level MarketContext provenance(byte-identity·ranking-inert, Codex xhigh 검수 CRITICAL 0·
MAJOR 2 보완[from_dict tolerant·hard_block reason 검증], 신규테스트 20·전체 baseline 통과). **하락장 playbook
1단계 완료·커밋(`c049740`)**: 긴 TF(일봉+주봉) 지지 cohort — htf_support(zone producer·hold/broken/reclaim 상태기)·
compute_bear_accumulate(VALUE_PULLBACK ∧ HTF zone → BEAR_ACCUMULATE_NEAR)·ranker 배선(scanner-side·family={}·랭킹
inert·Mode A). Codex xhigh 검수 MAJOR 3 보완(주봉 포함 필수·zones 직접선택·avg_vol_window). 신규테스트 17·전체 통과.
**대표님 /loop 완전 자율권한(2026-06-21)**: 이론 완성까지 개입 없이 자율 루프·자가 업그레이드·매매흐름/파일 자율
재설계([[feedback-autonomous-loop-20260621]]). **flow/10 수익학습 루프 복구 진행(2026-06-21)**: trade_journal substrate
— 현 청산 경로(`_apply_exit_fills`)가 gross realized만 남기고 exit_reason/MFE-MAE/비용분해/entry snapshot을 버려
물리 단절. 자료조사 4(Workflow synth는 API 529 불발→메인 직접 종합, `d326dc6`) → **① 스키마**(`49cdaa4`,
common/contracts/trade_journal.py: ExitReason taxonomy 10·EntrySnapshot vs ClosedOutcome look-ahead 구조분리·
TradeEvent 멱등원장·make_event_id·common/quant PnlAttribution 컨테이너; Codex MAJOR 4 반영[feature_snapshot
look-ahead 가드·required fail-loud·nan→None·event_id canonical-JSON]) → **②③ 함수**(`9fd5a75`,
compute_trade_efficiency[Chande]+compute_pnl_attribution[6-way IS parent identity EXACT 테스트핀]; Codex MAJOR 2
반영[Excursions 부호 invariant·non-finite 검증]). 전부 pure·trade-inert·order_loop 무접촉(byte-identity). 각
전체 baseline 회귀 0. → **④ cohort 집계기**(`59076c7`, common/quant/trade_journal_cohort.py:
build_cohort_stats — setup별 expectancy_R/SQN/PF/payoff/net R·소표본 shrinkage·alpha_eligible 필터; Codex
MAJOR 1 반영[malformed R bool/str 오염·크래시 → _pnl_from_dict numeric 정규화 + 집계기 bool/비numeric 가드]).
자율 재설계: 빌더는 sink payload 의존이라 ⑤로 이동(dangling 회피·원칙 D), ④=ClosedTrade[] 입력 순수 집계기.
**flow/10 ⑤ 빌더+sink 판단**: payload 계약이 order_loop sink 구현에 의존(빌더 단독 = payload 추정·원칙 A
위반) → ⑤ 빌더+sink는 order-path 묶음(라이브 점화·마스터플랜 08/09 후)으로 보류. **flow/10 pure substrate
①②③④ 완성.** **04 _build_ranked 분해 완료**(`73cd8a3`, 마스터플랜 §3 item 3·엉킴#2 해소:
_merge_specialist_votes[책임3·4]·_tag_confluence_cohorts[책임5·6] 추출·byte-identity·Codex 직접실행 동일
실증·전체 baseline 회귀 0). **market_context 2단계 진행(시장 국면 인지=고수익)**: 자료조사(`10ff26d`, GPT Pro+grep 검증: index OHLCV
provider 부재·VKOSPI 부재·trend/vol 방법론) → **① trend_state**(`b26b596`, common/quant/market_regime.py:
SMA/Wilder ADX/Donchian 5-vote·ADX 강도게이트; Codex MAJOR[corrupt OHLC fail-closed _bar_ok]) → **②
volatility_state**(`68a93af`, realized-vol/ATR percentile·mid-rank·zero-disp guard·board 절대값 fallback;
Codex MAJOR 2[상수 RV panic 오분류 수정·research ATR percentile 축 추가]). 둘 다 pure·trade-inert·order_loop
무접촉·각 baseline 회귀 0. **③ build_market_context 배선 완료**(`8acd928`, index_bars optional → BoardContext
trend/vol/composite_regime + raw metrics provenance; index_bars None→stage-1 byte-identical[Codex MAJOR:
to_dict None-drop]; ranking-inert·board independence 확인). **market_context 2단계 pure substrate(자료조사
`10ff26d`+①trend `b26b596`+②volatility `68a93af`+③배선 `8acd928`) 완성.** **④ kr_flow_state 완료**(`1932639`, 외인/기관 수급 z-score→foreign_accum/distrib/neutral·primitive 입력으로
common 단방향 유지; Codex SOUND·MINOR 2). **market_context 2단계 sub-state 4축(breadth+trend+volatility+
kr_flow) 완성**(provenance·ranking-inert·각 byte-identity·forward 측정용 raw metrics 동결). **다음(자율)**:
index/flow OHLCV provider(라이브 fetch·KOSDAQ ticker probe=게이트)·sector/theme/microstructure sub-state는
봇 off서 보류. **05 boundary PIT 충족 확인**(asof_session=trading_date·code_sha=git_sha 이미 candidate_writer
주입·reject_tracker가 git_sha cohort 측정중; 추가 cutoff_ts/manifest는 후속). **Allocator 자료조사 완료**
(`bc48b0a`, flow/07: fixed-R 기본·Kelly 후속 ≤0.25·capital_accounting 선결·SHADOW·소형주 liquidity cap>alpha·
regime soft label; skeleton D/C0-6/CX-3 정합). **portfolio_allocator pure 완료**(`a8ef013`, common/quant/portfolio_allocator.py: 총 R 예산·drawdown
throttle·ranked-priority passthrough cap-dict·SHADOW·primitive 입력·order_loop 무접촉; Codex MAJOR 1[중복심볼
fail-loud]+MINOR 3[signed_drawdown_frac·zero_base 라벨·overflow 가드]). substrate-first로 ②를 ① 앞에 진행
(order_loop 무접촉이 긴 세션 안전). **liquidity cap 완료**(`cc0982c`, ADV 참여율·sqrt-law impact·소형주 보호·
order_loop 무접촉·Codex MINOR 2). **★Allocator pure substrate 완결**(`18c5e61` liquidity 통합 — 자료조사
+portfolio_allocator+liquidity cap+통합·notional 축소시 risk 비례·ranked 예산 재분배·Codex SOUND·MINOR
budget_passthrough). **deep-review 교차정합성 검수 완료**(`4d072ae`, ultracode Workflow 34 agent·6렌즈 →
substrate 7파일 confirmed 2 MINOR 하드닝[_opt_float non-finite·feature_snapshot defensive copy]). **★capital_accounting 추출 완료**(`cc3e64c`, plan `92cfad2`: order_loop._compute_gross_exposure+GrossExposure
→ v3_trader/runtime/capital_accounting.py·verbatim sed byte-identity·호출부 2곳·order_loop import만). Codex
/codex-safety(order-path) **byte-identity PASS**(CLASS/FUNCTION IDENTICAL·call-site 동일·import cycle 0·RG-M2
cap invariant 보존)·CRITICAL[untracked→git add]+MAJOR[test_gross_exposure import 갱신] 반영·baseline 회귀 0.
gross SSOT 분리=Allocator 선결 충족. **would_allocate SHADOW 배선 plan 작성 완료**(`e5c92f4`, flow/07/plan/02:
entry phase에 allocate_portfolio 순회前 1회·OrderTickReport.allocation_plan SHADOW 필드·주문 qty 무변경
counterfactual·검수단 명세). **★봇 off 단계 scanner-side pure substrate 대량 완성**(flow/00 §3 진척 `8321d35`:
item 1·2·3·5·9 ✅). **★time-stop governor 순수 decider 완료**(`912d921`, flow/09 — MISSING 4종[시장맥락·
Allocator·time-stop·carry-seed] 중 time-stop 채움): v3_trader/position/time_stop.py `compute_time_stop` —
dead-money **조건부 vertical barrier**(López de Prado triple-barrier 라이브 적용; INITIAL_RISK ∧ bars≥stall_bars
∧ mfe_r<min_mfe_r → TIME_EXIT[ExitReason.TIME_STOP]). protective stop=loser·trail/TP=winner가 비우는 중간
(기회비용)을 회수=자본 재배치(수익 직결). MFE 게이트가 모든 분기에서 winner 보호·current_r record echo만·
honest-None·계약위반 fail-loud·order_loop 무접촉(invalidation.py 선례). 자료조사·plan flow/09/{research,plan}.
검수 둘 다: Codex gpt-5.5 xhigh 2R(MAJOR[StrEnum 값-동등 footgun raw "initial_risk"→live exit] 수정·최종
sound CRITICAL 0) + ultracode Workflow deep-review 23 agent(3 confirmed→**Design 1 수렴**: MFE-독립 hard
horizon이 high-MFE INITIAL_RISK winner flush[실코드 order_loop.py:954-961 검증]→max_bars 제거 단일 stall·
min_mfe_r>0 강제[stall unreachable footgun]). 테스트 37(winner-protection-at-horizon 회귀핀)·4285 passed·회귀 0.
**★MFE-armed breakeven stop(giveback 보호) 완료**(`b6052dd`, flow/09 — time-stop과 짝): stop_manager.
arm_breakeven_stop — pre-TP1 giveback 갭(현 체인은 breakeven=TP1만·trail=RUNNER만 → INITIAL_RISK서 +0.9R가
-1R로 1.9R swing 무방비) 차단. mfe_r≥arm_r면 stop을 entry+lock_r·R(=breakeven)로 raise_only. 순수 stop
geometry(order_loop 무접촉). ⚠️정직: breakeven stop은 보편적 선 아님(Kaminski&Lo)→측정 도구·forward가 net
expectancy 개선 입증해야 live(원칙G)·BE-lock/MFE-giveback/ATR-Chandelier 3정책 SHADOW 비교는 plan에. 검수
둘 다: Codex CLEAN(해석점→config-first) + deep-review 23agent 2MINOR[entry/per_share_risk 미검증→nan silent
no-op·+inf 강제청산·음수R loss-lock→geometry 무조건 fail-loud 가드]+NIT 반영. 테스트 36·전체 4321 passed·회귀 0.
**하락장 1단계-3 support_zone_state 배선 완료**(`3c58c9b`, 대표님이 트리로 띄운 dangling 해소): compute_support_
zone_state(hold/broken/reclaim)가 빌드·테스트만 되고 소비처 없던 것 → htf_support.compute_support_zone_state_tags
+ candidate_ranker._tag_value_cohorts 배선(SUPPORT_ZONE_{HOLD,BROKEN,RECLAIM} cohort 태그=BEAR_ACCUMULATE
층화·family={}·랭킹 inert·look-ahead-safe). Codex CLEAN. 테스트 4신규·4325 passed. **하락장 1단계(htf_zone·
bear_accumulate·support_zone_state) scanner-side 완성.** (1·2단계 ranker 배선은 c049740에 이미 완료였음 — 트리
정정.) **대표님 브리핑 지침(2026-06-21)**: 보고는 깔끔한 트리(✅/⬜·테스트수·다음) — [[feedback-briefing-format-tree]].
**flow/09 통합 배선 청사진 완료**(`cc4b0da`, plan/02): ATR-Chandelier 신규 검토→**기존 common/quant/chandelier.py
존재**(LeBeau·backtest 배선)→신규=중복(원칙D)+parity 깨짐, MFE-giveback trail②도 =기존 trail_stop 수학적 동일
→ **exit/stop 영역 포화·추가 governor 중복**. 대신 통합 청사진(메타 단일확장 ManageContext[bars_held·mfe_r 공유·
atr]·우선순위 체인+상호작용 해소[arm_r<tp1_r·time-stop⊥giveback mfe 배타·chandelier vs fixed-R=max]·SHADOW 승격
게이트·chandelier parity·배선 순서). **⇒ flow/09 pure substrate 완비**(기존 protective/TP/trail+chandelier +
신규 time-stop/giveback). Codex 자문 기반(thread 019ee95a). 코드 무변경.
**★변곡점 확정(2026-06-21)**: 봇-off **신규-기능** substrate 완전 소진·item-by-item 검증(ATR-Chandelier=기존
chandelier.py 중복·MFE-giveback trail=trail_stop 동일·carry-seed=오케스트레이션 결합+thesis_store 중복·05
cutoff_ts=created_at_utc가 이미 look-ahead 앵커[thesis_tracker:218] 중복). 11모듈 정합 검증(dangling0·mfe_r drift0).
대표님 결정 알림 전송. **봇-off는 신규기능→사전-라이브 안전 하드닝으로 전환.**
**order-path 통합 감사 완료**(`cf34444`, plan/02 §3.5): 통합 청사진을 order_loop 실제 manage-tick과 대조(Codex
/codex-safety thread 019ee9a6+실코드 전건 검증) → **5 HIGH 통합위험 적출**(①TIGHTEN_SL이 working-BUY gate 우회
→entry-terminal 게이트 ②_grow_position VWAP 재도출+high_water monotonic→성장중 mfe_r 불안정 ③bars_held finalized
기준 ④_manage_position local catch 없음→메타 fail-soft·I/O금지 ⑤giveback-before-TP1 선점→TP1 우선)+blocking
(TIME_EXIT≠PositionAction→FULL_EXIT 변환). attended 배선 전 위험 사전제거. 코드 무변경.
**would_allocate entry-path 통합 감사 완료**(`e782c6a`, flow/07/plan/02): Codex thread 019ee9c1+실코드 전건
검증 → **6 통합위험**(①ranked 전체 upfront sizing 불가[entry_px per-candidate 확정]→scope-limited·base_risk=
qty·per_share_risk ②allocate ValueError+local catch 없음→fail-soft ③SHADOW report-only ④start-of-tick
counterfactual 라벨 ⑤open_risk=managed+open_buys ⑥equity 재사용). 2 HIGH 사전제거. 코드 무변경.
**08 order_tick 분해 plan 완료**(`27f7ee8`, flow/08/plan/00): god-function(733줄) 4-phase 맵(SYNC/PROTECT/
ASSESS/ENTRY·실측 라인)·**shared-state 의존 그래프**(managed dict in-place·ledger·로컬 누적=byte-identity
핵심난제)·점진 verbatim 추출 전략(capital_accounting 선례)·CX-2 보존. 실행=attended·governor 배선 後.
**flow/10 ⑤ sink+builder plan 완료**(`e123717`): 학습루프 물리 단절 복구 spec — order_loop fill 경로 가산 emit
(EntrySnapshot/STOP_MOVED/EXIT_SIGNAL/TRADE_CLOSED+ClosedOutcome)·reason→ExitReason 매핑(stop_hit→current==initial
PROTECTIVE/TRAILING)·trade_id 페어링·builder(events→ClosedTrade→cohort④)·payload 계약으로 빌더 dangling 해소.
19 청산→attribution→04 환류 연결. 가산 sink·byte-identity·fail-soft.
**⇒ attended-prep 4 plan 완비**(flow/09 manage·flow/07 entry·flow/08 분해·flow/10 ⑤ 학습루프) — 봇 가동 시
governor 배선·Allocator SHADOW·order_tick 리팩토링·학습루프 sink 전부 spec+통합제약 준비 완료.
**capstone: attended 구현 프로그램 교차정합·순서 완료**(`1ba5583`, flow/ATTENDED_PROGRAM.md): 4 plan을 하나의
일관 프로그램으로 통합·**교차정합 충돌 1건 적출·해소**(flow/10 EntrySnapshot "첫 build" emit이 _grow_position
VWAP 재도출과 충돌→entry-terminal finalize 정정·flow/09 게이트와 공유)·공유계약 5건·마스터 순서(분해→공유계약→
sink→governor SHADOW→측정후 승격).
**다음(자율)**: **봇-off attended-prep+capstone 완비**. ⚠️**builder 봇-off 판단 정정(원칙A)**: from_dict는 전
타입 존재하나 **어느 event가 EntrySnapshot 담는지 규약 부재**(구현 enum에 snapshot 타입 無·research는 다른
taxonomy POSITION_OPENED/PATH_SNAPSHOT=불일치) → builder는 sink와 event-taxonomy 함께 결정해야(단독=추정) →
**builder=attended**(봇-off 아님). **진짜 봇-off CODE 잔여=flow/08 order_tick 분해**(byte-identity·capital_accounting
`cc3e64c` 선례=Codex 직접실행 대조로 봇 미가동 검증 가능·동작불변). 그 외 고가치=attended 배선+봇 가동 SHADOW→
**대표님 봇 가동 결정**. 봇-off 신규기능=한계(중복/marginal). flow/00 §3. 봇 off.

## aibrain STATUS 커서 아카이브 — 2026-07-03 R-트랙 마감 이관 (verbatim)

**[2026-07-03 D0·Q2·D1 구현+검수 완료 (Opus 구현 세션) — 다음 D3 사다리+앞당김]**
대표님 지시: 설계(Fable)→구현(Opus) 분리. 구현 스펙 = `flow/13_strategies/01_IMPL_SPEC.md`(D0/Q2/D1/D3/Q3).
**D0 구조 스톱 훅 ✅**(`8f030e1`+`641e39e`): 손절=orb_low(레인지 하단)-버퍼 → 하드코딩 ATR 단독 탈피
(대표님 [[feedback-dynamic-entry-exit-20260703]]). StrategySpec.stop_source·size_long(structure_stop)·
order/observe/shadow parity·stop_basis 측정축. 검수 v3-safety PROVISIONAL-PASS+narrow TRUE→FINDING-1
(ATR floor가 buffer와 잉여)**근본 제거**(원칙D). **Q2 단타 EOD 15:19 청산+S03분리 ✅**(`0a435f1`shadow·
`96acdd9`live·`5359e65`검수반영): 단타(S01/S02/S03d/S05)=장마감 연속체결 前 강제청산·스윙/이벤트=오버
나이트. S03→S03d(단타)/S03s(스윙) 분리. engine/position/eod_flatten.py(순수)·ShadowBook.consider_eod·
order_tick PROTECT EOD 블록·기존 SESSION_FORCED_FLAT 재사용. 검수 v3-safety **PASS(S0/S1/S2 없음·8계약)**
→S3 2건 수정(per-symbol 격리·spread-aware slippage)·2건 점화게이트 defer. **S01-Q0/Q1 ✅**(`798839f`
ORB 트리거 dead 결함 수정·`05ec409` 09:06 슬롯). pytest 4653→4716(+63)·전 커밋 green·lint clean.
**다음 = D3(1차/2차 지지 사다리 shadow 배선 + 2차 앞당김: "1차/2차 진입 가능성 열고... 2차 지지선
닿기 前 충분하면 앞당김" — 신규 진입경로·1R/내림차순/비증가 불변식 property 테스트→deep-review) →
Q3(측정·persist).** 검수=self-reviewed, no cross-model. pytest 4740·전 커밋 green.
**D1 선제 손절 ✅**(`63c0825`shadow+순수·`76eba98`live·`c4fdd37`검수S1반영): 구조(지지=orb_low
진입동결)를 확정 이탈(연속3폴+거래량rvol≥1.5)하면 실제 스톱(구조-버퍼) 前 선제청산 — 대표님 "무조건
닿을 하락이면 미리 손절". 순수 anticipatory_exit.py(2 core gate·Fable 3게이트→2게이트 축약: 깨끗한
일방붕괴 blind spot 제거). ExitReason.ANTICIPATORY_STOP(alpha_eligible·cohort net-R vs stop_hit 비교로
EV 판정). Position.structure_lo 진입경로 관통·shadow ShadowPosition state D7영속·live ledger transient.
검수 v3-safety **PROVISIONAL(주문안전 clean·double-sell 없음 narrow TRUE)** → **S1 근본수정**: 라이브
강제청산 reason 문자열이 sink governor 매핑 부재로 UNKNOWN(alpha-excluded) fallthrough → typed 매핑
(_FORCED_EXIT_GOVERNOR){anticipatory_stop·session_forced_flat}. **Q2 EOD live 동일 잠복결함도 함께 수정.**
**S01-Q0 ✅(`798839f`)**: ORB 이중 dead 결함 수정 — orb 레벨·INTRADAY_ORB playbook 생산자 0(구
measure-first 연기) → intraday_vote 가 **5분 레인지**(트리거 SSOT)를 레벨+진입권한으로 emit·15분은
측정 레벨 병행·**자격 게이트**(마지막가 ∈ [하단, 상단x1.035] — PLAYBOOK_ORDER 1순위 hijack 차단)·
registry ENTRY_SETUP+firewall 핀 동커밋·잠재 결함 가산 수정(derive_scenario 음수 stop crash→honest
None). **S01-Q1 ✅(`05ec409`)**: 09:06 ORB 스캔 슬롯(orb0906|0906|1000 — 09:05 레인지 확정 직후 후보
생성·기존 10:00 첫 스캔은 황금 구간 전체 누락 구조였음·스케줄러 재시작 시 반영). pytest 4690·lint
clean. **다음 = S0D-D0(전략별 구조 스톱 훅: stop_source·버퍼 0.4ATR·ATR floor — S01 stop 이 첫 소비자)
→ S01-Q2(EOD 15:19+S03 분리) → D1(선제 손절 3중게이트) → D3(TranchePlan shadow 사다리+앞당김).**

**[2026-07-03 S01(ORB)+S0D(동적 진입·청산) research·plan 확정 — 구현 착수 단계]**
**S01 plan ✅**(`flow/13/S01_orb/plan/` — 결정: 5m 레인지 primary[Zarattini+KAIS2022 KR 1차 수렴]·
🚨orb_high producer 부재 결함 발견[ORB 트리거 dead — Q0 수정]·EOD 15:19 하드컷[KR 마감 실증]·
09:06 스캔 슬롯 신설·S03 단타/스윙 분리). **S0D 신설+plan ✅**(대표님 지시 [[feedback-dynamic-entry-exit-
20260703]]: 구조 기반 손절 계획·1차/2차 사다리·선제 손절·2차 앞당김 — research 2축: 하이브리드
스톱[구조−0.4ATR 버퍼+ATR floor·Bulkowski +11%]·선제손절 3중게이트[종가확정·거래량·방어실패 —
반대증거 실존→비교 counterfactual cohort 필수]·앞당김 불변식 충돌 해소안[1차가 미만∧계획가 초과·
qty 재계산=1R 고정]·TranchePlan substrate 소비0 확인→shadow 우선 배선). **구현 순서 = S01-Q0/Q1 →
S0D-D0(구조스톱 훅) → S01-Q2(EOD) → D1(선제손절) → D3(사다리)**. 모델 라우팅 정책 신설
([[feedback-model-routing-20260703]]·aibrain DISPATCH SSOT — 크립토 공통). **다음 = S01-Q0 구현.**

**[2026-07-03 S00 완료 🟢 — StrategySpec 1급화 + graded conviction 사이징 P0~P5 전 완결 (/loop 자율·cron)]**
flow/13 S00 구현 완료(`result.md` 박제): **P0** 왜곡 제거(shadow 리스크게이트·MTF/sector 상수·disclosure 생산)
→ **P1** StrategySpec(S01~S08 레지스트리·enabled=true 기본·STRATEGY_DISABLED 격리=진입만·strategy_id 관통)
→ **P2** graded conviction(4축 결정론→A/B/C·base 0.5%x{1.5/1.0/0.5}·**rr_ratio 상시 반토막 버그 구조 해소**·
order/shadow 단일 순수함수 parity·grade_cohorts 측정축) → **P3** 컨텍스트 체인(vol-targeting 12% x 레짐x전략
0.6/0.8·clamp[0.25,2.0]=실효 리스크 [0.125,1.0]% 산술 검증) → **P4** 전략별 ManageParams resolve 훅 →
**P5** 검수(v3-safety-reviewer PASS·6건 수정[strategy_id 라이브 영속 왕복 등]·deep-review 66agent 6렌즈
r1 전부 could-not-break·refute 단계 세션한도 유실→메인 직접 대조 대체[정직 표기]·narrow x2 TRUE·r1 채택 4 수정).
커밋 체인 dd563ee→f1f947e→5d1f673→5448a8d→2a4bb83→07f63a5→3900896→650b6a6. **pytest 4653→4687(+34)·lint clean·
전 커밋 green.** env 노브 15종 전부 문헌 prior(출처)·shadow cohort 조정 체크포인트 등록(등급 net-R 단조성 A>B>C).
검수=self-reviewed, no cross-model(잔여: deep-review refute 미실행 명기). **다음 = shadow 가동으로 S00 조정 데이터
수집 + S01(ORB·research 절반 완료) 착수.**

**[2026-07-02 알파-살 S00 자료조사 완료 — flow/13_strategies 전략 레이어 신설 (대표님 착수 확정·기록 계약)]**
대표님 지시: 전략별 research→plan→result 3단이 flow 한 폴더 정독으로 보이게. **flow/13_strategies/ 신설**:
00_OVERVIEW(전략 카탈로그 S00~S08·StrategySpec 계약·enabled=true 기본) + S00_common/research/ 4축 적재.
**S00 자료조사 4축 ✅**(병렬 researcher·출처 인용·1차/2차 구분): ①크립토 자매봇(/Users/ljm/CRYPTO_PROJECT
실코드 — 등급=사이즈 tier·scout floor 1/8-Kelly·net-R cell Kelly 위생·2-Stage 규율, 수치는 KR 재도출)
②사이징 문헌(MTZ Kelly 원문·Qullamaggie 1차 — 이산 3등급+REJECT·A=1.5×/B=1.0×/C=0.5× base 0.5%·
Kelly=¼ ceiling만·±30% 갭 명목 캡 ≤10%·VI 슬리피지) ③진입 기하(SSRN 4729284 원문 — 현 상수 3%/1.5%/1%
유지 판정·**ORB 15분→5분 1차 반박=수정 검토 1순위**·갭=ATR 배수·KOSPI200 daytime reversal KR 1차)
④레짐 컨텍스트(vol-targeting 학술 최강=1순위 배선·BEAR 돌파 ×0.5~0.7 소프트 감쇠·주도섹터 ×1.1~1.3·
테마 클러스터 사이징 체감·수급=스윙만). plan 결정 대기: C급 scout-floor vs REJECT 상충·ORB 5분 병행
방식·등급 입력 셋. **S00 plan ✅**(`flow/13_strategies/S00_common/plan/01_s00_plan.md` — 결정 3건 확정:
C급=scout floor 0.5×·ORB 5분=S01 이관·등급 입력 5축[confluence/rvol밴드/trend/확장도/레짐정합, 전부 실존
신호 grep 확인] 결정론 점수→A/B/C. 페이즈: P0 왜곡제거[shadow 리스크게이트+MTF/sector 상수+risk_flags]→
P1 StrategySpec overlay[enabled=true 기본·Position strategy_id]→P2 등급 사이징[base 0.5%·A/B/C=1.5/1.0/
0.5×·rr_ratio 반토막 버그 구조 해소·shadow parity 단일소스]→P3 vol-target 12%+레짐 소프트 곱셈 체인
clamp[0.25,2.0]→P4 관리 차등 훅→P5 deep-review order-path 최상+result.md. env 노브 7종 전부 prior).
**P0 구현 ✅(2026-07-02)**: P0-1 shadow 진입 리스크게이트(ShadowBook에 daily-loss/DD/gross 미러·
D2 net 실현손익 book 회계+일자 리셋+D7 영속·ARM에도 적용·legacy inert·신규 15테스트) · P0-2 상수 편향
제거(RiskContext mtf/sector `None`=honest-absent·MTF +20 상시 발화 해소·_NEUTRAL_SECTOR_SCORE 삭제) ·
P0-3 disclosure_block 생산 배선(DART block 등급→risk_flags·RiskEngine DISCLOSURE_RISK hard block·
shadow 미러). pytest 4673 passed·ruff clean·에이전트 산출 실코드 대조 완료. **다음 = P1 StrategySpec**.
검수=self-reviewed, no cross-model.

**[2026-07-02 시스템 전면감사(5축 병렬) + measure-first 정책 전면 폐기 집행 (대표님 지시·완료 `a17f9f8`)]**
**①전면감사**: 5 병렬 감사(진입경로·전략구조·스캐너점수·하드코딩·측정폐회로) — 핵심 적출: 검증된 선별 알파=scout v0
1개뿐(36 specialist 랭킹 기여 0)·라이브 진입 전부 rr_ratio=None→상시 ENTER_SMALL 반토막+MTF 패널티 하드코딩 상시
발화(ENTER_NOW 도달 불가)·진입=REST 폴링+스캔 고정 레벨+±3.5% chase band "존 진입"·전략 차별화=진입 앞단만(스톱/TP/
사이징 단일 글로벌·Position에 playbook 필드 없음)·shadow 진입에 daily-loss/DD/gross 게이트 미배선·risk_flags 생산 0
계약거짓·Ollama advisor=코드 부재(문서만)·tier dict 3종 env 미노출·cost model placeholder. 결론=갈아엎기 아님,
"전략 1급화(StrategySpec)+정밀도 배선+알파-살" 3단 권고. **②measure-first 폐기 집행(대표님 "흔적도 남기지 말고"·
[[feedback-kill-measure-first-20260702]])**: 새 SOP=**prior-first**(자료조사→이론값 prior 채움→shadow 매매로 조정)·
전략 enabled=true 기본(false=부진 격리·수리용만)·실자본 게이트만 잔존. 집행: 원칙 G 재정의(principles.md)·
weights_applied/note 필드 삭제(cohort_report+테스트)·EngineSpec.measured 필드+unmeasured 강제 테스트 삭제·
정책 테스트 2파일 개명(test_entry_authority_firewall/test_measurement_substrate_present — 가드 로직 보존)·
코드 주석/docstring 74+26파일 스윕(AST-modulo-docstrings 항등 기계증명)·flow 12+docs 10 문서 규범 재정의·
phases_detail RG-G/P7 게이트 해금·PHASES/메모리 갱신. 잔여 measure-first=py 0건·md는 "옛 정책" meta-참조/완료
로그 역사만. 검증: **pytest 4653 passed**(−1=정책 테스트 삭제 정합)·ruff clean. 검수=self-reviewed, no cross-model.
**다음=알파-살 A graded conviction 딥리서치(prior-first 이론값 채우기와 통합) — 감사 5보고서가 사실 기반.**

**[2026-07-02 AI-OS 정리 루프 STEP 2~5 — 컨텍스트 다이어트→삭제 배치→drift 가드→docs 정리 (대표님 /loop 5분·owner 승인·완료)]**
대기 중 메인 트랙 = **알파-살 A graded conviction 진입 딥리서치**(대표님 시작 확정 시 착수·memory
project-kr-alpha-flesh-track-20260630). 이 루프 = 2026-07-02 AI-OS 전면감사(아래 블록)의 owner 결정 항목 (a)~(i) 집행:
**STEP 2** 컨텍스트 다이어트(STATUS 완료분 phases_archive verbatim 이관 + sync_claude_cursor 캡 + boot hook
tail-anchor + validate_state 상한 가드) → **STEP 3** 삭제 배치(AGENTS.md·.codex/·.agents/·gemini-review.md·logs/
plist 3종+설치본 bootout·dashboard_producer.py·빈 scanner 패키지) → **STEP 4** drift 가드 강화(dotted-path) +
pyproject backend 수정 + Makefile 스코프 → **STEP 5** module_map 일괄 갱신 + rules 死절 아카이브 병합 + memory
고아 정리. 진행 근거 = 아래 2026-07-02 블록 2건 + `docs/phases_archive.md` "aibrain STATUS 커서 아카이브(2026-07-02)".

**진행(2026-07-02 루프)**: STEP 2 ✅(STATUS 142→8KB·CLAUDE 150→16KB·sync 캡 20k fail-loud·hook tail-anchor·
validate_state [status-cursor-cap] 가드) · STEP 3 ✅(AGENTS.md·.codex·.agents·gemini-review·plist 3종[tracked+설치본
bootout·live cohort/retention 무접촉]·dashboard_producer·빈 scanner 2종 — 전부 소비자 0 검증 후 제거·pytest 4648
passed·ruff clean) · STEP 4 ✅(drift 가드 dotted-path+테스트 4·pyproject build_meta·Makefile/CLAUDE §4 lint 스코프
scripts/ 추가) · STEP 5 ✅(module_map 죽은 경로 182건[파일 171+dir 11] 기계 치환·dead 0·rules 死절 12.6KB→
docs/rules_archive_codex.md 이관·memory 고아 43건→archive/ 이동). **owner manifest 재bless 완료 →
커밋 마감 `930a4ef`(STEP2)·`00828d0`(STEP3~5)·post-commit 재검증 pytest 4654 passed·manifest/validate/sync 전부 OK.
⇒ 루프 완료.** 검수=self-reviewed, no cross-model. **다음=알파-살 A graded conviction 딥리서치(대표님 확정 시).**

**[2026-07-02 살 붙이기 前 정지작업 — aibrain 공통키트 상속 배선 + codex/docs/중복 정리 (대표님 지시·커밋 5건)]**: 알파-살
착수 前 프로젝트 정지·정리. **①aibrain 통합키트 상속 배선(`195a991`)**: 오늘 `~/aibrain/main/`(MAIN·PIPELINE·agents
DOCTRINE/ROLES/DISPATCH·deep-review.js·installed.yaml stage_map)로 통합한 공통 메인지침을 V3가 상속하도록 배선 —
CLAUDE.md "지침 2층 구조" 배너(공통 상속 + V3 전용 red line: 보안 방화벽·order-path·shadow), `_SHARED_DOCTRINE`/
`_ROLE_PLAYBOOKS`/README 상속 배너(무손실). **build 팀 완전배선**: `coder`(maker)·`qa`(verifier) V3 배포(DISPATCH/
PIPELINE 로스터가 전엔 크립토만 소환 가능하던 것 해소)·backtester 미배포(V3 backtest.py 없음·원칙 A). 전역 배포
`~/.claude/agents/`(researcher·code-reviewer·test-auditor)·`~/.claude/skills/`(investigate·root-cause-trace·safe-probe
심링크→aibrain SSOT). **②codex 검수 제거(`054d690`)**: `.claude/commands/codex-*`(5)+gpt-structure.md 삭제([[feedback-no-codex-20260628]])·
6안전불변식/5퀀트축은 verifier 본문 인라인이라 유실 0·verifier tools에서 mcp__codex 제거·CHECKS 자체스택 전환. **🔧
prompt_drift_audit.py 근본수정**: `~/aibrain/main/...` 홈/외부 참조를 repo-상대로 오인 MISSING 오탐(오늘 재배선 잠복버그)
→ finditer로 절대/홈경로 skip. **③docs·중복 정리(`143e3d7`)**: 죽은/흡수 설계문서 8삭제(DEAD 6 inbound 0/superseded
+ 선행초안 2 skeleton 흡수·git 이력 보존)·dangling 참조 4건 후속 SSOT 재지정(24개 live SSOT 보존·"싹 삭제" 아님).
워크트리 2개(p2-6·festive) remove --force=**20M 회수**·잔재파일(log.prev·token.lock ×2) 삭제. **④사전존재 변경 커밋**:
intake 백로그 갱신(`c1fd5f5`·engine/ 경로 정정+신규 5건)·dashboard day 배지(`1c3572b`). **scripts vs engine 근거 규명**:
정상 분리(engine=라이브러리 단방향↔scripts=엔트리포인트/배치/probe)·probe 7종=점화前 재검증용 의도보존. **도구 점검**:
CLI(agent-reach·mcporter·yt-dlp·gemini·ollama·codex) 호출 확인·exa/insane-search 미설치=키 필요/Jina 커버→투기적 설치
안 함. 검증: pytest 4522 전체 통과·drift audit ✅·ruff clean·`git status` clean. 검수=self-reviewed, no cross-model
(정지작업·order-path 무접촉). **다음=알파-살 A graded conviction 진입 딥리서치(대표님 시작 확정 시).**

**[2026-07-02 AI-OS 전면감사 (대표님 /goal — Agentic System Architect 감사·Phase1~7 보고) + 안전수정 5건]**:
4 병렬 감사(코드구조·.claude/지침·aibrain·docs/dead-asset)+메인 직접 재검증(맹신금지). **핵심 적출**: ①CRITICAL
codex MCP 여전히 등록·활성(.mcp.json+settings.local)=금지가 prose-only→**등록 해제 완료(기계 집행)** ②CRITICAL
컨텍스트 주입 unbounded — CLAUDE.md 94.8%(140KB)=STATUS `현재:` 전문 미러(sync_claude_cursor 캡 없음·일 ~11KB
증가)+rules 52KB+MEMORY.md 26KB≈226KB/세션·workflow.md "200줄 상한" 5.4배 위반 ③CRITICAL session_boot_context
hook이 head-anchored 발췌([:9000][:1600])로 **11일 stale 커서**(6/21 개시문) 주입=목적 반전(이 세션서 실증)
④CRITICAL logs/ tracked plist 3종+~/Library/LaunchAgents 설치본이 소멸 모듈(v3_trader.runtime.*) 참조=재기동 시
crash landmine(현재 bootstrap은 cohort·retention만=안전) ⑤MAJOR: AGENTS.md 124KB dead(Codex 의무 강제 서술·
`.Codex/rules/` 부재 참조·소비자 0)·dashboard_producer.py 참조 0 dead·docs/module_map.md 죽은 경로 99건·
phases_archive/detail 6-14 이후 방치(STATUS 비대의 근본원인=완료 이관 계약 파기)·pyproject build-backend 실존
안 함(`setuptools.backends.legacy:build`)·aibrain 배출계층 미가동(JOURNAL 1파일 사멸·record_cycle/housekeeping
고아)·memory/ 고아 43파일(47%). **안전수정 실행 5건(order-path 무접촉·가역)**: codex MCP 등록해제(.mcp.json
비움+settings.local enabledMcpjsonServers 정리)·/verdict 커맨드 죽은 모듈경로→engine.measurement.* 정정·
CLAUDE §4 죽은 완료게이트(`ruff check common/`)→make lint 스코프 정정·agents/README dangling codex-* 정정·
PHASES.md 6일 stale 동기화(10·11·12 ✅·Codex 문구 제거·현 트랙=알파-살). 검증: drift audit ✅·관련 pytest 21
passed·validate_state/manifest ✅. **owner 결정 대기(보고서 Phase 6)**: (a)sync_claude_cursor 캡+커서/저널 분리
(STATUS→archive GC 재가동=컨텍스트 -100KB+/세션) (b)boot hook tail-anchor 수정 (c)AGENTS.md·.codex/·.agents/
삭제 (d)logs/ plist 3종+설치본 정리 (e)gemini-review.md 폐기 (f)module_map 일괄 갱신 (g)dashboard_producer.py
+빈 scanner 패키지 제거 (h)pyproject backend 수정 (i)rules 死 Codex 절 아카이브 이관(~20KB). 검수=self-reviewed,
no cross-model(감사·설정변경·코드 무접촉). **다음=알파-살 A 딥리서치 or 감사 owner 결정 항목 집행.**


## aibrain STATUS 커서 아카이브 — 2026-07-05 재편 이관 (verbatim)

**[2026-07-03 0순위 shadow 좀비 만석 해소 ✅ — 데이터 수집 재개 (브리핑+검수 세션)]**
대표님 브리핑 지시(전략 적용 설계 기반 시스템 전면 브리핑+문제점 발굴) → 다관점 적대검수(31에이전트·
19 findings S2:9 S3:10·order-path S0/S1 **0**) + 런타임 실측으로 **최우선 결함=운영 정체** 적발: shadow book
이 6/30 진입 strategy_id=None 포지션 5개로 MAX_POSITIONS(5) 만석 → would_trigger 93회/일 전부 hard-block →
나흘째 trade_events 0(prior-first 데이터 수집 정지). 근본원인=strategy_id=None 은 eod_flatten·anticipatory·
전략 manage 어느 청산정책도 못받아 좀비화(스톱 미도달 시 무한보유)+`_restore` 가 재시작마다 무조건 복원.
**수정(`f6d94cc`·shadow 전용·order_loop/risk/kill 무접촉)**: `_open` resolve_strategy None→진입거부(부작용
이전=오염0)·`_restore` strategy_id=None→evict. 불변식=shadow book은 관리가능(strategy_id 있는) 포지션만
보유(진입·복원 양쪽 강제). 검수 v3-safety **PROVISIONAL-PASS(S0/S1/S2 0·불변식1-6 TRUE·self-narrow 교차
일치)**·S3 2건(①shadow-live divergence=live order_loop 은 strategy-less 진입 허용·실전도달불가[writer/schema/
registry 게이팅]·**라이브 점화 前 order_loop 미러 검토 항목** ②evict 주석 정확화 반영). 신규 4테스트·pytest
4740→4744·lint clean. **재시작 실증**: 5좀비 evict 로그·신규 007610 진입·`trade_events-2026-07-03.jsonl` 생성
(수집 재개). self-reviewed, no cross-model. **다음 우선순위(브리핑 §6)**: ①shadow-live 충실도 비대칭 5건
(daily-loss realized-only·nominal equity·gross cost-basis·anticipatory streak 비영속·low_liquidity 미러 안함)
②counterfactual EV 판정기 구현(D1 ANTICIPATORY vs STOP_HIT net-R 비교=설계의 유일판정자인데 코드 부재)
③order-path 잠복(eod_flatten_due 상한 부재·structure_lo≥entry 시 anticipatory unguarded) ④D3 사다리.


─────────────────────────────────────────


## aibrain STATUS 커서 아카이브 — 2026-07-06 /loop 캠페인 마감 이관 (verbatim)

─────────────────────────────────────────
**[2026-07-04 전략 토론(attended)→S02 VWAP 리클레임 진입권한 개방 ✅]**
대표님 크립토봇 전략노트를 스톡봇 성격에 맞춰 비판 토론(4턴): **스캔 이원화**(주간 우량주 質축 + 장전 모멘텀
타이밍축)·**2축 후보평면**(質×타이밍, A/B/C/D discrete 박스 대신 연속 스코어)·**조건부 플레이북**(발동조건=스캔
/골격=시나리오/트리거=실행 3계층 관통)·스윙우선·sleeve 진입시확정 재분류금지·단타 RR=고정타겟 대신 구조손절
내재화·2차진입=계획된 1R 사다리만(즉흥 물타기 금지)·롱온리 비대칭(숏자리=현금/청산). **배선 확인(b)**: allowed_
playbooks 스캔→트레이더 전경로 실증(DONE·watcher/conviction 소비)이나 실제 후보 SWING_BREAKOUT 편향(4파일 4/4·
RECLAIM 0·PULLBACK≈0·empty 10~16개 진입불가). **근본원인**: RECLAIM 신호는 intraday_vote가 votes로 감지하나
allowed_playbooks 미승격 = entry-authority firewall 미등록(누락 아닌 의도적 게이트). **구현(b0977a8)**: 리클레임
진입권한 3곳 정합 개방(intraday.py 승격+registry emits+firewall pin)+대칭 테스트2. 검수 v3-quant-verifier
(self-reviewed,no cross-model): **dead-open REFUTED**(라이브 snapshot.vwap 실존→진입 실제 열림)·firewall 3계층
정합·look-ahead 없음. **F2 CONFIRMED[S2] defer**: SWING_BREAKOUT×RECLAIM 동시 시 primary[0] 탈취로 스윙 후보에
eod_flatten 강제청산(pre-existing·RECLAIM 자격게이트 부재)→근본해결=multi-sleeve sleeve-aware primary([[project-
multi-sleeve-book-20260623]] F2 기록). pytest 4876→4878·ruff clean·order-path 무접촉. **다음 우선순위**: ①F2
sleeve-aware primary 소비(allowed_playbooks[0]-only 해소) ②PULLBACK 조건 튜닝(prior-first) ③스캔 설계 문서화
(주간/장전 항목 자료조사·기준·근거) ④RECLAIM/PULLBACK 실제 후보 등장 shadow 확인.
─────────────────────────────────────────
**[2026-07-03 R-트랙 완주 ✅ R0~R5 전부 완료]** 대표님 지시: "전략이 애매하다(발주와 연관? 전략 내 발주? 전략 제거?) — 기존 설계 비판 수용, 뼈대+간단한
살 설계로 phase.md 갱신". 3병렬 탐색(flow 전수·전략 코드 관통·기존 설계 인벤토리)+메인 직접 대조로 실측:
StrategySpec=반쪽 선언(실소비 3필드·5/8 전략 기본값)·진짜 차별화는 playbook 분산테이블 3개(watcher
`_PLAYBOOK_SPEC`·activation_policy·thesis `_SCENARIO_GEOMETRY` 미러)·측정축(setup_archetype)≠정책축
(strategy_id)·scenario_* 트레이더 소비 0(이중계산)·live는 strategy_id=None 진입 허용(shadow와 비대칭)·
S00/S0D=capability인데 전략 슬롯 점유·미러 사유 주석은 engine/ 통합 이전 유물(지금 단일소스 합법).
**핵심 결정**: 전략 제거도, 전략 내 발주도 기각 — **L1 전략(선언+순수 결정함수)/L2 포트폴리오(전략-불문
하드블록)/L3 실행(단일 발주 경로)** 3계층 + 불변식 5(전략은 주문 모름·실행은 전략 모름·리스크 한도는
전략 위·키=strategy_id 단일·기하 계산 한 곳). **R0(문서 정지)→R1(정체성 통일=저널 1급화+live None거부
미러)→R2(분산테이블 흡수)→R3(TradePlan 단일화=D3 사다리 이 계약 위)→R4(실행 얇게)→R5(flow 재편)**.
산출: `PHASES.md` R-트랙 절 + `docs/phases_detail.md` §R 상세계약(진단 7건 file:line·기각사유·게이트) +
구 Codex 의무 절 무효 정정. 코드 무접촉·설계만. self-reviewed, no cross-model.
**R0 ✅(5분 /loop 1회차)**: 13 OVERVIEW에 L1 계약 배너+S00/S0D capability 재분류(§2/2b 분리)·stale 배너
4곳(08 entry_matrix·09 wiring·MULTI_SLEEVE §7·skeleton 구조스톱 절 — 추월 사실+R-트랙 pointer)·
05_boundary_manifest 빈폴더 삭제(참조 0 확인)·11/12 실SSOT 포인터 README. 전부 문서.
**R1 ✅(Fable 스펙 `flow/13/plan/01_r1_identity.md` → opus 구현 → fable v3-safety 검수)**: EntrySnapshot.
strategy_id 1급 필드(from_dict 구레코드→None 하위호환)·live+shadow sink 양쪽 스탬프·cohort key_fn
파라미터화+strategy_cohorts 섹션·**live order_loop 제출 직전 strategy_id=None 거부 게이트 1블록**(shadow
f6d94cc 동형 미러 — 7/03 좀비 사고 패턴의 live 잔존 해소·유일한 행동 변경). 검수 PROVISIONAL-PASS
(S0~S2 0·불변식 7/7 TRUE)·S3 4건 중 2건 즉시 반영(PULLBACK+None 테스트·key_fn×by_grade ValueError),
S3-1(shadow arm-시점 게이트)=R2 스펙 이월·S3-4(구버전 in-flight LIMIT)=**라이브 점화 체크리스트 등재**
(01_r1_identity.md §검수 결과). pytest 4744→4755(+11)·ruff clean. self-reviewed, no cross-model.
**R2 ✅(opus 구현 → fable v3-safety 검수)**: 분산 테이블 3개(watcher `_PLAYBOOK_SPEC`·thesis
`_SCENARIO_GEOMETRY`·activation `by_playbook`)를 StrategySpec 레지스트리 파생(derive_*) 단일 소스로
흡수 — 신규 전략 추가=레지스트리 1곳. StrategySpec.trigger_chain/activation_required 신설·미러+
드리프트가드 은퇴·shadow ARM-시점 None거부 게이트(R1 S3-1 이월분). 검수 PROVISIONAL-PASS: **값 동등
기계증명**(HEAD 리터럴 AST 추출 vs 파생 — 3테이블 value-equal TRUE·삽입순서 상이하나 순회 소비자 0
실증)·boot fail-loud·사이클 부재·order_loop diff 0. S3 2건 즉시 반영(①EQUAL 테스트 tautology화 →
동결 리터럴 pin으로 정직화 ②레지스트리 전량 커버 import-assert=전략 삭제 침묵 무트리거 차단).
pytest 4759 passed·2 skipped·ruff clean. self-reviewed, no cross-model.
**R3-S1 ✅(opus)**: `engine/strategy/trade_plan.py` 신설(TradePlan+build_trade_plan 순수함수) —
thesis_classifier 기하 4함수·3상수 이동·thin adapter 축소(-111줄)·스캐너 scenario_* byte-identical
36케이스 EQUAL+기존 하드핀 테스트 무수정 green 기계증명·D0 스톱 우선은 트레이더 경로 파라미터로 분리
(prefer_stop_source·스캐너 값 무변경). pytest 4759→4800(+41)·ruff clean.
**R3-S2+S3 ✅**: D3 사다리+2차 앞당김 shadow 가동(눌림 2-leg 60/40·plan_stop=zone_lo−0.4ATR·
build_ladder_plan→build_tranche_plan 위임·D7 왕복·분기표 8/8·property 3종[1R·내림차순·비증가]).
검수 v3-safety(fable) **FAIL 적발**→수정 4건→**수정분 한정 재검 PASS**: ①만석 게이트 부재(S1·실행
재현=캡1에 포지션2) ②PLAN_INVALIDATED가 체결 선점=gap-through 손실 trade 삭제 낙관편향(S2·스펙
자체 결함 → fill-through 정정+IMPL_SPEC note) ③plan 심볼 force-poll 누락 ④docstring. **deep-review
풀하니스는 ~140 에이전트 폭주로 대표님 지적→중단**([[feedback-deep-review-scale-20260703]] 신설:
v3-safety 선행→수정분 좁은 재검이 기본). 잔여 R3-f1(plans↔manage 배선 순서·bounded leg2 과소)=R4로.
pytest 4800→4864(+64)·ruff clean. self-reviewed, no cross-model.
**R4-a ✅(opus 구현+메인 S2 수정 → 원 검수자 diff 한정 3라운드)**: ①eod_flatten_enabled L1 위임
(order_loop 접촉 2점·byte-identical=EOD 26테스트 무수정) ②R4-orphan evict 이벤트화(EVICTED_NO_
STRATEGY·alpha-excluded·이전 run trade_id 페어링 — 검수 S2 적발[복원 도중 _force_full_exit → accrue
가 equity 복원 대입에 덮임·부분 book persist crash 창] → 수집-후처리 이연 수정·재현 실증 gate
-18,269=5000+(-23,269) ✓) ③R3-f1 plans-before-manage 재배선(gap-through leg2 저널 배선 테스트).
R4-b 스펙 확정(researcher 실측 5건: live MTM vs shadow realized-only·시가평가 vs cost-basis·실계좌
vs 고정명목·anticipatory transient/durable·low_liquidity shadow 부재 → b-1 mark-to-market 회계 정합
+b-2 low_liquidity 미러+b-3 문서화·점화 체크리스트). **R4-b ✅(opus+메인 보완 → 검수 PASS)**:
`_unrealized_mark_krw`(PRICED만) → daily-loss/DD/gross/eq_now 시가평가(live `_compute_mtm`·
`compute_gross_exposure` 미러·수치 검산 -20,000 ✓) + 검수 ④ peak-lag 해소(peak도 MTM HWM=live
durable peak 미러) + low_liquidity 진입 3경로 거부. pytest 4876·ruff clean. self-reviewed, no
cross-model. **R5 ✅**: 00_OVERVIEW 현행화(13 전략축+3계층 지도·검수단 자체스택 정정·§6 규약·크로스컷
지위·폴더==지도 검증)+module_map 등재(strategy_spec·trade_plan). **⇒ R-트랙 R0~R5 완주** — 커밋 체인
9a9e9f1(R0)→00f21b8(R1)→ffb2738(R2)→4868cdf(R3-S1)→e10a154(R3)→efc8bda(R4-a)→106f1eb(R4-b)→R5.
pytest 4744→4876(+132)·전 커밋 green·검수 = v3-safety(fable) 라운드 6회(FAIL 2회 적발→수정→PASS).
**다음 = 이 구조 위에서 S01~S08 전략 카탈로그 채우기(prior-first·S01 Q3/Q4 잔여부터) + 라이브 점화
체크리스트 2건(in-flight LIMIT strategy_id 전수·anticipatory live 영속) 유지.**



<!-- aibrain STATUS 커서 이관 (2026-07-08 커서 상한) -->
─────────────────────────────────────────
**[2026-07-05 시스템 최종 아키텍처 재설계·검증(/goal-lock attended) ✅ — flow 재편: system_flow_map 단일 SSOT + us_flow 신설]**
6축 전면 감사(자체 정독 + 병렬 5: 스캔측·트레이더측·드리프트·V2 미장자산·미장 외부조사) → 판정: 골격(3계층·
12 stage·PIT 규율)은 건강 — 갈아엎기 아닌 **교정 5축**(A1 결정핵 SSOT=live/shadow 이중엔진 해소 · A2 브로커
submit Protocol=토스/미장 선결 · A3 안전 거버너=auto kill+heat cap+arm_breakeven · A4 학습 폐회로 폐합 ·
A5 market 1급화). 결함 등록부 F1~F13(**S1 = 무인 방어 공백**: KillSwitch.activate 프로덕션 호출자 0·강제청산
경로 부재) + 구 MIGRATION §5b 12건 승계(system_flow_map §11). 드리프트 정직화: §8 관통형태 대부분 ◻ 목표형
(blended-RR 코드 0건·Triple-Barrier/setup별 청산 미배선·manage/grade_risk_mult 훅 값 0=inert) ↔ 역방향 stale
(cohort/retention launchd 평일 03:00/03:30 가동 중·day/swing 점수 산출 중·S02 개방됨). **문서 재편**: 최상위
설계 5종+stage plan/·research/ 102파일 → `flow/system_flow_map.md`(§0~§13 단일 최종설계) + stage별
plan.md/research.md 26파일로 흡수 후 git rm(출처 URL 119/119 기계검증 승계·git 이력 보존·잔존참조 0).
**us_flow/ 신설**(미장 독립 시스템 plan+research — KIS 해외 API 1순위·매수 지정가-only·롱온리 강제·PDT 폐지
확인(FINRA 2026-06-04)·V2 postmortem(PENDING 오해석 DD-15.9% NO-GO) 요건 승계·probe 5건 선행). 검수: REFUTE
1기 실질 0건(✅/◻ 마킹·file:line 전수 일치·"매일"→"평일" 정밀화 1건 반영)·pytest 4878 passed 2 skipped 무변·
ruff clean. 코드 접촉 = 삭제 문서 포인터 주석 6파일뿐(거동 무변 기계증명). self-reviewed, no cross-model.
**R7 운영표면 신설(f1a990e·동세션)**: 텔레그램 알림 재설계+대시보드 정비를 R6~R8 사이 배선(owner 지시·착수 시
상태 감사 선행). **R1-① F2 sleeve-aware primary ✅(동세션)**: PLAYBOOK_ORDER 정렬 불변 + 소비측 순수함수
`select_primary_playbook(allowed, style)` 신설(스윙우선 = style 정합 규칙·실패모드 비대칭 — owner 문답 후
현행 유지 확정). 16사이트 수렴(실행 11·생산 1·shadow provenance `primary_playbook` 동결+소비 4 fallback=D7
하위호환)·006040 실형상 실패 테스트부터 TDD. 검수 v3-safety **PASS**(REFUTE 5가설 기각·S3-1 latent =
strategy_disabled style keyword 필수화로 즉시 폐쇄·self-reviewed no cross-model). pytest 4878→**4884**·ruff
clean·order-path 무접촉(submit/kill/ENABLE_TRADING diff 0). 스펙·결과 = `flow/13_strategies/plan.md` §9.
divergence 표본(primary≠[0])의 cohort net-R 로 스윙우선 prior 를 shadow 가 측정·반증 가능.
**R1-② 첫 실값 = S04 manage prior ✅(동세션)**: 2트랙 자료조사(내부 계약·Bulkowski/Odean/Kaminski-Lo·
chandelier) → S04 manage=(tp1 1R/25%·tp2 3R/33%·trail 2R=chandelier 3xATR 정합·runner 50% 보존·I1 정합)·
grade_risk_mult=None 유지(등급차 확대 근거 없음). 동반: grade 단조/tp2>tp1 검증 신설(잠재 결함 폐쇄)·순환
import 해소(position_manager 모듈-객체 참조). 검수 v3-safety PASS(REFUTE 5/5 기각·8순서 import 실증·latent
2건 계획 귀속 — 공지-only 금지 신규 지침 §B 준수). pytest 4884→4888·ruff clean. 3단 = `S04_swing_breakout/`.
**R1-② S02 ✅(/loop 1~2회차)**: 2트랙 조사(내부: kl.vwap 생산자 0=stop_source 사문 적발 / 외부: 관리=지속형
[Zarattini&Aziz B급]·절반익절 실무 수렴·재이탈 종가 청산 3출처) → 3점 동커밋(kl.vwap stamp+화이트리스트+
S02 manage tp1_fraction 0.5·stop_source="vwap") = anticipatory 재이탈 청산 근사 활성화. 검수 v3-quant
PASS with fix: **MAJOR-1 즉시 폐쇄**(동결 structure_lo≥entry 무가드 — 기지 잠복의 첫 실도달 경로를 이
diff가 개방 → 양 루프 동결 가드+회귀 테스트)·수정분 재검 PASS·이월 1건(live fill 재가드) 점화 체크리스트
등재. pytest 4888→4892·ruff clean. 3단=`S02_vwap_reclaim/`.
**R1-② S05 ✅(/loop 3~5회차)**: emit 생산자 0 적발(실후보 0/405·개방 전 S02 동형) → 자격 게이트 신설
(above_vwap∧세션 신고가 1%·분봉 자기완결·firewall 핀 동커밋) + stop_source="prior_high"(화이트리스트 확장·
100% 가용) + manage(tp1 1.5R/50% — 문헌 TP1 1.5~2R 하단). 검수 v3-quant **FAIL 적발→근본 수정→재검 PASS**:
MAJOR = F2 style-flip 채널(확장 스윙 돌파주가 CHASE [0] 선점으로 style DAY 플립·실행 재현) → **style/
eligible_sleeves 파생을 union 기반으로 전환**(위치 무관·emit 확장에 구조 불변)+플립 회귀 테스트. 구 F2
테스트의 DAY 대조 픽스처가 플립을 박제하고 있었음(정직화). informational = 혼합 후보(NEAR 패턴+인트라
셋업) 스윙우선 확장 — 방침 정합·shadow 재분류 비율 관찰 귀속. pytest 4892→4897·ruff clean.
**R1-② S03 ✅(/loop 6회차)**: S03s = 평균회귀 프로파일 실값(tp1 60%·tp2 1.5R — QS 82%/RR0.83·Alvarez
6bar 손실전환 근거·S04 러너 보존과 정반대)·stop_source None 유지 결정(사다리 자체 plan_stop·버퍼 통설은
원문 대조 기각). **S03d = 디텍터 부재 적발(emit 0)** → 값 채우면 사문이라 정직 제외·디텍터 신설 백로그
등재(+zone degenerate 품질·태그 등록 — §7 백로그 3건). D3 수확: 2-leg 사다리 실증 지지(QS PF 2.0→3.1)·
60/40 미검증 → 50/50 A/B 환류 귀속. 검수 v3-quant PASS(사다리 rebuild 상호작용 기하 검증). pytest
4897→4898·ruff clean. 3단=`S03_pullback/`.
**R1-② S06 ✅(/loop 7회차)**: 폭증 지속형(Wilcox 18,000트레이드 — 승자 441d vs 175d·win/loss 2.56 =
러너 보존 실증 최강) → manage 보간값(tp1 25%·tp2 2.5R·trail 1.5R — Wilcox↔Llorente 1~5일 지평 보간 명시).
**자가 반증 수확**: stop_source="support" 채택 직후 커밋 전 철회 — PULLBACK 앵커≈support라 구조 스톱
~0.4ATR(tier 대비 3.75x 타이트) = 오버나이트 갭 관통 형상·느슨-스톱 실증 배치(S05 단타와 갈리는 이유 =
보유 지평·검수 수치 재현 성립 확정). 검수 v3-quant PASS(S04↔S06 차등 실효 시뮬 실증)+risk_sizer stale
docstring 정정. pytest 4898→4899. 3단=`S06_trend_follow/`. **실값 6/9**(S01·S02·S03s·S04·S05·S06).
**R1-② 카탈로그 완주 ✅(/loop 8회차·S07/S08 마감)**: S07 = 얇은 실값(tp1 50%만 — 표본 0 과설계 금지·
지속형 thesis 정합·stop 거동 변경 금지). **S08 = 이중 반죽음 적발**(생산자 0 + catalyst_confirm dead gate
[catalyst_age_sec 생산자 부재·NA never passes]) → S03d 동형 무주입·백로그 lock(신설+AB-0004). 유형 분기
prior(어닝 PEAD 보유[KR 양(+) 편향]·수주공시 익일 반전 익절·정치테마 배제·갭 유형 게이트[breakaway 1%만
메움])는 research 박제. 검수 v3-quant PASS(S08 처분 실증 확정·S02 값 일치 = 우연 수렴 허용). pytest
4899→4900. **⇒ R1-② 총결: 실값 7/9(S01 stop·S02·S03s·S04·S05·S06·S07 manage) + 정직 lock 2(S03d·S08 —
디텍터/인프라 선결)·/loop 8사이클·커밋 6개·검수 PASS 6(FAIL 적발 2회 → 근본수정 포함)·pytest 4878→4900.**
**R1-③ F9 ✅(/loop 9회차)**: `_PLAYBOOK_THESIS` 손편집 리터럴 → StrategySpec.thesis_type 레지스트리 파생
(required 필드·THESIS_TYPES fail-loud·커버 가드 편승 = 신규 playbook 침묵 None→무효화조건 0 진입 근본 차단)
+ thesis-키 3테이블 전량 커버 import-가드 4조건 신설. 검수 v3-quant PASS(값 EQUAL AST 기계증명·순환 0·
findings 0). pytest 4900→4902. 스펙=13 plan §10·dead row(range_breakout_long) 백로그.
**S01 Q3 ✅(/loop 10회차)**: 측정축 스탬프 3종(orb_range_pct·vs_orb15[미완성 레인지 구조적 None]·gap 재사용)
+ 첫5분 vol persist(shared/first5m_volume/·retention c90·run_id 각인·auction_in_first_bar=None 정직 고정).
검수 v3-quant PASS(look-ahead 무결 5렌즈). pytest 4902→4914. lock 2건 = 월요일 auction probe·v2 RVOL
소비자 dedupe 명기(S01 plan). **S01 코드 잔여 0 — result 박제는 shadow 성과 후.**
**R2 안전 거버너 ✅(/loop 11~12회차·F1 폐쇄)**: 3부품 배선 — ①auto-kill(루프층·breach→KillSwitch.activate
멱등 왕복·env 기본 true·해제 manual-only·"NOT auto-tripped" 서술 5곳 일괄 갱신) ②포트폴리오 heat cap
(16번째 하드블록·6% 기본·gross 5점 패턴·shadow 미러 3 caller) ③arm_breakeven(0.75R/lock 0 미검증 prior·
분기 3.5·전 전략 파급·+0.9R→-1R 반납 사고 시나리오 폐쇄 재현). shadow kill = by-design lock 결정(자체
게이트 동형 기존재·수집 지속). 검수 v3-safety **order-path 최상 PASS**(S0/S1/MAJOR 0·MINOR 5 — F1~F3
즉시 반영[주석 거짓 정정·Position high_water≥entry 검증 = tick-crash latent 폐쇄]·F4/F5 귀속). **실자본
점화 체크리스트 1순위 항목 닫힘**(§10 [x] §4-A3·[x] shadow kill 결정). pytest 4914→4936·ruff clean.
**R3 슬라이스1 ✅(/loop 13~14회차)**: 미러 8쌍 전수 실측(발산 3건 실재·주석 line-drift 실증 = 미러-by-
comment 실패) → `engine/risk/portfolio_gates.py` 신설(순수 8함수: mark·판정4·MAX_POS·flag·stale danger) —
risk_engine 5곳·shadow 게이트·order_loop 3곳 치환 + 검수 MINOR(루프층 dd 제3 사본)도 소거. **동결 클로저
3자 동등 그리드 1,071케이스**(구 shadow == 구 live == 신 공통·경계 inf/nan 포함) = byte-identical 기계증명.
미러 주석 9건 소거. 입력-레벨 발산 3건(L1 daily 분모·L2 realized net/gross·L3 heat 집계)은 명시 lock(07
plan §R3 표 — 해소는 owner/후속). 검수 v3-safety PASS. pytest 4936→**6007**·ruff clean.
**R4 도구 ✅(/loop 15~16회차)**: 주간 캘리브레이션 리포트 생성기(`engine/measurement/calibration_report.py`
순수 + `scripts/run_calibration_report.py` 래퍼·--days 7) — 전략별 net-R+현 prior 표+**판정 라벨만**(n<30
HOLD/n≥30 REVIEW·자동 조정 값 0 = evidence-only 원칙 G) + §9.7 진단 2종(divergence·fallback) + 재라벨
버킷 분리(혼합 집계 금지). 검수 v3-quant **FAIL 적발→수정→재검 PASS**: MAJOR = fallback style 재구성이
SSOT(_derive_style union) 불일치 → 표적 모집단(확장 스윙) 무음 탈락 → SSOT 재사용+회귀 테스트. MINOR 4
반영(window_end 상한 집행+스탬프+테스트·unknown_strategies_n). 폐회로 절차 = 리포트→owner 검토→레지스트리
갱신(11 plan §④ 현행화). pytest 6007→6021. **F5 의 도구 절반 완료** — 잔여 = 월요일 데이터 후 첫 실행.
**R3 잔여 pin ✅(/loop 17회차·야간 마감)**: gross 집계 cross-side 센티널 — 동일 경제 상태(보유 1+resting 1)
에서 live compute_gross_exposure == shadow 인라인 집계(게이트 브래킷 관측) 3자 일치 pin. 집계 규약이 한쪽만
바뀌면 깨진다(발산 감지). pytest 6021→6022. **⇒ 야간 /loop 총결(17사이클·커밋 18): R1 완주 → R2(실자본
게이트 1순위 폐쇄) → R3-s1+pin(결정핵 판정식 SSOT) → R4 도구(캘리브레이션 evidence-only). 잔여는 전부 장
데이터 게이트.**
**다음 우선순위(월요일 장 09:00~)**: ①divergence·S02~S07 cohort 첫 표본 확인 ②auction probe(첫봉 동시호가)
③첫 캘리브레이션 리포트 실행(run_calibration_report) ④백로그(S03d 디텍터·dead row·open_buys heat·
_derive_style public 승격·L1~L3 owner 판단 항목).
> **완료 트랙 history 는 커서에 남기지 않는다(2026-07-02 컨텍스트 다이어트).**
> 2026-06-20~2026-06-30 완료 블록(engine/ 12단계 갈아엎기·multi-sleeve·DATA_LIFECYCLE D0~D7·대시보드 재설계·
> 진입게이트 슬라이스 1~2.6·뼈대 substrate)= `docs/phases_archive.md` "## aibrain STATUS 커서 아카이브" 로 verbatim 이관.
> 2026-06-19 이전(measure-first 철학 기록)= 기존 슬림화로 제거. 완료 근거·이력 = `memory/MEMORY.md`·`docs/phases_archive.md`·git log.
> 커서 상한 = sync_claude_cursor.py 캡 + validate_state.py 가드가 기계 강제 — 초과 시 완료 블록을 archive 로 이관.

---
### [STATUS 커서 이관 2026-07-10 · cursor-cap 20k] 2026-07-06 월요일 장 세션 블록 verbatim
**[2026-07-06 월요일 장 게이트 4건 완료 + S03d 디텍터 개방 ✅ (첫 장중 세션·attended)]**
**재기동**: Mac 07:08 재부팅으로 봇 전체 다운(크래시 아님·boottime 실측) → restart_bot.sh shadow 재기동·
premarket/orb0906 catch-up 스캔 정상(후보 56 로드·observe 평가 가동). 봇 데몬 = launchd 미관리라 재부팅
자동복구 없음(수동 재기동 필요 — 재발 시 동일 절차).
**①auction probe ✅(268a1f5)**: 장중 실측 확정 — 동시호가 물량 = 09:00 첫봉 포함(J 계열 Σ분봉≈acml_vol
결손 0.25~-2.9%·첫봉 4~8x 스파이크 3종목) + `stck_cntg_hour`=봉 시작 라벨(같은 분 2회 조회 vol 증가 실증)
→ `KR_AUCTION_IN_FIRST_BAR=True` 실값화·S01 plan lock [x]. hazard 3건 research 박제(UN=NXT 프리마켓 혼입·
J 개장-이하 페이지네이션 전일봉 당일 오스탬프·미래 anchor placeholder). probe 스크립트 =
scripts/probe_kis_auction_firstbar.py. .gitignore first5m_volume 누락 보수.
**②첫 캘리브레이션 리포트 ✅**: run_calibration_report --days 7 첫 실행 — 창 내 12 trade(본 9·재라벨 3)·
전 전략 HOLD(insufficient_sample) = evidence-only 설계대로. F5 = 도구+첫 실행 완료(🔶) — **실폐합은
표본(n≥30) 후 첫 레지스트리 갱신 사이클**("완전 폐쇄" 표기는 과장이라 정정·owner 문답 2026-07-06).
**③divergence·cohort 표본 ✅관찰**: R1 카탈로그 첫 가동 실증 — 오늘 스캔 RECLAIM 5·CHASE 4·ORB 7 emit
(7/4 감사 'RECLAIM 0' 해소)·shadow 진입 2건 strategy_id 1급 각인 정상. divergence 0·전략 cohort 빈값 =
세션 초반/데이터 시차(자동 축적·내일 03:00 cohort부터 유의).
**④S03d 디텍터 신설 ✅(0372fa2·백로그 해소)**: 사문 전략(emit 생산자 0) 개방 — intraday_vote 자격 게이트
(above_vwap∧비리클레임[S02 귀속 보호]∧고가밴드밖[CHASE 정확 보수=새 매직넘버 0]∧VWAP 근접 dev≤2%[V2
anchored_vwap 승계 prior]) + registry emits + firewall 핀 3점 동커밋. 검수 v3-quant PASS(REFUTE 5축
[look-ahead·dead-open·CHASE byte-동등·배타 반례·style-flip 반례] 전부 기각·MINOR 2 즉시 반영 — 문서
드리프트 4곳 + support-None dead-arm 관찰 귀속). plan = S03_pullback/plan/02_s03d_detector.md. **정직
lock 잔여 = S08 1건**. pytest 6022→6026·ruff clean·order-path 무접촉. self-reviewed, no cross-model.
**⑤재부팅 자동 시동 ✅(233d247·owner 승인 방식 B·동세션)**: launchd `com.stockbot.v3.boot` —
RunAtLoad 1회→sleep 25→restart_bot.sh start. KeepAlive 없음(수동 --stop/--force 제어권 보존)·
AbandonProcessGroup=true(nohup 데몬 SIGKILL 침묵 실패 차단). bootstrap 발화로 멱등 경로 실증(기존
PID 무접촉·exit 0). 한계: 로그인 시 실행(미로그인 안 뜸)·크래시 복구 비범위(healthcheck 별도 트랙).
실재부팅 검증 = 다음 재부팅 launchd_boot.out. 구세대 데몬 plist 8종은 override disabled 확인(충돌 0).
**다음 우선순위**: ①10:00+ 스캔에서 S03d 첫 RETEST 후보/진입 확인(+support-None 카운트) ②내일 03:00
cohort 첫 전략별 표본 → 주간 캘리브레이션 폐회로 ③백로그(dead row 어휘 개정·intraday 태그 등록 검토·
zone 품질·S08 인프라 AB-0004·open_buys heat·L1~L3 owner 판단) ④다음 재부팅 시 launchd_boot.out 확인.

---
### [STATUS 커서 이관 2026-07-10 · cursor-cap 20k] 2026-07-06 /loop 총력 캠페인 세션 블록 verbatim
**[직전: 2026-07-06 /loop 총력 캠페인 ✅ — R3~R7 완주·R8 이론골격·F-등록부 대소진 (Fable 지휘·Opus 구현 3티어)]**
owner 지시("남는거 없이 전부·이론 정교 조사로 수치·R8/전 F 목표") → 조사 6기+구현 6기+검수 4기 오케스트레이션.
**R3 완주(e49d205+75938af)**: 입력 발산 3건 이론 판정·폐합 — L1 분모="당일 첫 관측 평가자본 앵커"(prop-firm
표준 의미론·양측 동결·durable)·L2 live realized=D2-net 공유함수(KR 비용 결정론 — cost_model SSOT 추출·이원화
0)·L3 committed heat 에 open_buys 편입. v3-safety PASS(MINOR 5 — F1 치유 재동결+F2 isfinite 즉시 반영·F3/F5
는 07 plan 귀속). **F3(이중엔진 발산) 완전 폐쇄**.
**R5 슬라이스1(3150a7c)**: BrokerOrderClient Protocol(예외 2형·reconcile 의무·OrderGateError 불변식 계약
docstring)+타입 주석 교체 = 런타임 0. 잔여(OrderAck 중립화·US 어댑터·3모듈 실승격)=us_flow U5.
**R6 완료(298825e·스코프 Fable 판정)**: `*_krw` 565건 rename 기각(커널-공유 표면만 정화 — 근거 §12 R6) —
세션/tz SSOT 우회 14곳 소거·Market enum US·캘린더 옵션 표면·live_boot env. KR byte-identical(stash 교차 증명).
**R7 완료(da05553+digest launchd)**: shadow 전이 텔레그램 푸시(observe 배선 — D1 최대 공백 폐쇄)·/pnl Gen2
통일(죽은 패널 해소)·거버너 노출 계약(생산자 실값은 후속)·strategy_id 축 병기·일일 digest(평일 16:20
launchd com.stockbot.v3.digest — owner 승인 범위). AB-0005 현행화(6 커맨드 기실재 적발).
**R8 이론 골격**: TR 전량 공식 확정(open-trading-api 원문 — 매도 모의 VTTT1006U 정답·V2 코드 오류 판정·시세
HHDFS00000300·rate 실전20/모의2건/초·daytime 모의 미지원)+도달성 probe 3/3 실측(현 키로 해외 시세 정상).
probe ③ 해소·①②⑤=미장 개장+해외 모의계좌(owner 계좌 리그 선택)+④ Alpaca(owner 수동) 게이트 — us_flow
research §1/§4 박제. U1+ 코드 골격은 probe ①② 후(소비자 없는 스캐폴딩 금지).
**S08 개방(e0ddae1·AB-0004 해소)**: catalyst_age_sec 생산(Naver pub_date 초 단위 = 유일 원천·DART 일단위
불가 판정)→dead gate 부활 + EVENT_CONTINUATION 랭커-합류점 복합 자격(형상∧surge∧신선∧레벨∧비공시차단 —
_RANKER_GRANTED_PLAYBOOKS 핀+집행화 4bc7de3)+catalyst 유형 측정 스탬프(theme_cluster 소비자 부여). manage
값 무주입(어닝 보유↔수주 익절 반대방향 — 중도보간 기각·유형 cohort 후). 검수 v3-quant PASS(MINOR 7 반영).
**F-등록부 대소진(c88d323+3150a7c)**: §11.1 = 1·C2·D·F·G·H/J·K·L·M·N ✅(11행 중 10 — E 만 enrich 배선 잔여)
·§11.2 = F3·F6·F8·F10 ✅ + F13 8/10 ✅(b=inert 증명·h=소비자 생김 포함). **전체 잔여 = E·F7 배선(신규 지수
provider = owner 설계)·F11(분봉 데이터 게이트)·F12 잔여(S08 값 표본 게이트·time_stop AB-0003)·F13-i(owner
갈림길: family_scores 제거 vs 활용)·F13-j(A4 데이터 게이트) — 전부 귀속 명시(§11 현행화 커밋).**
검증: pytest 6022→**6152**(+130·전 병합 게이트 재실행)·ruff clean·워크트리 4기 직렬 병합(충돌 1건 해소)·
검수 4기(v3-safety×2 PASS·v3-quant×2 PASS·FAIL 0)·봇 신코드 재기동(전 기능 라이브). self-reviewed, no
cross-model(상시 — 흡수 게이트 = 실자본 점화 체크리스트·`--account-equity=0` 항목 신설).
**owner 결정 2건 처리(동세션 오후)**: F13-i=**B 활용**(質×타이밍 2축 후보평면 그릇·착수=cohort 표본
2~3주·04 plan 등재) · F7=**A 배선 완료(e887e10+22f142b)** — KrxBoardContextProvider(pykrx 지수
1001/2001+시장 flow·KIS 는 264봉 요건 미충족이라 mechanism 교체 승인)로 dormant builder 가동·
confidence 1/7 해소. 검수 v3-quant PASS with fix(MAJOR-1 pin tautology 즉시 수정·MINOR 2건 03 plan
귀속). pytest 6152→**6169**. **§11 잔여 = E(enrich 배선)·F11/F13-j(데이터 게이트)·F12 잔여(표본 게이트·
time_stop AB-0003)뿐 — owner 갈림길 0.**
**A축 편중 해소 1차(동세션 오후·owner 문답 "왜 S04만 진입")**: 근본원인 실측 = 후보 생산 편중(돌파
엔진 emit-band 비대칭: detected OR near 255건 vs 비돌파 완전확정만 6/433 — 엔진 수 16:5 는 표면).
재분류 기각(베이스 6종 = 돌파 기하·tail_reversion 선례)·V2 재활용분 없음(전량 기이식) 확정. 2트랙
조사(외부 문헌 4병렬 — QS 눌림 SPY 28y 승률 82% 규칙·Connors RSI2·KR 반전 우세 A/B 정합 / 내부
실측) → **A-1 구현(2d859aa)**: Connors 반전 대안 경로+QS 눌림 경로(detect_swings 재사용·피보 기각)+
52주고 근접존 0.88-0.97(G-H 파생 prior). 검수 v3-quant PASS(4축 기각·MINOR 3 — F1 박제 반영).
pytest 6169→**6186**. B축(archetype min-guarantee floor)은 설계 확정·착수 게이트 = 절단 발생 시
(현재 28<60 = inert 정직 — 04 plan 박제). 잔여 = SWING_BASE 신설 defer(C급)·태그 _DETECTED 승격
owner 판단·16:10 measurement 스캔이 신 경로 첫 실전.
**EOD 실전 사고→근본수정(b9124c5·동세션 저녁)**: 16:10 measurement 스캔이 **미세 RR round-to-0.0**
(신규 눌림 기하: 타깃 entry+10원·원거리 스톱 → rr 0.002→round→0.0→schema positive-finite 거부)로
파일 전체 write 사망 — A-1 이 첫 실전에서 1달 잠복 결함을 노출. rr<=0→honest None 가드(동함수
raw_stop 가드와 동일 계급)+정확 재현 회귀 테스트(TDD red→green)·derive_scenario=thin adapter 라 전
경로 커버. 수동 재실행 성공(17:00 KR_CLOSE 파일·rr==0.0 0건 실증). pytest 6187.
**신규 경로 첫 관측(정직)**: 오늘 EOD 30후보에서 A-1 태그(OVERSOLD_CONNORS/QS_PULLBACK) 발화 0·
SWING_PULLBACK_BUY 0 — bear 레짐 1표본이라 사문 단정 불가(내일 장전 전체 유니버스가 실측정).
연속 0이면 scout 계층 편향(눌림=저RVOL이 scout 에서 탈락?) 을 reject_tracker 로 조사. 16:20 digest
첫 실행 ✅(정각·정상 출력)·전이 푸시 = 오후 무진입이라 검증 이월(모니터 상시).
**저녁: US 착수 관문 통과(owner 재정의+최종 통합검수)**: ①owner 결정 = **모의투자 전면 배제·US 도
shadow-first**(R8 최대 게이트 해소·probe ①② 실거래 전환 시점 이월) + TOSS_API_KEY 주입 보고.
②API 매트릭스 조사 = **US 분봉 이력 TR 실존**(HHDFS76950200·120봉/콜·다일 소급 — US shadow 봉 축
단독 충족)·US 시세원 = KIS 해외 단독 판정·**토스 스코프 결함 S2**(시세-only 없음 — discord 주입 절대
금지·보조만). ③KR 최종 통합검수 2기(35커밋 상호작용/측정계보 fresh-context) = **양축 PASS·US 차단 0**
— 반영 3건(82625af): heat 틱내 grow(S2·비-tautology 실증)·entry post-round 가드·catalyst 유형 저널
동결(MAJOR — 4단 계보 단절 폐쇄). pytest **6188**·재기동 완료.
**다음**: ①US 자동매매 설계(us_flow — shadow-first 재정의판) 착수 ②내일 장전 A-1/S03d/S08 후보 발화
관측(연속 0 = scout 편향 조사)·cohort 첫 전략별 표본 ③time_stop 배선(AB-0003) ④KIS 해외 시세 지연
등급·토스 rate probe(미장 개장 시).

---

## [STATUS 커서 이관 2026-07-11] 2026-07-07 /loop S0D 동적 트레이딩 재설계 (verbatim)

**[직전: 2026-07-07 /loop S0D 동적 트레이딩 재설계 — P0~P2 완료·P3 대부분·P4 진행 (Fable 지휘·Opus 구현/검수 위임)]**
owner 정정(불타기 허용·계획 물타기 허용·ATR 고정 손절 폐기→차트 구조·북극성=전문 트레이더 동적 방식,
memory feedback-pro-trader-dynamic-20260707) → 리서치 6축(외부 4+내부 2 박제)→설계 SSOT
`flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md`→슬라이스마다 구현(opus·worktree)→
검수 1기(v3-safety/code-reviewer)→적발 수정→ff/merge→박제 사이클. **완료·병합**: P0 손절구조화(stop_source
9전략·buffer 0.4 SSOT·min-floor·MAX_STOP_PCT 게이트 — S1 결함[손절폭 22~44%→R 임계 도달불가] 제거)·
P1 레벨맵(L1 주봉/L2 MA/L3 피보[네임스페이스 격리]·L4 measured-move 9패턴·L5 Value Area·L6 24소스 병합기)·
P2(T-1 target 재설계·T-3 MIN_RR 게이트·T-2 부분[R-사다리 기실재·잔여=target-앵커 TP1 진행 중])·
P3 **전항목 완료**(M-1 BE노브·M-2 Chandelier 트레일[20k fuzz]·M-3 giveback·M-4 피라미딩[1R 불변]·
M-5 계획물타기 확장[breakout 리테스트 사다리]·M-6 NEWS_INVALIDATION·M-7 time-stop·M-8 종가확정 이탈·
M-9 부분손절[기본 off 노브])·P4(X-1 RVOL·X-2 chase R:R 정규화·X-3 VI 게이트·X-4 reap 강화·X-5 점심 억제).
슬라이스 11개 전부 검수 1기(F1 plain-S/R 오염 등 실결함 적발→수정 포함)·병합·pytest exit 0(6675+)·ruff clean.
**코드 슬라이스 전부 완주(13개)**: +T-2 target-앵커 TP1(min 결합·byte-불변 그리드 증명)·L-7 VI 레벨
(prior_close 운반·역산 probe REJECT)·X-5 점심 억제·X-6=M-4 충족 판정·F5 셔플 가드. 세션 커밋 49·
pytest 6717 passed exit 0·ruff clean. **잔여 = owner 게이트만**: ①T-4 커버리지(top_n 확장 비용)
②live 배선 일괄(P6-4/5: pyramid ADD·news·time-stop bars_held·target 스탬프·VI 벽 소비 — order-path
검수 필수) ③~~skeleton→main 승격~~ ✅완료(owner 승인 2026-07-07 밤 — main==skeleton 동일 커밋 96ca415·정본=main 복귀) ④shadow A/B 노브(RISK_CUT spec opt-in·TP1_ANCHOR
structure_target·ARM_R 2.0) ⑤trail_basis cohort 스탬프(창의 후보). 봇 신코드 재기동 후 내일 장부터
신 시나리오·관리 실측정.

---

## [STATUS 커서 이관 2026-07-11 #2] 2026-07-08 오후 대시보드 문답 → 구조 시나리오 + 하락장 저점매수 (verbatim)

**[2026-07-08 오후 대시보드 문답 → 구조 시나리오 + 하락장 저점매수 (attended)]**
owner 대시보드 관찰 2지적: ①빈칸=설계부족(모든 후보 계획 필요) ②하락장 저점매수 왜 0. **진단**: 대시보드 fabrication 0(전부 read-through)·빈칸=`build_trade_plan` playbook 종속(누락 아님)·저점매수 **원천차단 아님·coverage 공백**(dip-buy 엔진 3종 전부 close>MA200 우상향 필수→하락장 SWING_PULLBACK_BUY 0). **②+③ 구조 시나리오**(739d304·검수 MERGE-OK): 레벨맵 generic 지지-눌림(archetype None만·playbook 있으면 byte-identical·243케이스 airtight)·nearest_support_zone_below(셋업독립 원료 vp/weekly/ma/supply 병합)·ladder_leg 후보적재(트레이더 동일 순수함수)·진입격리 이중게이트 → **모든 후보에 1/2차·손절·타깃 표시(참고)·봇은 그것만으론 진입 안함**. **CRR 저점매수 셋업**(13d6f50·검수 MERGE-OK): 조사 양트랙(순수 oversold net-negative·Choe-Kho-Stulz KR 반증 / 투매소진+반전확인+질필터 결합만 조건부 net-positive) → DOWNTREND에 MA200 대신 CRR (하드④volume reclaim 종가·⑤질필터 AND ranker cross-vote S08동형=falling-knife 방어선·soft①②③ env prior≥2) → VALUE_PULLBACK_BUY 신규 playbook. knife 우회 0 재현 확인·oversold.py 무접촉. pytest 9328→**9343**·ruff clean·봇 재기동(playbook 10개·에러 0). **shadow 관측 = CRR이 순진한 저점매수와 실제 다른지(cohort net-R 반증)**. owner 재지적: shadow-iteration 단계선 live-자본 게이트로 매 결정 hedge 금지(memory feedback-two-trading-modes 4항).
─────────────────────────────────────────
**다음**: ①오늘 장 shadow 첫 실측(동적 사다리 placement·공존·time-stop·뉴스청산 발화
관측) ②사다리/동적배치 live 배선(파리티 갭) ③②-s2 ④cohort 표본→R4 실폐합.


---

## [STATUS 커서 이관 2026-07-11 #3] 2026-07-08 새벽 야간 캠페인 — 전략주입 배선·사다리·live 배선 (verbatim)

**[2026-07-08 새벽 야간 캠페인 ✅ — 전략주입 배선 ①②③(shadow)·사다리 이론구현+실배선·live 배선 2종 (Fable 지휘·opus 구현 5+검수 5)]**
owner 지시(사다리 이론값 종목별 동적·동적관리 완벽·배선 1~3 병렬) → 조사 3기(외부 이론·내부 지도·②③ 지형도)
→구현 5기(워크트리 격리·파일 소유 분할·병합은 lead 직렬)→검수 5기(v3-safety×3·v3-quant×2). **완료·병합 8**:
①**배선① 화이트리스트 파생 붕괴**(a664e61 — strategy_catalog 신설·전략 추가=카탈로그 1행+정책 1행+firewall 핀
[브레이크 보존]·PLAYBOOK_ORDER/_RANKER_GRANTED 파생 byte-identical 기계증명) ②**배선②-s1 관찰 승격**(orb5_pos_pct
·session_high_offset_pct 측정축·additive) ③**배선③-a 재키잉**(shadow book `symbol|strategy_id` 복합키·v1 무손실
복원·거동 불변)+**③-b 공존 개방 = F2 완전해소(shadow)**(dedup=(symbol,strategy)·종목합산 cap[max_position_pct
재사용]·PLAYBOOK_ORDER 결정론 순회·EOD per-position 격리 확인 — **검수 F-1 MAJOR 적발·근본수정**[공존+악재공시
시 interval-gate로 2번째 setup 청산 누락 → 패스당 심볼 1회 폴 캐시·red→green 기계증명]) ④**사다리 동적 배치**
(기하 0d70652+실배선 c11dac5 — 구조앵커+ATR 폴백·Bulkowski n=1,956 되돌림 59%/무효화 67% 이론값·SPLIT 60/40→
50/50[QS 유일 실증]·env 노브 기본 ON·임펄스=분봉 데이터 게이트 honest None·provenance cohort 축) ⑤**live
time-stop bars_held**(ba50531 — AB-0003 time-stop 축 해소[sector cap·쿨다운 잔존]·shadow parity·재시작 내구)
⑥**live NEWS_INVALIDATION**(48f003f — M-6 판정기 재사용 SSOT·중복 DART 폴 0). pytest 6717→**6820**(+103)·ruff
clean 유지·병합 게이트가 교차 스큐 1건(③-a×time-stop 테스트) 적발·수정. 검수 잔여 전건 = plan §5.5 귀속
(공지-only 0·AB-0003 과장 정정 포함). ⑦**live 피라미딩 ADD ✅**(85c2fe3+014fe7d — 편차 승인[paper view 구조 제약 실증→shadow 동형 관측가 grow]·검수 S2 이중매수 창 적발→durable 멱등 마커+boot 5분기 수정·live 배선 3종 완주 = pytest **6843**). ⑧**사다리+동적배치 live**(65e0751+d7d058d — QUEUE 진입 개통·arm×leg2 disarm 양측·MAJOR 1 수정) ⑨**②-s2 dual-run**(08416e9 — 재구성 divergence 측정·컷오버는 실측 게이트) ⑩**공존 live A+B = §10 파리티 게이트 완주**(재키잉 33d265f+개방 ec1d70a — MAJOR 4 적발·수정·재검 CLOSED[크래시윈도우 스톱상실·크로스페이즈 직렬화·escalation 유실·base_gross 이중계상]·직렬화=귀속 결정론). pytest **9074**·검수 11기(FIX 사이클 4). **잔여**: MODE=paper 명칭 소슬라이스·②-s2 컷오버(divergence 실측)·pyramid×ladder R회계(owner 갈림)·T-4(owner)·점화 attended=공존 크래시윈도우 셰이크아웃. 봇 재기동 완료

---

## [STATUS 커서 이관 2026-07-11 #4] 2026-07-09 MAX_POSITIONS 완전제거 + 미장 종합리서치 + 진입0건 재진단 + B-1 슬라이스1 (verbatim)

**[2026-07-09 attended — MAX_POSITIONS 완전제거 + 미장 종합리서치 통합 + 진입0건 정직 재진단 + B-1 슬라이스1]**
owner 방향 재정렬: **미장=수익 1순위·국장=성숙 샌드박스**(memory `feedback-us-priority-aggressive-20260709`).
트레이딩 철학=**비대칭 공격**(벌 때 확실·잃을 때 조금·"1%×100=파산"·널널한 1차+계획된 2차 사다리+동적관리·
과도한 안전차단 거부). **완료·커밋 3**:
①**MAX_POSITIONS 완전제거**(9db9c61 — owner "개수 한도 폐지→시드% 노출로 관리". 근본진단[조사2기]→coder
완전제거 16파일[dedup·gross·heat 보존·직교축]→검증[신규회귀 0: main 35 vs 워크트리 33 실패집합 ⊆·coder
"0 failed" 오보고 적발·정정]→v3-safety MERGE-OK→커밋. 동시 포지션수는 이제 MAX_GROSS_EXPOSURE_PCT(100%)·
heat(6%)·dedup만 유계. env `MAX_POSITIONS=5` 는 inert). ②**미장 종합리서치**(da7cbd8 — 151 Trading Strategies
논문 분석[3장 Stocks만 관련·모멘텀 KR≈0 vs US강 정반대·PEAD/저변동 KR 최강 prior] + us_flow/research.md
1파일 통합[research_master 삭제·§0 안내지도·철학·팩터 prior·API]). ③**B-1 슬라이스1**(dadf74b — `loose_entry.py`
진입모드 결정로직[grade∈{A,B}∧¬과열∧돌파∧근접→LOOSE_IMMEDIATE 1/3·순수함수·테스트 27·**WIP 미배선**·
enabled=False 기본]). **진입 0건 정직 재진단(코드+실측 반증)**: owner "다 풀백 대기" = **거짓**(돌파 WATCH
대기지 풀백 아님·shadow 12건 진입 실재·5보유 전부 SWING_BREAKOUT). 진짜 원인 = **돌파 쏠림(24/38)+완벽점
대기**(watcher `_breakout` price<trigger→WATCH). "밑에서 입벌림"=ladder leg1/leg2 표시 오인. **owner 결정
확정**: 진입모드 A+B등급·1/3 트랜치·B-1 먼저. **잔여/다음**: ①**B-1 슬라이스2**(order_loop.py:2980+observe_loop
override·트랜치=risk_mult×1/3[사이저 무변경]·loose는 entry_confirm 우회·**2/3 추가=ladder/pyramid 경로 설계
미해결**[다음 반복 첫 착수]·env `LOOSE_ENTRY_*` 기본off·측정스탬프·v3-safety) ②봇 재기동(MAX_POSITIONS 제거
shadow 반영·슬라이스2까지 묶어서 권장) ③heat cap 상향 원하면 env `RISK_PORTFOLIO_HEAT_LIMIT_PCT`(firewall→
owner 또는 코드 default) ④테스트 hermeticity 부채(order_loop 통합테스트 실 KIS 캘린더 호출→네트워크 없으면

---

## [STATUS 커서 이관 2026-07-11 #5] 2026-07-09 Grok 교차검수 채널 + 브랜치 대청소 + hermetic 부채 + 슬라이스1 (verbatim)

**[2026-07-09 attended #2 — Grok 교차검수 채널 + 브랜치 대청소(72→5) + hermetic 부채 해소 + flow-upgrades 재구현 슬라이스1(SWING_QUALITY 검색식)]**
①**Grok 모델-독립 교차검수 채널 편입**(3e7a235 — `invoke-grok` 스킬·`grok-4.5` 실측 가동[v0.2.93·auth·free
liveness]. Codex 폐기 후 빈 모델-독립 교차를 메움·**고위험만 예약 소환**[order-path·risk·kill_switch·라이브
점화]·일상은 자체 스택 단독[쿼터 절약]. Grok 실소환만 `+ cross-model (grok-4.5)` 표기. 지침=`internal_review.md`
상단배너+§8·CLAUDE.md Codex블록. memory `reference-grok-cross-model-channel-20260709`. ⛔Codex 규율 불변).
②**브랜치/워크트리 대청소**(72→5 브랜치·워크트리 35 제거[.claude/worktrees 32+bold-khorana+외부 2]. 병합
완료 67개 `-d` 삭제[병합확인·유실 0]. 보존 4=preserve×2·wip-botched·flow-upgrades[재구현 참조]).
③**hermetic 부채 해소**(2d76e69 — bold-khorana uncommitted conftest fixture 차용: order-loop 통합테스트 KIS
캘린더 네트워크 chokepoint(_fetch_window) 차단·프로덕션 honest-None byte-identical·프로덕션 코드 무접촉. STATUS
잔여 "hermeticity 부채" 종료. 네트워크 없으면 ~35 실패하던 것 해소).
④**flow-upgrades 차용가치 조사**(researcher 2기): **통짜병합 불가**(main scanner→engine 이관 499커밋 전진). 살릴값=
검색식레이어 ①MEGA_MULTIDAY·②SWING_QUALITY(MISSING·HIGH)·③Minervini SEPA(PARTIAL·MED). ⑤ScenarioObject
(superseded)·⑥폴더재구성(obsolete)·⑦SSOT유틸(위치obsolete)=폐기/별도트랙. **owner 결정=재구현**(국장 수익=밤낮
돈벌기·국장 완성이 미장 완성도로 이식).
⑤**검색식 레이어 슬라이스1 = SWING_QUALITY**(2b2140a — `engine/ranking/screeners.py` 순수판정+`_SCREENERS`
레지스트리[새 검색식=1행]·candidate_ranker `_build_ranked` 배선 1줄·signal_unit_registry PER_STOCK 등록. 6 이진태그
AND[STOCK_TREND_UPTREND∧LEVEL_CONFLUENCE_*∧VOLUME_DRYUP∧FUND_QUALITY_STRONG∧REVERSAL_CONFIRMED∧RS_LEADER]→
SCREENER_SWING_QUALITY cohort[family={}·측정축·랭킹/진입 무영향]. import 3·리터럴 3[drift-guard producer 소스 read].
v3-quant 적대검수 계약5항 유지[measure-then-weight·look-ahead-safe·PER_STOCK무결성·배선위치·family disjoint]·
S0~2 결함0·S3 1건[STOCK_TREND 가드 로컬약함] 즉시견고화. pytest 9339→9351·ruff clean. self-reviewed, no cross-model).
**다음**: ①**슬라이스2=trend_template 풀 SEPA 7기준**(TREND_TEMPLATE_PASS 생산·데이터 요건 MA50/150/200·52주
고저·main은 coarse 2-MA trend_state만 = engine/signals/specialists/trend_state.py·브랜치 trend_template.py 165줄 참조)
②**슬라이스3=MEGA_MULTIDAY**(②의존·기존 태그 AND/OR 조합·상방여유 LIMIT_UP_FAR/MID·천장 OVERHEAD_CLEAR/LIGHT)
③shadow 관측=SCREENER_SWING_QUALITY forward edge(cohort net-R·표본 후) ④flow-upgrades 브랜치=슬라이스 완주 후
처리 ⑤(기존 잔여) B-1 슬라이스2[order_loop observe override·2/3 ladder 경로]·②-s2 컷오버·heat cap·테스트 hermeticity(✅③으로 해소).
~35 실패·별도 task chip). self-reviewed, no cross-model.

---

## [STATUS 커서 이관 2026-07-11 #6] 2026-07-10 검색식 슬라이스3 (verbatim)

**[2026-07-10 attended — 검색식 레이어 슬라이스3(MEGA_MULTIDAY) + 완전 SEPA-8 조합 완성]**
슬라이스2 producer(TREND_TEMPLATE_*) 위에 screener 조합 2개 추가(screeners.py 얇은 태그 조합·slice1 SWING_QUALITY 동형).
자료조사(브랜치 MEGA 명세·태그 가용성) 1기 → 원칙A 태그 8종 producer 직접 대조 → 구현 → v3-quant 적대검수 MERGE-OK.
**완료·미커밋(이 블록 직후 커밋 예정)**:
①**MEGA_MULTIDAY**(`SCREENER_MEGA_MULTIDAY` — 브랜치 `feat/flow-upgrades:mega_multiday.py` byte-identical 6게이트 AND·
내부 OR): `TREND_TEMPLATE_PASS ∧ (VCP∨MOMENTUM_52W) ∧ (VOLUME_DRYUP∨VOLUME_MONEY_SURGE) ∧ RS_LEADER ∧
(LIMIT_UP_FAR∨MID) ∧ (OVERHEAD_CLEAR∨LIGHT)` = "며칠 크게 갈 강세"(SEPA성숙+베이스돌파+거래량+RS+상방여유+천장비혼잡).
②**완전 SEPA-8**(`SCREENER_SEPA_STAGE2` = `TREND_TEMPLATE_PASS ∧ RS_LEADER` — 슬라이스2 가격구조 7기준 + RS #8[RS≥80]).
③배선: screeners.py `_SCREENERS` 2행 추가(SCREENER_TAGS 1→3 자동 파생)·candidate_ranker/signal_unit_registry 무접촉
(자동 관통). 리터럴 3종(VCP·MOMENTUM_52W·VOLUME_MONEY_SURGE)=registry 튜플 멤버십 transitive drift-guard(import 상수 5종).
④테스트: SEPA 5 + MEGA 9 = 14 신규(내부 OR 대체·NEAR/HEAVY 배제·포함관계·drift-guard). test_signal_unit_registry
카운트 갱신(PER_STOCK 68→70). **screener 34 pass·ruff clean.**
⑤v3-quant 적대검수 **MERGE-OK**: 계약 5항(조합로직·태그8/8정확·trade-inert 구조증명·포함관계 무해·커버리지 사문아님)
전부 통과·**S0~S2 결함 0**. S3-a(주석경로 축약=cosmetic·slice1/2 일관)·S3-b(프리마켓-데일리 scoping 정직표기)=조치불필요/
잔여위험. self-reviewed, no cross-model(scanner-side 저위험·Grok 고위험 예약 미소환).
**⚠️ 발견(내 변경 무관·별도 트랙) = candidate_loader date-bug**: `tests/unit/test_candidate_loader.py` 12개가
`RejectReason.EXPIRED`로 실패 — 근본원인=candidate 만료 판정이 **벽시계 now 의존**, UTC 15:00(=KST 07-10 자정) 경계 넘어
fixture 만료시각이 과거화. **stash 격리로 내 ①② 변경과 무관 확인**(slice2 커밋 9366 pass였던 게 날짜만 롤오버돼 실패).
프로덕션 expiry 로직인지 테스트 fixture 결함인지 별도 조사 필요.
**다음**: ①**candidate_loader date-bug 근본조사·수정**(별도 세션·프로덕션 expiry vs fixture 판정·KST/UTF 자정 경계 hermeticity)
②shadow 관측=SEPA_STAGE2·MEGA_MULTIDAY cohort forward edge(프리마켓-데일리 eligible 모집단 내 tagged vs untagged·
SWING_QUALITY와 동일 측정 사이클) ③검색식 레이어 추가 변종(MEGA_MULTIDAY_NEAR·TEMPLATE_NEAR — 브랜치 미구현·owner 판단)
④flow-upgrades 브랜치 잔여 처리(슬라이스 완주 후) ⑤(기존 잔여) B-1 슬라이스2·②-s2 컷오버·heat cap.
**잔여위험(귀속)**: S3-b(cohort 프리마켓-데일리 scoping → forward edge 판독 시 모집단 명시·②shadow 트랙)·candidate_loader
date-bug(①별도 조사 트랙).
─────────────────────────────────────────
**[2026-07-09 attended #3 — flow-upgrades 재구현 슬라이스2: Minervini Trend Template(SEPA 7기준) producer 신설]**
검색식 레이어 슬라이스2 = **`TREND_TEMPLATE_*` producer 신호 신설**(슬라이스1 screeners 조합과 달리 producer 선행 필요 —
조사 A 판정). 자료조사 이중트랙(내부 구조·데이터 가용성·SEPA 정본) 3기 → 브랜치 `feat/flow-upgrades:...trend_template.py`
**byte-identical 이식**(import 경로만 `engine.signals.specialists._util`로 교체) → 배선 5곳 → v3-quant 적대검수 PASS.
**완료·미커밋(이 블록 직후 커밋 예정)**:
①**신규 producer** `engine/signals/specialists/trend_template.py` — compute_trend_template(SEPA 7기준: MA150/200 정배열·
MA200 상승≥22거래일·MA50 정배열·close>MA50·52주저점+30%·52주고점-25%이내)·TrendTemplateParams(__post_init__ 가드)·
PASS/NEAR(≥5)/FAIL 3-grade·honest-None(불충분/손상/degenerate)·windowed validity(최근 252봉)·순수 stdlib+_util.
RS(#8 정본)는 **의도적 제외**(별도 RS_LEADER 엔진 위임 — screener 레이어 AND 조합 시 완전 SEPA-8).
②**배선 5곳**(trend_state_engine 동형): 어댑터 `trend_template_engine`(cohort.py·family={}·trade-inert)·__init__ export·
specialist_runner `_ENGINES` 실행dict·engine_registry EngineSpec(DAILY_STRUCTURE/COHORT_AXIS)·signal_unit_registry
`("trend_template", TREND_TEMPLATE_TAGS)` 측정등록(import 상수 drift-guard·PER_STOCK partition disjoint).
③**테스트**: 순수판정 11(브랜치 이식·회귀가드 포함)+어댑터 emit 4(PASS/FAIL/NOT_EVALUATED)+registry/engine_registry 카운트
갱신 4곳(PER_STOCK 65→68). pytest **9351→9366** passed·ruff clean.
④**v3-quant 적대검수 PASS(apply now)**: 계약 6불변식 전부 실코드+수치 probe 통과(trade-inert·look-ahead-safe·SEPA
정확·PER_STOCK 무결성·배선 5곳 정합·honest-None). **S0~S2 결함 0**. S3-2(doc-drift·§3-J latent — signal_unit_registry
docstring이 state류 DEFERRED라 서술하나 trend_template 등록과 모순) **즉시 반영**(docstring EXCEPTION 1줄). self-reviewed,
no cross-model(scanner-side 저위험·Grok 고위험 예약이라 미소환).
**다음**: ①**슬라이스3 = MEGA_MULTIDAY**(기존 태그 AND/OR 조합·screeners.py 패턴에 적합·상방여유 LIMIT_UP_FAR/MID·천장
OVERHEAD_CLEAR/LIGHT) ②**screener 레이어에서 완전 SEPA-8 조합**(screeners.py에 `TREND_TEMPLATE_PASS ∧ RS_LEADER` 검색식
1행 추가 → S3-1 라벨 오도 자연 해소) ③shadow 관측=TREND_TEMPLATE_PASS cohort forward edge(trend_state 2-MA 대비 우위 여부).
**잔여위험(귀속 명시)**: S3-1(라벨 "PASS"가 RS #8 제외 오도 여지 → **②screener RS AND 조합으로 해소**·측정 태그라 실피해 0)·
측정 비대칭(subset trend_state는 미측정 vs superset trend_template 측정 — 역할 상이라 결함 아님·**owner 판단 별도 트랙**).


## aibrain STATUS 커서 이관 (2026-07-12 — 20k 상한, verbatim)

현재: **[2026-07-12 /loop #10 — ★S6 완료: 운영표면 분리 (디스크풀 중단 복구 → 완결·검수 6건 근본수정)]**
/loop 자율 계속. 직전 세션이 S5 박제(2fad373)·S6-A(4d2698b) 커밋 후 S6-B 도중 디스크 풀로 사망 —
미커밋 52건에서 재개해 완결. **산출**: ①surface/ 확정(out_*·v3_discord 소멸·봇 진입점 surface/discord/
main.py·**scan_runner=코어 귀속 trade/infra/**[코어가 v3_discord import 하던 역전 해소]) ②표면→코어
요청 마커 경계(surface_requests write/consume·surface_intake 수동 워치 집행·러너 drain — /watch_add·
/watch_remove·/scan refresh = 마커만) ③**SurfaceEnvGuard 실배선**(KIS_* 전 네임스페이스 거부 — prior
세션 가드 신설 후 미배선 dangling 해소·security.md §Boot Guard 재작성) ④알림 sink 분리(notify 코어+
telegram 표면 — order/observe 루프 diff는 import 재배선+docstring뿐, lead AST probe 증명) ⑤dashboard
재소싱(surface_reader·honest/broken-blank) ⑥경계 테스트 승격(코어↛surface.discord·surface↛order-path
5 prefix). **검수**(code-reviewer 1기 → lead ground-truth 6/6 채택·근본수정): S2 워치리스트 lost-update
레이스(스캔↔intake 스레드)→CURATION_WRITE_LOCK 직렬화 · S2 save실패 drain 유실+거짓 docstring→재큐잉+
정직화 · S3 never-raise 미달(RecursionError poison-loop)→read_json_state SSOT 교체 · S3 DATA_STATE_DIR
상대경로 footgun→boot log+env 안내 · S3 경계 prefix 확대 · NIT 사멸명 라벨. verdict = `self-reviewed,
no cross-model`(표면·비 order-path — order-path 인접분은 AST 증명). 검증: **pytest 9872 수집/0 failed/
2 skipped(선재 pyarrow)·ruff clean·구경로 실행 참조 0**.
**잔여 귀속(result.md 5건)**: scan_runner CLI env 귀속·cross-process 레이스(→S7 CLI 거취)·실 discord.env
KIS 키 정리(봇 재기동 시 fail-loud)·provenance 리터럴(→S7)·launchd plist dormant(기존 게이트).
**다음**: ①**S7 청산·재기준선·shadow 재가동 검증**(구 구조 잔재 0·v3_trader 거취·전체 재기준선·장중
실관측) ②캠페인 완주 후 스캔·진입 전략 알파 구체화 루프(owner 2026-07-11) ③(평일) rate+264봉+TR_ID probe.
─────────────────────────────────────────
현재: **[2026-07-11 /loop #9 — ★S4 완료: 진입·집행 직결 (커밋 8·v3-safety MERGE-OK + Grok 교차 실소환)]**
/loop 자율 계속. S4 = 캠페인 최대 order-path 수술 완주: ①entry/risk/execute/manage/infra 전부 trade/ 이주
(byte-identity AST 증명·발주 유일 지점 1곳 불변) ②**candidate 파일경계 → 시나리오 큐 경계 컷오버**(동등성
2단 증명[직렬화+order_tick entry_evals 완전 동일]·candidate_loader/WatchQueue 폐기·candidate_view 임베드
과도기) ③**E2 발주 게이트 flip**(prod∧ENABLE_TRADING∧CONFIRM 3중·8조합 probe·paper 제출 폐기·기본 잠김=실매매
금지 불변) ④**단일 러너 trade.infra.runner**(TRADE_MODE=shadow|live·스캔 in-process·supervise 편입·restart_bot
단일 spawn·env 2줄 flip) ⑤RunMode.LIVE 파티션 분리(state/live 물리 disjoint). lead 판정: F1 임베드·F2 큐=진입
SSOT(scenario-less 제외+skip 관측)·E2는 러너와 원자 병합(coder STOP 2회 정당 수용).
**검수**: v3-safety MERGE-OK(S0/S1 0·고유적발 RunMode 파티션) + **Grok 교차 실소환**(게이트 우회 반증 실패=
건전·MAJOR 4 적발[리로더 ENTERED 재주입·record_fire 계약·paper 문구·거짓위안 테스트]) → fix 7건 일괄 수정.
verdict = `self-reviewed + cross-model (grok-4.5)`. 최종 **9790 passed/0 failed**.
**점화 게이트 4항 등재**(plan.md): TR_ID side probe·live 파티션 clean·verdict 병합·지표피드 env 게이팅 재검.
**교차검수 문서(CROSS_REVIEW_2026-07-11) lead 판정**: 체결 plant 낙관+센서off — 순서 함정 채택(센서 수리→
live 잔차 캘리브→환류·live 잔차는 owner 승인 게이트)·F1~F4 전건 S5 귀속.
**다음**: ①**S5 관리·학습 재설계**(shadow_lifecycle↔order_tick 수렴·plant 센서 수리·record_fire 배선·
prior-write hard gate) ②S6 표면 ③(평일) rate+264봉+TR_ID probe.
─────────────────────────────────────────
**[2026-07-11 /loop #8 — ★S3 완료: 전략 결정핵 통일 (aadc688·4f2909e·c79e59c·115f15f — 통점 d·e상류 해소)]**
/loop 자율 계속. 조사 2트랙 → lead 판정 D3-1~D3-8 → coder 6기(1기 API오류 재투입) → v3-quant MERGE-OK(S0/S1 0).
**산출**: ①**2단 라벨**(scan_strategy 1차·entry_strategy 2차 — owner 표시 계약) ②**매트릭스 단일 SSOT**
(trade/strategy/matrix.py 21행 — 부여 3계층[어댑터 stamp 12곳·registry·랭커 grant]→랭커 단일 lookup·부여
byte-identical per-tag 전수 probe·확대 0%) ③**regime canonical**(market_regime 5-factor+ADX·구 ma20 제거·
conviction/order-path diff 0·264봉 경보) ④**Signal 계약**(conviction[-1,1]+thesis+abstain·date-as-of·상수 0)
⑤**시나리오 보장**(6케이스+scenario_gap_reason — 빈칸 무설명 구조적 불가) ⑥**PULLBACK_MOMENTUM_LEADER 신설**
(donsan 3-tier·첫투매 v0·RS_LEADER 대장주 v0·**T1/T2 SWING_PULLBACK_BUY 즉시 부여**[lead prior-first 교정 —
coder의 measure-first 미루기 반려]·T3=CRR 게이트). 검증: **9730 passed/0 failed**(+270 신규)·ruff clean.
self-reviewed, no cross-model.
**잔여 귀속(result.md 8건)**: KIS 264봉 row-cap probe(재기동)·case②+MPL 부여 Grok 교차(점화 게이트)·눌림목
prior shadow 재보정·theme provider(데이터 게이트)·TRENDLINE 좌표(후속)·라벨 우선순위/tf 규칙(S4/S5 재검).
**다음**: ①**S4 진입·집행 직결**(candidate 파일경계 폐기→시나리오 큐 in-process·risk/execute 이주·KIS shim
청산·러너 단일화 — **order-path 최상검수+Grok 필수·최대 수술**) ②(평일) rate+264봉 probe.
─────────────────────────────────────────
**[2026-07-11 /loop #7 — ★S2 완료: 워치리스트 1급 큐레이션 SSOT (7da35dc — 통점 a·b·c 해소)]**
/loop 자율 계속. 조사 1기 → lead 판정 Q1~Q8 → coder 3기 순차(a/b 코어·규칙 → c seed+러너) → v3-quant
**FIX-FIRST 3건** → fix coder → 재검 green.
**산출(7da35dc)**: ①`trade/strategy/watchlist.py` 큐레이션 원장(등록=screener cohort∨maturation 태그∨score컷
[기본 off — **grade는 스캔시점 미가용 확정, D2 재정의**]·제거=block-risk 즉시[수동 포함]/stale 5일[자동만]/
retention 30일·R6=thesis 측정치 미소유 조인) ②`trade/shared/paths.py` D5 경로 SSOT 첫 조각 ③universe seed
역배선 — **측정 무결 설계**(측정 모집단 byte-identical lock·seed 별도 rank·WATCHLIST_SEED 태그·honest-skip)
④러너 활성(durable/on-demand 양쪽·on-demand 미기록 해소·판별자 결함[production dormant] coder 적발→교정).
**검수 적발 근본수정 3**: 테스트 실파일 오염(prune이 실레코드 삭제 가능)→tmp_path 격리+data/ gitignore ·
seed 무음절단→stale 오제거 연쇄→top_n 가산 슬롯 · 측정판독 seed 미제외→tag_verdict 기본 제외.
검증: **9460 passed/0 failed**·ruff clean·신규 테스트 45+. self-reviewed, no cross-model.
잔여 귀속(result.md): scout 게이트 감시 비대칭·score 스케일(→S3)·오명/리터럴(→S5/S7)·env 문서화(→S4)·
discord 수동 명령(→S6).
**다음**: ①**S3 전략 결정핵**(2단 라벨·스캔→진입 정합 매트릭스·PULLBACK_MOMENTUM_LEADER 신설·Signal 인터
페이스·시나리오 보장·regime canonical·theme 대장주 게이트 — 최대 스테이지) ②(평일) rate probe.
─────────────────────────────────────────
**[2026-07-11 /loop #6 — ★S1 완료: 커널·관측·좌표 재설계 (W1 이주 4c28179 + W2 업그레이드 ae5ee66)]**
/loop 자율 모드(owner: S1부터 자율 진행·Fable 지휘·opus/Grok 작업·실매매 금지 불변). 조사 3트랙(opus) →
lead 판정 P1~P14 → W1 coder 1기 → W2 coder 3기 병렬 → v3-quant 검수 **MERGE-OK(S0~S2 0)**.
**W1(4c28179)**: 91모듈 이주(engine/shared 5폴더→trade/shared·market_data+피드4+discovery+market_context→
trade/observe·level_map+생산자6→trade/levels)·import 재배선 408파일/1113건·구 파일 삭제(shim 0)·order-path
AST 로직差 0. **W2(ae5ee66)**: 클러스터 프리미티브 SSOT(레벨 이원화 해소·70k probe diverge 0)·LevelZone
{tf,role,zone_id}+vol_strength(멀티TF 1급·A3 스키마 — 소비자 0 inert)·분봉 리샘플(60m/240m 비용 0)·quality
gate corrupt/stale 병렬수집(단일결함 byte-identical)·DailyBar 통일·quant/_numeric 통합(200k probe 비트동일).
**판정 정정 2**: P9 철회(breadth↔kospi_regime은 직교 신호 — 진짜 중복은 kospi_regime vs market_regime trend
→S3 canonical)·theme 배선은 S3 눌림목 "테마 대장주" 게이트와 결합 설계로 귀속.
검증: 9413 중 9378 passed(실패 33 = 주말 KIS 네트워크 의존 — HEAD와 실패집합 IDENTICAL 2중 증명·신규 회귀 0)
·신규 테스트 +25·ruff clean. self-reviewed, no cross-model.
**잔여 귀속(result.md §위험 9건)**: regime canonical·theme(→S3)·tf 규칙·분라벨 probe(→S3)·DataQuality 필드
분리(→S4)·**validate_state PATH_IMPACT 구경로 = owner 승인 대기**(엔진 보호)·rate probe(평일 장중)·
pre-existing order_loop 3-fail 근본조사(별도 트랙).
**다음**: ①S2 워치리스트 1급 SSOT(등록/제거 기준·universe seed 역배선·영속·직독) ②(평일) rate probe ③S3
전략 결정핵(2단 라벨·정합 매트릭스·눌림목 신설).
─────────────────────────────────────────
**[2026-07-11 attended #5 — 좋아요 배치 후속: 미장 승계(§15)·aibrain 저장·unlike 100 집행(Grok 위임)]**
owner 후속 3지시 완료: ①**미장 아이디어 승계** → `us_flow/research.md` **§15 신설**(US 소스맵 9종[Finviz·FRED 등
— probe 게이트]·BostonRob **regime 사이징 오버레이**[vol 1년평균×세션/주간 VWAP 정렬→유닛 ±1·전략 자체 불변·
자기보고 효과라 shadow 실측 게이트·KR sleeve 이식 후보]·ZorveX 포트폴리오>전략[수렴 확인]·regime lookup 표·
Heston[옵션 진출 시]). ②**비주식 유용분 aibrain 저장** → `domains/ai/coding/README.md` 백과사전 2항목(위생
감사 축[tech-debt 9차원+vulture/pip-audit — 무라이선스=레시피만]·하네스 자동화 3종[instinct 학습·strategic-
compact·planner 노드 — IDEA-ONLY]) + LEDGER 승계 행 2 추가. ③**검토 완료 좋아요 100건 unlike** — invoke-grok
free 모드 위임(twitter unlike ×100·sleep 1)·Grok 보고 100/100·**독립 검증 = 현 likes 목록에 배치 잔존 0**.
LEDGER 관례 갱신(owner override: 검토·기록 완료 배치는 unlike 집행 — absorbed 기록 선행 조건).
**다음**: ①S1 커널·관측 재설계(A3 레벨 차용·rate probe·U8 재확인) ②S2 워치리스트 ③(병행) 봇 재기동.
─────────────────────────────────────────
**[2026-07-11 attended #4 — owner 트위터 좋아요 100건 vetting → 외부 차용 등록부 (flow_V2/02_external_ideas.md)]**
owner 지시("좋아요에 주식 깃허브·작업 스킬 모아둠, 검토·차용, aibrain 활용") → agent-reach(twitter-cli 본인계정)
좋아요 100건 수집 → opus researcher 3트랙 병렬 실검증(레포 직접 열람·아티클 전문 정독·설치 0) → lead 종합.
**채택 4(스테이지 귀속)**: ①**donsan_4 눌림목 3-tier**(고점-8~15%·3/5일선"첫투매"/-15~30%·15/20일선 다일분할/
-33·55% 통발[CRR 게이트 유지]) + **`PULLBACK_MOMENTUM_LEADER` 스캔 신설**(거래대금 급증+15% 장대양봉 급등일
되돌림 — **현 pullback.py=52주고 얕은눌림, 급등일-눌림 부재 확인**·별도 archetype 분리)→S3 ②ai-hedge-fund v2
`Signal` 인터페이스(conviction[-1,1]+thesis+abstain·date-as-of lookahead 계약화·61k★ 실코드 인용)→S3 ③BigBeluga
거래량 임계 피벗 게이트+종가돌파 S/R 역할반전(기존 VAP/level_map 중복 대조 선행)→S1 ④tech-debt 위생감사
레시피(9차원+vulture/pip-audit·무라이선스→아이디어만)→S7. **참고 5·기각 8**(Kronos·vnpy.alpha·RL regime 표·
DeerFlow·ECC / nose 미확인·크립토 3종·잡화 스킬팩·last30days 유료게이트). aibrain LEDGER §1 흡수 행 6 등재
(환류 완료). donsan 미확정값(거래대금 컷·손절%·첫투매 판정·intraday 신호)=S3 research prior+shadow 실측 귀속.
**다음**: ①S1 커널·관측 재설계(A3 레벨 차용 포함·rate probe·U8 재확인) ②S2 워치리스트 ③(병행) 봇 재기동.
─────────────────────────────────────────
**[2026-07-11 attended #3 — owner 이주철학 교정 + 후보 2단 라벨·스캔→진입 정합 매트릭스 등재]**
owner 2교정 반영(memory `feedback-redesign-upgrade-not-move-20260711`): ①**이주=재배치 아님** — 각 단계에서
신 구조 파일 신설+변형·보완·업그레이드(안전 불변식 구현체만 거동보존). migration_map은 유실방지 인벤토리로
역할 격하(MOVE=로직 승계+개선 재작성). MASTER §5 이주철학·flow_V2 README 규율6·migration_map 헤더 등재.
②**후보 표시 2단 라벨** — 종목명→스캔전략(1차·어떤 검색식이 뽑았나)→유력 진입전략(2차·지지선터치/추세선
(빗각)/돌파/리테스트 대기). 진입 계획(레벨 타임프레임 일봉/4h/1h·대기방식)은 **스캔→진입 정합 매트릭스**로
스캔 전략에 조건부(돌파 후보를 4h 지지선 대기로 보내는 일률 금지). MASTER §0 2행·§4-D3·trade/strategy
DESIGN.md D3(2단 라벨+매트릭스)·trade/levels DESIGN.md(멀티TF 1급·소비TF는 매트릭스 소관) 등재. S3 구현 계약.
**다음**: ①S1 커널·관측 재설계 이주(신 파일 재작성 기준·KIS_QUOTE_* rate probe·U8 재확인) ②S2 워치리스트
③(병행) 봇 재기동.
─────────────────────────────────────────
**[2026-07-11 attended #2 — 재설계 D1 승인 + S0 뼈대 확정 완료 (trade/ 트리·이주지도 353파일·러너/env 설계)]**
**D1 owner 승인**: "스캐너 프로세스에 계좌키 금지" 프로세스-분리 방화벽 폐지(shadow 모드·live 전환 단순화 우선).
실거래 안전 = trade 프로세스 내 4중 방어(ENABLE_TRADING+CONFIRM 이중게이트·kill_switch·risk 단일 초크포인트·발주
유일 지점)가 전담. **S0 완료(opus coder ×3 병렬 + Fable 판정)**: ①trade/ 트리 골격(폴더 10+DESIGN.md 11 — 입출력
계약·불변식) ②이주지도 `flow_V2/01_S0_skeleton/migration_map.md`(353파일 전수·누락 0·shim 5종 실열람 판별·MOVE 176/
MOVE-BI 26/REWRITE 33/RETIRE 12) ③러너/env 설계(단일 trade 프로세스 데몬 구성·env/trade.env 통합·**shadow→live=env
2줄 flip**·guard 폐기/승계/신설표). **lead 판정 전건 확정**(migration_map §2-b): 주문머신 8종→execute(U1)·thesis_store→
learn(U3·D2 역할분리)·시세 피드→observe+KIS read 1차요소→shared/kis(U7·MASTER §2-A 동기수정)·Q2=live 실계좌 제출
(feedback-two-trading-modes 승계). 코드 이동 0(문서만). result = `flow_V2/01_S0_skeleton/result.md`.
**다음**: ①**S1 커널·관측 이주**(trade/shared+observe+levels — byte-identical 우선·import 재배선·KIS_QUOTE_* rate
probe·U8 실파일 재확인) ②S2 워치리스트 SSOT ③(병행 가능) 봇 재기동+신 랭킹 장전 관측.
─────────────────────────────────────────
**[2026-07-11 attended — ★V3 재설계 캠페인 착수: flow_V2 마스터플랜 (trade/ 단일 파이프라인 + 운영표면 분리)]**
owner 재설계 결정(워치리스트 미기록·감시 합류·등록/제거 기준 부재·전략 억지 배선·대시보드 빈칸 → "크립토처럼
trade/ 내 스캔→트레이드 직결 + discord/telegram/dashboard 분리. 설계=Fable·구현=opus 서브"). 자료조사 3트랙
병렬(opus researcher: ①V3 현행 구조 ②통점 근본원인 ③CRYPTO_PROJECT 참조) → Fable 설계 종합 → **flow_V2/
신설(README.md 캠페인 규율 + 00_MASTER_PLAN.md 설계 SSOT)**. 코드 무접촉(문서만).
**확정 사실(조사)**: ①이원화는 껍데기 3곳만 잔존(env guard·진입점·shared/candidates 파일경계 — v3_trader/main.py
부재·로직은 engine/ 통합 완료) ②워치리스트는 341건 영속 실재하나 대시보드 미소싱·on-demand 미기록·universe
seed 역배선 부재·수동 등록/제거 0건 ③빈칸 상류=playbook 엔진별 하드코딩 태그가 랭킹과 어긋남(vote-only 다수)
④크립토=단일 프로세스+시나리오 큐 in-process+대시보드 JSON export 디커플(단 크립토 trade/ 트리는 골격만).
**설계 핵심(D1~D5)**: D1 단일 프로세스+방화벽 재정의(주문능력=trade 1곳 4중 방어·운영표면 무키 — **★owner
승인 게이트**) · D2 워치리스트 1급 큐레이션 SSOT(등록=질게이트+수동/제거=invalidation·stale·수동/universe
seed/직독) · D3 전략 결정핵 통일(부착 테이블·상위 후보 시나리오 보장) · D4 표면 export 디커플 · D5 data/ 4계층
crash-only. 로드맵 S0(뼈대·승인)~S7(청산·shadow 재가동), S2·S3(owner 통점)를 S4(order-path 수술) 앞 배치.
**다음**: ①owner D1 방화벽 재정의 승인 → S0 착수(trade/ 트리·이주 지도 전수 매핑) ②S0 완료 후 S1 커널·관측
이주 ③(병행 가능·기존) 봇 재기동+신 랭킹 장전 관측.
─────────────────────────────────────────
**[2026-07-10 attended — 랭킹 코어 prior-first 배선: 質·타이밍 결합 (알파-살 R1·대표님 지적 근본해소)]**
대표님 지적("family 또 빈칸·이론값 채워라") 근본조사 → **랭킹이 scout_score 단독이고 day/swing 質(이론 prior
산출)이 정렬 미배선·inert**임을 확인(measure-first 잔재·flow/04 plan "표본 2~3주 게이트"가 원흉·내가 반복 미룸).
자료조사 이중트랙(내부 배선지형·KR family 이론 prior 문헌) → 구현 → v3-quant 검수 → S2 수정.
**완료·미커밋**:
①**質·타이밍 결합 배선**(candidate_ranker._apply_profile_scores): context_score(정렬키)=質(day/swing
available-mean·research.md §3~4 이론 prior)·타이밍(scout) equal-weight 결합(각 횡단면 rank pct). **이제 이론
prior가 실제 랭킹 순위 변경**(종전 inert 해소). aggregate family_scores(8-family)는 owner D1대로 raw_factors
채널 우회(억지 안 채움·통로 결함). selection_policy scout_score_v0→quality_scout_v1(reject cohort 분리). 표본게이트 폐기.
②**S2 수정**(검수 발견·reversion_band 밴드밖 0→None absent): available-mean이 직교전략(reversion↔momentum)을
평균해 **돌파 리더를 "reversion 셋업 아니라서" 34점 강등**하던 것(대표님 철학 위반) 근본해소 — 밴드밖=absent라
momentum/trend family만으로 質. falling knife 위험은 REVERSAL_CONFIRMED·risk family가 별도 커버.
③drift-guard 재작성(s3b4/b5/b7이 "質이 정렬 결정"[UPTREND>DOWNTREND] 실검증·tautological assert 제거).
**검수 v3-quant PASS**(계약 6항: 결합식 curve-fit0·이중계상0·fail-soft·reject 재키잉·prior 근거·drift-guard 정직)·
S2/S3-1 반영. 검증 9386 passed·ruff clean. self-reviewed, no cross-model(scanner-side·Grok 라이브 점화 시 예약).
**잔여위험(flow/04 plan 등재)**: ①sleeve 완전 독립 랭킹(day/swing 안 섞음·검수 권고②·별도 트랙) ②rank-IC 정책-era
해석(S3-4) ③shadow momentum vs reversion net-R 실측(S2 편향 정직화) ④orb_vol↔RVOL mild 이중가중(S3-3) ⑤봇 재기동.
**다음**: ①봇 재기동+장전 관측(신 랭킹·質 반영 후보 순위) ②sleeve 독립 랭킹 검토(owner) ③검색식 cohort forward
edge(SEPA/MEGA/변종·프리마켓-데일리) ④B-1 슬라이스2·②-s2 컷오버.
─────────────────────────────────────────
**[2026-07-10 attended — MEGA_MULTIDAY 완화 변종 2 (측정축) + flow-upgrades 브랜치 처리]**
검색식 변종 2개 추가(브랜치 screener_design.md:52 명세·measure-first "엄격 vs 완화" forward edge 비교). MEGA_MULTIDAY 무변경.
①**SCREENER_MEGA_MULTIDAY_NEAR**(상방게이트 완화 — LIMIT_UP_NEAR 허용·near-limit 러너 포착) ②**SCREENER_MEGA_MULTIDAY_
TEMPLATE_NEAR**(추세게이트 완화 — TREND_TEMPLATE_NEAR 허용). 공통 4게이트 `_mega_shared_gates` 헬퍼 추출(matches_mega_
multiday 거동보존·AND 결합법칙 byte-equivalent). 둘 다 import 상수·MEGA ⊂ 각 변종(포함관계)·변종끼리 직교. SCREENER_TAGS
3→5·PER_STOCK 70→72·테스트 변종 5. **v3-quant PASS S0~2 0**(계약 6항: 리팩터 거동보존·완화 직교·명세 일치·포함관계·
trade-inert·사문아님[limit 버킷 상호배타라 실재 후보군 추가 포착]). 검증 9386 passed·ruff clean. self-reviewed, no cross-model.
**③flow-upgrades 브랜치 최종 스캔**: 완성 검색식 3종(SWING_QUALITY·MEGA_MULTIDAY·SEPA/trend_template) **전부 main 이식 완료**.
미완성 3종(LIMIT_UP_IMMINENT·DAY_SCALP·THEME_LEADER)=브랜치서도 under-constrained/intraday-gated/blocked → 별도 설계 트랙.
**처리 완료**(owner 승인 "설계문서 이식 후 삭제"): `screener_design.md`→`flow/01_discovery/screener_design.md` verbatim 이식
(아카이브 헤더+경로 stale 경고 — 브랜치 pipeline/screener_runner.py 서술은 main engine/ranking과 불일치 명시)·**feat/flow-upgrades
브랜치 삭제**. 브랜치 72→4(preserve×2·wip-botched만 잔존·재구현 참조 종료).
**잔여위험**: S3(세 cohort 포함관계 → 엄격 매칭 후보 3태그 동시부착 → forward edge 해석 시 완화 순효과는 disjoint 분해
필요·family 승격 시 이중계상 위험. 현재 family={}라 무해 → shadow 관측/승격 트랙 귀속).
**다음**: ①shadow 관측(SEPA_STAGE2·MEGA_MULTIDAY·변종 cohort forward edge·프리마켓-데일리 모집단·disjoint 분해)
②검색식 레이어 미완성 3종(LIMIT_UP_IMMINENT·DAY_SCALP=intraday gated·THEME_LEADER=theme_cluster 배선 선결) 별도 트랙
③(기존) B-1 슬라이스2·②-s2 컷오버·heat cap.
─────────────────────────────────────────
**[2026-07-10 attended — candidate_loader C6 expiry hermeticity 버그 근본수정 (슬라이스3 잔여① 해소)]**
슬라이스3 세션서 발견한 date-bug(KST 자정 이후 candidate_loader 12 테스트 EXPIRED 실패) 근본조사·수정.
**근본원인(원칙 I·backward trace)**: loader 만료검사 **hermeticity 비대칭** — `load_report`는 `today` 주입받아
C5(trading_date)를 결정론화하나, C6 만료검사 `is_expired(cf.expires_at)`는 clock 미주입→wall-clock. `is_expired`는
이미 now 주입 지원(order_loop:5249·observe_loop:1720이 loop clock 주입)인데 **loader만 누락**. fixture는
`candidate_expires_at("2026-05-29", 999h)=07-09T15:00Z` 절대시각을 미래로 가정한 time-bomb(wall-clock이 그 시각 지나며 발화).
**수정(옵션1 근본·거동보존)**: `load_report`/`_classify`에 `now` 파라미터 추가(default None=wall-clock)→is_expired 전달.
프로덕션 호출부(main.py:105·observe_loop:1834) now 미전달→**byte-identical**. 테스트 21곳 결정론 `now=_NOW` 주입 +
now=None wall-clock 경로 커버 1(2000-01-01 영원과거).
**검수 v3-safety MERGE-OK**: 불변식 5/5(프로덕션 byte-identical·fail-safe 보존·order-path 완화0방향·근본원인 정확·
테스트 정합)·**S0~S2 0**. S3(now=None 경로 loader테스트 공백)→커버 테스트 추가로 해소. Grok 미소환(거동보존 저위험
권고). self-reviewed, no cross-model.
검증: candidate_loader **12fail→25pass** · 전체 **9381 passed** · ruff clean.
**다음**: ①shadow 관측=SEPA_STAGE2·MEGA_MULTIDAY cohort forward edge(프리마켓-데일리 eligible 모집단) ②검색식 변종
(MEGA_MULTIDAY_NEAR·TEMPLATE_NEAR — 브랜치 미구현·owner 판단) ③flow-upgrades 브랜치 잔여 처리 ④(기존) B-1 슬라이스2·
②-s2 컷오버·heat cap.

## STATUS 커서 이관 (2026-07-12 — cursor-cap, verbatim)

현재: **[2026-07-12 /loop #18 — 알파 C3 구현: Allocator 배분층 배선 (승인 루프 3/4·AB-0008 닫힘)]**
/loop 순차 계속. **C3 ✅구현**: allocator_cap_for_entry 어댑터(allocate_portfolio 수식 SSOT 소비·
drawdown 부호 변환 -pct/100 단일 차단 지점·ADV v1 제외[정직 소스 부재]) → 4지점 배선 = live 단일진입
(size_long 직후 qty 축소·**경계 1주 margin**[cap==잔여 일치 시 heat backstop >= 가 축소 진입을 차단하는
결함 근본 수정])·live 사다리 budget·shadow 단일(_resolve_stop_qty)·shadow 사다리 2지점. budget = heat
6% 단일 소스(이중화 0)·Allocator=배분(resize)·heat=차단 backstop 층 분리. open_risk = R2-b grow 집계
재사용·shadow 는 _open_risk_committed_krw 추출(gate 와 공유). 기존 heat 차단 4테스트 = "축소 진입+총합
≤예산 불변식" 계약 갱신(owner 비대칭 공격 정합 — 감사 렌즈6 = 완화 아님 판정). **검수**: safety-auditor
**FIX-FIRST→즉시 해소**(S2: live base=사이징 예산(risk_amount_krw)→실현 risk(psr x qty) 1줄 수정 —
notional-cap binding 포지션에서 live 만 과축소되는 shadow 파리티 위반 적발·파리티 pin 테스트 추가).
verdict = `self-reviewed, no cross-model`(Grok = 점화 체크리스트 예약·C1b/C2 와 일괄). 잔여 귀속 =
plan.md(S3 사다리 경계 replay probe·pyramid add=backstop 전담·ADV producer 후속). 검증: **10024
passed/2 skipped·ruff clean**(예상 실패 2 = validate_state MANIFEST 대기·무관). **다음**: C4 3rd
tranche(placement 2-leg→3-leg 설계) → 이후 owner manifest --generate 시 validate_state 커밋 마무리.
─────────────────────────────────────────
현재: **[2026-07-12 /loop #17 — 알파 C1b 구현: conviction intent 게이트 (승인 4건 순차 루프 1/4·2/4)]**
owner /loop 지시(승인 4건 순차·바로바로). **C1b ✅구현+커밋(1f7f7a9)**: 순수 함수 demote_immediate_for_
conviction(강등-only 기계증명: A=무변경·B/C=IMMEDIATE→QUEUE[limit=trigger_ref]·앵커무효=WATCH) →
order_loop/observe 단일 소스 소비(conviction 계산 watcher 직후 상향 = 제출경로 byte-identical) → 강등
B/C 돌파는 기존 리테스트 사다리(완전 리스크게이트)로 자연 라우팅. C 0.5x = 기존 risk_mult_c 체인(축
신설 0). EntryEvalRow.intent_demoted_by provenance + order eval row grade/score 스탬프(측정 parity 갭
동시 해소). **검수**: safety-auditor MERGE-OK(6렌즈·S0/S1 0·latent 2건 design_C1 lock)·verdict =
`self-reviewed, no cross-model`(Grok = 점화 체크리스트 예약·C2 와 일괄). 오프라인 검증 정직 기록:
replay 표본 n≈5 불가(원칙 G) → 분기표 41건+통합 probe 대체·분포/net-R = forward shadow(intent_demoted_
by 로 분리 계수). 검증: **커밋 HEAD 10016 passed/2 skipped/0 failed·ruff clean**.
**validate_state 경로 현행화(2/4) 코드 완료·게이트 대기**: PATH_IMPACT trade/4계층+data/state 교체·
evidence whitelist data/learning/verdict_reports·파생 impact probe 13/13 OK — 단 **MANIFEST 재생성 =
owner 직접 실행 경계(훅)**: `.venv/bin/python scripts/aibrain/manifest.py --generate` 1회 실행 후 커밋
가능(그 전까지 working tree 에 aibrain 테스트 2건 예상 실패 잔존). **다음**: C3 Allocator 배선(§7-8⑤
오프라인 검증 선행) → C4 3rd tranche(placement 2-leg → 3-leg 설계·substrate MAX_TRANCHES=3 지원 확인).
─────────────────────────────────────────
현재: **[2026-07-12 — owner 승인 4건 + 진행 마커 최신화(문서 sync·코드 무접촉)]**
owner가 승인 대기 4건 **전부 승인**(C1b intent 게이트=대안 후보[C등급 사이징 0.5×+IMMEDIATE만 금지·
지정가 진입 허용]·validate_state 경로 현행화·C3 Allocator·C4 3rd tranche) — 각 §7-8⑤ 오프라인 검증
선행 후 구현. 진행 마커 stale 최신화: ①**trade/README.md** 이주 지도 = status skeleton→migrated·경고
"이주 0건·전부 engine/"→"이주 완료 S1~S7·engine/·v3_trader/ 소멸(fs 확인)"·표 10행 ◻→✅ ②design_C1.md
§C1b owner 승인안 잠금 ③alpha plan.md C1b/C3/C4 게이트 승인 반영 ④STATUS 승인 대기→승인됨 이관.
코드·테스트 무접촉(문서 sync only). **다음**: 승인 4건 오프라인 검증 착수(C1b shadow replay 우선) 또는
평일 게이트(봇 재가동·장중 실관측).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #16 — 알파 C2: chandelier·target-TP1 live 파리티 (FIX-FIRST 즉시 수정 포함)]**
/loop 자율 계속. **산출**: live 진입 시 Position에 atr_at_entry(chandelier 앵커)·target_at_entry(target-
TP1)를 스탬프 — shadow가 실평가하는 트레일을 live가 안 하던 충실도 위반(net-R 예측 계통 이탈) 해소.
경로 = EntryDecision carrier 2필드(비직렬화) → decide/사다리 leg1 스탬프(shadow와 동일 소스: indicators.
get_atr + scenario_target·finite>0 이중가드) → factory 통과. **검수**: safety-auditor FIX-FIRST —
불변식은 S0/S1 0(raise-only = max+raise_only 구조 증명·발주게이트/kill/risk 무접촉·경로 정합)이나
**position_store 미영속 적발**(재시작 시 파리티 침묵 소실+docstring overclaim) → lead 즉시 수정(2필드
영속+구파일 None 하위호환+roundtrip 테스트+정직 docstring). Grok = "이 diff 한정 불필요·점화 직전 예약"
의견 채택. verdict = `self-reviewed, no cross-model`(+점화 게이트에 Grok 예약 등재).
검증: **9976 passed/2 skipped/0 failed·ruff clean**. 잔여 = crash-window 앵커(안전 방향 폴백)·
risk_cut_done 미영속(pre-existing) → plan.md 귀속.
**주말 가용 백로그 소진** — 이후 루프는 평일 게이트 대기 모드(봇 재가동·장중 실관측·B2/B3 집행 probe·
intent 분포 diff·prior shadow 보정) + C1b 설계 준비.
─────────────────────────────────────────
현재: **[2026-07-12 /loop #15 — 알파 B3(측정분): 종가배팅 Whiplash cohort + velocity 상한 정렬]**
/loop 자율 계속. **산출**: ①SCREENER_CLOSE_BET_WHIPLASH(10번째 cohort — 시가<전일저 ∧ 종가>중심선 ∧ 양봉
∧ turnover≥50억[env prior]·OHLC/전일저 결측=honest-skip·systrader79 단일출처 정직 표기·JFE overnight
문헌 근거) — v0=태그만(집행 0·family={}·trade-inert), 기존 per-tag forward 측정이 자동 커버 ②matrix seed
= IMMEDIATE·**RECLAIM**(갭다운 회복=리클레임 기하 — BREAKOUT 오분류 회피, coder 판단 lead 수용) ③이월
수정: compute_news_velocity `<= now` 상한(replay 미래 표제 계상 차단·라이브 불변) ④종가 단일가 세션 모델
(15:20-15:30) 실재 확인 — 집행 배선 기반 존재. 검증: **9962 passed/2 skipped/0 failed·ruff clean**.
verdict = `self-reviewed, no cross-model`(측정층·동일 세션 quant-review 패턴 반복 — lead 좁은 대조).
**다음**: ①C2 chandelier live atr_at_entry 스탬프(order-path 소검수) ②(평일) 봇 재가동+장중 실관측+B2/B3
집행 probe+intent 분포 diff ③C1b 설계 준비(owner 게이트).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #14 — 알파 C1a: 시나리오-우선 트리거 (라벨+좌표=집행 SSOT · Grok 교차 실소환)]**
/loop 자율 계속. **§3-J 최대 갭 해소**: entry_strategy(2차 라벨)가 표시 전용이던 것을 집행 구동축으로 승격
— watcher.evaluate에 시나리오-우선 해석(라벨→아키타입 매핑으로 기존 _breakout/_pullback 핸들러를
trigger_ref=scenario_entry로 구동·시나리오-less는 _PLAYBOOK_SPEC byte-보존 파리티). **검수 체인 완주**:
①safety-auditor 최상(MERGE-OK·S2 적발: RETEST_WAIT→breakout 오분류가 눌림 지정가 대기를 시장가로 뒤집음
→ **RETEST=pullback 정정**[리테스트=레벨 복귀 대기 지정가]) ②**Grok 교차 실소환**(MAJOR-1 적발: 라벨↔
playbook 기하 불일치 시 지지가 위 시장가 격상 → **정합 게이트**[라벨 아키타입≡playbook 아키타입일 때만
시나리오-우선] 근본수정·반증 과제 3건 전부 반증 실패=건전[stop≥entry 침묵진입 불가·사다리 불변식 fail-
closed]) ③S3: IMMEDIATE inert 주석 정정(DAY_SCALP로 도달 가능). verdict = **`self-reviewed + cross-model
(grok-4.5)`**. 검증: **9954 passed/2 skipped/0 failed·ruff clean**(+43 테스트·파리티 5종).
**잔여 귀속(design_C1)**: C1b(grade×과열 intent 게이트 — 정책급·오프라인 검증+owner)·C1c(RETEST 2-phase)·
3축(라벨/playbook/types) 상류 통일·intent 분포 shadow 관측(평일).
**다음**: ①(평일) 봇 재가동+장중 실관측(S7 잔여)+intent 분포 diff+B2 probe ②B3 종가배팅(krx_session
재확인) ③C1b 설계(owner 승인 게이트).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #13 — 알파 B1: 빗각 추세선(TRENDLINE) producer + TRENDLINE_WAIT 발급 (2단 라벨 진입축 공백 해소)]**
/loop 자율 계속. **산출**: ①trade/levels/trendline.py 신설 — detect_swings 재사용(피벗 SSOT)·동측 피벗쌍
O(P²)·유효선 = ≥3터치 ∧ 무관통 ∧ 방향정합(지지<현재가)·score=touches/mean_dist×recency·**as-of 투영**
(완료봉만 — look-ahead 테스트 증명)·TrendlineParams(tol 0.25×ATR·lookback 120봉 env prior) ②level_map
배선(스칼라→_collect 계약 준수·weight 1.5 prior·candidate_schema trendline_support/resistance)
③**TRENDLINE_WAIT 가산 refine** — base 라벨 SUPPORT_WAIT ∧ trendline이 현재가 아래 최강 지지일 때만
정밀화(BREAKOUT 등 flip 금지·trendline 미보유 후보 byte-무변경 실측) ④시나리오 자연 연결(지지-눌림
generic 경로가 레벨 풀에서 자연 소비 — 통합 테스트). **order-path 인접 lead 검증**: 사다리 leg 배치
(build_structures_below)가 신규 좌표를 소비하나 build_tranche_plan이 불변식(strict 내림·plan_stop<전
leg·1R cap)을 입력 무관 독립 강제함을 실코드 확인 — 침해 구조적 불가. verdict = `self-reviewed, no
cross-model`. 검증: **9930 passed/2 skipped/0 failed·ruff clean**(신규 15 테스트).
**다음**: ①C1 entry_strategy→집행 차별화 설계(lead — §3-J 최대 갭) ②(평일) 봇 재가동+장중 실관측+B2
probe+trendline/theme prior shadow 보정 ③B3 종가배팅(krx_session 재확인 후).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #12 — 알파 구체화 A1~A3: THEME_LEADER 배선 + 검색식 2종 (조사 2트랙→구현→검수)]**
/loop 자율 계속(캠페인 후속 = owner 알파 루프). **조사 2트랙**: 내부 researcher(전략 커버리지 지형 —
THEME=배선만 부재·TRENDLINE=producer 부재·AB-0009=이미 배선[stale]·entry_strategy 2차 라벨=집행 무연결
[§3-J 최대 갭]) + **Grok research 실소환**(SEPA/CANSLIM 수치·네이버테마·JFE overnight·ignition 실무컷·
추세선 실코드 3종 — 신뢰도 등급). **구현(A1~A3·coder 1기)**: ①THEME_LEADER — detect_theme_clusters
orchestration 배선(스캔당 1회·no-double-fetch)+리더 판정(turnover rank≤2∨RS_LEADER)+SCREENER_THEME_LEADER
+MPL 대장주 게이트 v1 확장(superset 증명) ②SCREENER_DAY_SCALP_VOLATILITY(rvol≥2·300억·atr3%·CLOSE_STRONG)
③SCREENER_LIMIT_UP_IMMINENT daily-proxy(머니서지∧종가강∧매물대∧상한근접∧시총≤2조) — 전부 측정축
cohort(family={}·trade-inert)·env prior 4종·theme 패밀리 CMH 등록. **검수**: quant-reviewer MERGE-OK
(S0~S2 0·측정무결/look-ahead/CMH 강제 프로그램 probe 증명) → S3 3건 즉시 수정(결측 turnover 알파벳
리더 차단·mcap honest-skip·docstring). verdict = `self-reviewed, no cross-model`(측정층. 단 외부 조사는
Grok 실소환). 검증: **9917 passed/2 skipped/0 failed·ruff clean**. 백로그 재동기화(AB-0009 절반흡수 →
C1 귀속). SSOT = flow_V2/BACKLOG.md(열린 백로그) + flow_V2 계층 README(엔진 사전).
**다음**: ①**B1 TRENDLINE producer**(빗각 좌표 신설 — 2단 라벨 마지막 공백·pytrendline/neurotrader prior)
②C1 entry_strategy→집행 차별화 설계(lead) ③(평일) 봇 재가동+장중 실관측+B2 probe.
─────────────────────────────────────────
현재: **[2026-07-12 /loop #11 — ★S7 완료 = flow_V2 캠페인 코드 완주 (v3_trader 소멸·D5 일원화·재기준선 9875)]**
/loop 자율 계속. S7 = 캠페인 최종 청산: ①**v3_trader/ 완전 소멸**(shim 8 삭제·프로덕션 4 직결·테스트
24 repath — 구 네임스페이스 실행성 참조 0) ②**2중 영속 루트 해소(D5 완결)**: 구 shared/ 14종 →
data/{state,ledger,learning,observe} 물리 이동(193파일 무결)·경로 SSOT=trade/shared/paths.py·
**legacy SHARED_* env=부팅 fail-loud**(4점 배선·alias 금지=조용한 이원화 차단) ③DiscordEnvGuard 폐기
(KIS 8스크립트=trade.env+TraderEnvGuard·로컬 6=무가드·파일별 KIS 사용 분류표 판정) ④scan CLI 러너
heartbeat 차단(cross-process 레이스 구조 마감·손상 스탬프=보수 차단) ⑤launchd scan plist 3종 폐기
(러너 _SCAN_SLOTS 흡수 실증) ⑥provenance="trade.infra.scan_runner" ⑦**스캔 quote 자격증명 수렴**
(build_quote_client가 KIS_QUOTE_* split 우선 — 러너 in-process 스캔이 trade.env에서 KIS 신호 omit하던
S4 이월 잠복 결함 재가동 전 제거) ⑧architecture.md/security.md 신 세계관 재작성.
**검수**: safety-auditor **MERGE-OK**(kill/arm/heartbeat/order-state 시맨틱 byte-동형·발주 게이트
diff 0·불변식 6/6) + closeout 3건 즉시 집행(protected_paths=data/ 복구·restart_bot scan env·PROFILE
checks). verdict = `self-reviewed, no cross-model`(로직 diff 0·Grok 예약 미해당).
검증: **9875 passed/2 skipped/0 failed·ruff clean·validate_state ✅·shared/ 소멸**.
**잔여 귀속(result.md 5건)**: 장중 실관측+KIS_QUOTE_* 실키(→평일 재가동 절차)·validate_state 경로
(→owner 승인 게이트)·설치 launchd(→owner 재가동)·문서 역사서술(보존 판정).
**다음**: ①**알파 구체화 루프**(owner 2026-07-11 — 캠페인 완주 후 스캔 전략·세부 진입 전략 추가:
S3 이월[264봉 probe·MPL prior shadow 재보정·theme provider·TRENDLINE]·신규 스캔/진입 전략 조사·설계)
②(평일) 봇 재가동 + 장중 실관측(S7 잔여 1) + rate/264봉/TR_ID probe.
─────────────────────────────────────────

## STATUS 커서 아카이브 — loop 세션6 + attended 2026-07-14 (커서 20k 상한 트림·2026-07-15 이관)

현재: **[2026-07-14 (loop·opus 세션6) — ★검증된 21결정 커버리지 맵(owner task#1 완료) + S0 replay 드라이버 완성 (owner "루프로 국장 파이프라인 전과정 동적화·정교·고수익 알파·간격 최소·그록 활용")]**
**자율 루프 iteration1.** ①**owner task#1 = 21결정 커버리지 맵 verified**(3 병렬 researcher·각 결정 file:line 실측): **국장 = 0/19 DYNAMIC**
— 배선된 관리결정 전부 정적 임계, 나머지 미구현. **관통 발견(3 researcher 수렴·CONFIRMED)**: conviction 엔진 `exit_forecast.py:205
compute_exit_forecast` = 완성·safety-audit 됐으나 **dead code**(trade/ 호출 0). 입력축(rvol/rsi/vwap/day_h/l/regime)은
live(`order_loop.py:1519`)·shadow(`shadow_lifecycle.py:2569`) **양 caller 가 이미 ManageContext 주입**하나 `manage()`(position_manager.py:88-296)가
last_price/data_ok/bars_held 만 읽고 축 무시 → **엔진 진입점 1줄만 없어 dark**. owner 2갭 코드확정: **#11 불타기 conviction 게이트無**
(순수 `price>high_water ∧ mfe≥1R ∧ count<3`)·**#12t FILL leg 메타 저널 소실**(TradeFill 스키마 leg 필드 부재→`closed_trade_builder.py:89
from_dict` 가 ad-hoc payload 폐기). 맵+슬라이스재정렬 = `flow_V2/manage/plan.md §11-7/§11-8`. ②**S0 replay 드라이버 완성**
(`trade/learn/measurement/manage_resim_replay.py`·10 TDD·SSOT 재사용 이원화0·extract_stop_map+assemble(honest-skip)+run+ablation+CLI).
end-to-end 스모크 무크래시. **S1 실측 = 2게이트 차단**: (a)KRX auth=attended 전용(자율루프 credentials 미로드) (b)scenario_stop×forward
성숙(06-10=0/10 필드 前·06-30~=대부분 有지만 forward_days=20 미경과) → attended 재가동+forward_days=10 로 해소. 커밋 `6254304`.
**iteration2 = M1 #12t traceability 복구 완료**(`5bc2a66`·TradeFill 1급 필드 tranche_id/is_pyramid/pyramid_count·구 ad-hoc 폴백·
생산자 emit 전환·회귀테스트로 결함 재현→해소·전체 pytest exit0). **iteration3 = 파이프라인 알파 로드맵**(researcher audit·plan §11-9):
manage 밖 top5 — **unblocked 2건**: **P1 sector_rs→1급 랭킹 prior 승격**(🟢PRIOR-FIRST·O'Neil 선도주·momentum family_scores={} 희석
해소·U3c 선례)·**P2 섹터/클러스터 집중 측정 stamp**(🟢PURE-INFRA·거동0·P5 EV데이터 생산) · attended 3건(P3 chase_cap·P4 regime랭킹·
P5 집중cap=order/사이징 거동변경→KR replay). 코어 manage 동적화(M2 S1측정→M3 S2변형→M4 배선)=KRX auth attended 게이트(오프라인
캐시 부재 실측). **iteration4 = #12 실발화 검증 완료**(`6e536fa`·`cohort_report.summarize_leg_firing` = M1 leg 메타 소비자·원칙 D·build_cohort_report
"leg_firing" 배선·신규파일0). ★**실데이터 검증**: KR shadow 원장(data/ledger/counterfactual·12 trades·7 closed·22 fills) →
**불타기 0·2차진입 0 실발화**(레버 배선됐으나 12-trade 샘플에 승자추세·풀백 조건 부재라 미발화·버그 아님·§G honest). = owner #12
(태깅 M1 + 실발화 계수) 완결. **P1/P2 ground-truth 재판정(원칙 A)**: researcher "unblocked" 라벨 반증 — P1(sector_rs 랭킹 reweight)=
owner D1 anti-curve-fit 충돌 + owner 의도는 sector_rs→**불타기 conviction**(강섹터×승자·#11·KRX-gated)이지 랭킹가중 아님 / P2=KR 후보에
sector 필드 부재(candidate 실측 0)→KR sector plumbing 선결(KRX-gated). **결론: 코어 KR 동적화 전부 KRX auth attended 게이트로 수렴.**
**다음(gated)**: (owner) attended 에서 S1 baseline 측정 열어주면 M2→M3→M4(#11 불타기 conviction 배선·Grok 점화직전) 즉시 진행 —
`manage_resim_replay --dates ... --forward-days 5 --attribution`.
**iteration5 = 정적 manage 거동 특성화 완료**(`89b85dd`·`tests/unit/test_manage_resim_archetypes.py` 6테스트·plan §11-10). ★structural
발견: 강한 상승추세서 **불타기 전혀 미발화** — TP1(1.0R)·pyramid_arm_r(1.0R) 동일 임계라 TP1 이 브랜치 우선순위로 선점. ablation:
TP off 시 불타기 3발화·net-R +1.90→+3.71R = **iter4 shadow 0-발화의 샘플부족 위 structural 원인**(§11-3 발견1 실증·S2 crux 승격).
4/5 sane(arm=-1R→BE·gap 정직·time_stop·v-recovery 생존). caveat: 단일 favorable 추세선·"TP 제거" 결론금지·순효과=S2 replay(KRX).
**★iter6 = S1 실측 돌파 + DART taxonomy 확장.** ①**S1 UNBLOCKED(KRX creds 불요)**: replay OHLCV=pykrx naver 익명 동작 —
내 "KRX 게이트" 오귀속 정정. owner S1 실패는 forward_days=10 과길어 forward-incomplete 였던 것뿐. **S1 1차 실측(116 camp·
07-01~07-07·5봉): mean_net_R=-0.40·win17.2%·74 open_marked. ablation: TP 사다리가 이 choppy cohort서 HELP(Δ-0.04)=iter5
synthetic(TP=drag)과 정반대 → §11-2 regime 의존성·measure-first 정당화**. caveat: 표본소·호라이즌단·단일 약세주간=미확정
(표본확대+호라이즌 성숙이 M3 선결). ②**키 검증**: openDART `a779…`=✅유효(status 000·2596공시). KRX OpenAPI `E3C5…`=401
(포털 API 구독 필요·급하지않음). 보안 훅이 env 쓰기 차단 → owner 가 `env/discord.env` 에 `DART_API_KEY=a779…` 추가 필요·
**두 키 채팅노출→재발급 권고**. ③**owner 신지시(대형)**: DART 공시+미장섹터→국장 scan/entry/manage 전과정 정교화·"모든 경우의
수". researcher 2기 감사 완료→plan §12 로드맵(D1~D4·S-cross·M-conv). **D1 완료(`2974fe9`)**: DART taxonomy +4(CB/BW·불성실공시·
조회공시·소송·실 report_nm probe 검증) + malaise 편입(dilutive_bond·unfaithful=warn 즉시청산·§3-K). 전체 pytest exit0.
**★owner 대형지시(2026-07-14)**: "모든 데이터(DART+KRX OpenAPI 전서비스+미장섹터)를 scan/entry/manage 각 flow에 제대로·풍부하게
설계+구현." **KRX OpenAPI 전서비스 구독 실작동**(E3C5키·지수/주식/파생/수급/채권/ESG·2010~). **3 flow-design researcher 종합→마스터
설계 §14**(배치원리: manage A소프트청산4축동결/B비대칭레버·scan D1·entry soft-gate). **수렴 우선순위 I1~I6**.
**I1 완료(`f441606`)**: DART 호재 배선 — `best_positive` 필드+negation 가드(해지/처분 latent 오탐 해결·실 report_nm 검증)+
호재 태그 3종(BUYBACK/CONTRACT/BONUS·family={} D1정합). 전체 pytest exit0·테스트+12.
**★I2 probe 정정(원칙A)**: KRX SECT_TP_NM 유가 0/945(코스닥만) → **K1 sector 소스=기존 pykrx krx_sector**(KRX OpenAPI 아님).
KRX OpenAPI 실가치=지수(regime·코스피 7475.94)·파생·수급.
**I3a 완료(`a7f20dd`)**: 강섹터×승자 conviction 축 — grade_entry 5번째 sector 축(LEADING=+1/LAGGING=−1·docstring 이 애초 "5축"인데
4축만 있던 설계 복원·신규producer 0·Asness-Moskowitz-Pedersen prior). 강섹터 grade↑→사이징↑(shadow 우선). §3-J SectorAlignment(inert)
실배선 시 이중계상→soft 강등 예정. pytest exit0·테스트+2.
**I5 완료(`4f4bdb6`)**: 확신도×과열도 — context_multipliers overheat_mult(RSI>70 사이징 축소·floor 0.6·선형)+get_rsi 진입 배선
(사이징+soft_code 관측·주석275 stale 정정). 자료조사 발견: risk_score→사이징 폐기됨(entry_decider:147)→과열은 context_multipliers 신규
배수로. extension(위치)vs 과열(모멘텀) §3-J 분리. env 3(RSI_OVERHEAT_*·OVERHEAT_MULT_FLOOR). 전체 pytest exit0·테스트+3.
**세션 구현분: I1(DART 호재)·I3a(강섹터×승자)·I5(확신도×과열도) — entry/scan flow 3슬라이스.**
**I2 완료(`ab7e043`)**: KRX OpenAPI client greenfield(`krx_openapi_client.py`·순수 parse+fetch 주입·지수/일별매매·헤더 AUTH_KEY·
env KRX_OPENAPI_KEY[owner]). 실 smoke: 지수 51 bars(코스피 close OK)·종목 945→DailyBar 945/945·시총 전부. 파생/ESG=via-negativa.
**세션 구현: I1(DART호재)·I3a(강섹터×승자)·I5(확신도×과열도)·I2(KRX client) — 4슬라이스.**
**★I4 source 재판정(원칙A probe·§14)**: pykrx get_index_ohlcv=KRX MDC login(KRX_ID/PW) 필요·미설정 실패 / KRX OpenAPI idx=**단일일**
(range param 0행)→264봉 warmup=264콜 / KIS ~100봉. → **I4 설계**: KRX OpenAPI client(I2)로 264거래일 백필+**디스크캐시(time-series)+증분**
(첫 264콜 1회·이후 1콜/일)→compute_kospi_regime→기존 소비(context_multipliers regime_mult·exit_forecast 레짐축). = substantial backfill build(fresh 컨텍스트).
**I4a core 완료(`c2fa692`)**: KOSPI 지수 history 백필+regime core(krx_index_history.py·index_bar_to_ohlc/pick_index_close/refresh_cache
[증분·비거래일 마커]/cache_to_bars/regime_state_from_cache·classify_kospi_state 단일소스). TDD 7·**264봉 uptrend regime 활성 실증**·
실 smoke 라이브 코스피 9봉 OHLC. **세션 구현 5슬라이스: I1·I3a·I5·I2·I4a.**
**I4b-1 완료(`c4f0855`)**: regime index 캐시 영속(load/save_cache·버전 envelope·None 마커 보존)+live fetch_one 빌더(get_json→KRX
OpenAPI 지수·fail-soft). TDD +4(누적 I4a+I4b-1=11). **세션 구현 5.5슬라이스: I1·I3a·I5·I2·I4a·I4b-1.** STATUS 오래된 07-13 블록 trim(25.5k→15k).
**I4b-2a 완료(`7a3165f`)**: KospiRegimeFeed bar-source seam(client XOR bar_source·정확히 하나·_fetch_bars 추출·KIS 경로 byte-identical
18기존테스트 통과·신규 3 seam/XOR/fail-soft). 판정=feed 리팩터(source 주입) 채택(신규 feed 아님·최소변경). **세션 구현 6.5슬라이스:
I1·I3a·I5·I2·I4a·I4b-1·I4b-2a.**
**I4b-2b 완료(`f651334`)**: regime bar_source 어댑터(build_regime_bar_source·load_cache→refresh→save→bars·콜드 warmup/웜 증분·
fail-soft). **★I4 코드 완결**: 전 reusable 조각 빌드+테스트(I4a backfill+regime·I4b-1 cache+live builder·I4b-2a feed seam·I4b-2b
adapter·12 TDD). **세션 구현 7슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b.**
**★I4b-2c(런타임 배선) = GATED**: ①owner env `KRX_OPENAPI_KEY` 추가 필요(훅차단·미설정 시 fail-soft regime None=기존거동) ②order-path
인접·사이징 behavior change → safety-auditor 검수 필수 ③out-of-band warmup(264콜 tick 블록 회피 설계). = 3게이트라 attended/owner 소관.
**★owner 두 키 env 설정 완료(2026-07-14·discord/trade env)** → DART 자동 라이브(build_disclosure_provider·다음 스캔부터 호재/malaise
데이터 흐름)·KRX regime 데이터 게이트 해제. **I4b-2c provider 완료(`c85ba39`)**: `build_krx_regime_bar_source`(env KRX_OPENAPI_KEY·
httpx AUTH_KEY·fail-soft). **세션 구현 8슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b·I4b-2c-provider.** S1 표본-cap 확인(116·시간게이트).
**I4b-2c de-risk 완료(`5a70b68`)**: refresh_cache/bar_source max_fetch 상한 — 런타임 tick-블록 방지(콜드캐시=오늘봉 몇개만·regime
None=inert 유지)·bulk warmup 은 out-of-band. **위험 유계화 완료**(fail-soft KIS 폴백·bounded·콜드=기존거동)라 최종 wiring 저위험.
**I4b-2c 운영도구 완료(`23ebee5`)**: paths.index_history_cache_path 리졸버 + scripts/warmup_regime_index.py(out-of-band bulk warmup).
**세션 구현 10슬라이스: I1·I3a·I5·I2·I4a·I4b-1·I4b-2a·I4b-2b·I4b-2c-provider·derisk·운영도구.** cache_path·warmup·provider·seam·adapter 전부 완성.
**★I4 완결(`c128ceb`·shadow regime 활성)**: build_observe_runtime regime feed 주입 param + observe main 에서 build_krx_regime_feeds 배선
(KRX 264봉 백필→LABEL 활성·KIS ~100봉 inert 해소). **code-reviewer 적대검수**: #4 라이브 order-path 누출 CLEAN·fail-soft CLEAN·look-ahead
CLEAN. **★S2 CONFIRMED 수정**: build_regime_bar_source 가 오늘(td) 캐시하던 오염(None=2주내 stale-inert/partial=settled 오인 MA왜곡)을
"완료봉(<td)만 백필"로 원천차단(회귀테스트 2). 라이브 order_loop 무접촉(shadow-only·실발주 없음)·fail-soft(키/warmup 부재→KIS/inert).
**세션 구현 11슬라이스: I1·I3a·I5·I2·I4a~I4b-2c 완결.**
**★키 소스 오귀속 §3-K 클래스 정정 + 라이브 데이터 실검증(2026-07-14·owner 지적 "왜 discord env? trade관련")**: 근본원인=모든 tooling
(warmup·probe·docstring)이 KRX/DART 키를 discord 표면 env 에서 찾았으나, **런타임(observe/scan_runner)은 trade 러너 env**(restart_bot.sh:44
trade_runner=TRADE_ENV) 를 로드 → owner 가 두 키를 trade.env 에 올바로 넣었는데 tooling 만 엉뚱한 파일. 3 인스턴스 전수정: warmup(`5a2df2e`)·
DART docstring+probe(`8b09271`). **실검증**: ①regime warmup 실행 → KOSPI/KOSDAQ 각 **268 완료봉·regime LABEL 활성**(state=sideways·span
2025-06-09~2026-07-10·오늘 제외 S2 정상) → **regime shadow 실활성**(다음 러너 기동부터 소비) ②DART probe status 000·corpCode 3977·
list.json **66건 실공시**(자기주식처분·대량보유) = **DART 라이브 실작동 확인**. 두 데이터 원 모두 owner 키로 실가동 개통.
**★iteration7 = I6 keystone 측정 판정(배선 보류) + fetch 근본버그 수정(plan §11-11)**: owner "진행하자" → I6 게이트인 S1/S2 replay
EV 측정 실행. **fetch 근본버그 발견·수정**: `manage_resim_replay` 의 sequential 경로가 socket timeout 無 → pykrx 한 stall 종목이
전체 5h hang(실측 CPU 0.93s/5h). per-call ThreadPool timeout 주입으로 해소(build_signal_paths fail-soft continue skip·라이브 무접촉·
scratchpad only). **실측**(15 look-ahead-safe 파일·2026-06-03~07-09·H5/H10 × regime): **①synthetic 반증** — §11-10 "TP off→불타기
+1.81R"은 hand-built artifact, 실코호트선 **TP off 전 regime·전 horizon net-R 악화**(−0.015~−0.042R)·TP 사다리=유일 net-positive 레버.
**②불타기 죽은 레버** — baseline 발화~0·TP 꺼 해방해도 157중 4건(2.5%)·net-R 무기여 → I6(exit_forecast→불타기 conviction)=작동표면 無·
알파≈0. **③1차 병목=entry/stop, not manage** — 승률 10~21%·평균 −0.4R·레버 Δ가 bleed 에 압도([[feedback-manage-edge-is-winners-not-exit-20260713]]
실증). **★I6 판정=배선 보류**(synthetic 근거 배선했으면 시스템 악화·−0.062R measure-first 게이트 집행). 재개조건=narrower 구조stop 승자생성
(strategy 선결)→발화율 유의미화 후 재측정. caveat: 표본 day-clustered(약신호)·신뢰=버킷/horizon 일관성·절대R 근사. verdict=self-reviewed,no cross-model.
**★iteration8 = entry/stop 재설계 measure-first(owner "바로 진입해") + iter7 stop 오류 정정(plan §11-12)**: researcher 감사로
**iter7 이 틀린 stop 을 썼음 발견**(scenario_stop=−22~43%=사이징 미사용; 라이브는 RiskSizer ATR14×tier). production primitive 재사용해
재계측(신규로직0). **①iter7 결론 SURVIVE**: production atr_tier stop(H5 386·H10 230)에서도 −0.37R·TP off 악화·불타기 near-dead → 방향
옳았음(production stop 도 ~18-19% 넓음). **②stop-method ablation**: 타이트닝 REFUTED(atr_1.0×/1.5× 더 나쁨·whipsaw·median −1.0R)·
**구조 stop(swinglo10=최근10봉 저가−0.4ATR) 최선**(Δ+0.05R·owner 철학 검증·기제=논리적 배치)·**전부 여전히 음수**(stop=2차 레버).
**③1차 병목=entry 선택, not stop** — 어떤 stop 도 이 진입 흑자化 실패·UP regime 최악(체이싱). **★측정한계**: 하네스가 "전 후보 enter-at-open"
가정→실 shadow 의 activation/watch 선별진입을 우회→"universe 나쁨 vs naive entry 나쁨" 구분불가. entry 알파=watcher replay/실 shadow book
분석 필요(별도 harness). **다음(entry-selection 트랙)**: ①실 shadow book 실진입 분석(ground-truth) ②extension 필터(do_not_chase_above) 검증
③watcher/activation replay harness. stop 결론=swinglo10 채택후보(배선은 entry 트랙 후·measure-first).
**다음(잔여 gated/deferred)**: ①라이브 order_loop regime 패리티=calendar+ENABLE_TRADING+safety-auditor(gated) ②I3b sector 필드=deferred
③**I6=측정 배선보류(§11-11)** ④코어 manage M2-M4=S1 표본 시간-gated. **★재방향(iter8 확정)**: 최고 레버리지=stop 도 manage 도 아닌
**entry 선택 품질**(어느 후보·언제) — 측정엔 watcher/activation replay harness 선결. red line 불변·env 훅차단(owner). Grok=라이브 점화 직전.
**★iteration9 = 스캔 전략 강화로 전환(owner "스캔 전략 수립·prior-first·검증 12시간 그만")**: owner 지적 = 시스템 토대는 스캔전략인데
검증에 매달림. researcher 실측 매핑: **목표 5 스캔전략 중 4 배선됨**(RS선도주·거래량돌파·눌림목·강섹터 = 랭킹 소비), **갭 1 = DART 호재
공시촉매**(태그 생산만·랭킹 미소비). 미활용 데이터=DART호재·theme_cluster·news velocity(전부 cohort/게이트만). **★구현: DART 호재→swing
ranking 배선(prior-first·`candidate_ranker.py` event family)**: 자사주/공급계약/무상증자 태그→event family ordinal(present=100·absent 무벌점·
equal-weight available-mean·PEAD 문헌 prior→shadow 보정). 태그 inert 해소(owner "prior-first 미룸 그만"). code-reading 검증(look-ahead-safe·
double-count 0·contract 보존)+2 behavior test+전체 pytest exit0·ruff clean. verdict=self-reviewed,no cross-model.
**★iteration10 = 미활용 데이터 2종 추가 랭킹 배선(owner "방향 맞아 그렇게 해")**: 동일 prior-first 패턴으로 —
**①news velocity(NEWS_VELOCITY_SURGE)→event family**(disclosure 와 같은 촉매 축·종전 EVENT_CONTINUATION grant 만·랭킹 미소비 해소)
**②theme 대장주(THEME_LEADER_CANDIDATE)→momentum family**(강테마 선도주·종전 SCREENER cohort trade-inert 만·리더만 가점·available-mean).
`candidate_ranker.py` 3 ORD 맵+event 2factor/momentum 5factor. 4 behavior test·전체 pytest exit0·ruff clean·look-ahead(news age>=0 producer 가드)·
double-count 0(grant≠score·cohort≠score). verdict=self-reviewed,no cross-model. **다음**: ③호재×거래량 검색식=트레이드-inert 라 선택력 이미
event+RVOL 랭킹으로 달성(선택 목적 redundant) → 명명 스캔전략 surfacing 필요시만. 그다음 shadow 커토버로 event/theme/news prior 보정(백테 게이트 없이).
─────────────────────────────────────────
현재: **[2026-07-14 (attended·opus) — ★관리 완성기준=코인봇 21결정 + S0 하네스 코어 완성 + 미장 shadow 파탄 진단·데이터 wipe (owner "5개는 §3-K 예시·큰틀은 21결정"·"미장 개판·데이터 지우고 국장부터")]**
**긴 세션 다중 트랙. ①국장 관리 완성기준 확정**: owner가 코인봇 `CRYPTO_PROJECT/flow_V2/06_manage/POSITION_MGMT_REDESIGN.md §8`
**"관리 21결정 전수 동적화"**를 SSOT로 지정 — 내 5레버(불타기·조기익절·조기손절·2차진입·손절끌어올리기)는 그 §3-K 부분집합.
국장 1차 매핑(plan.md §11 확장): ~19결정 관련(#15청산가·#18펀딩비=현물 N/A)·**대부분 "배선 O·정적(conviction 미소비)"**·발견=#11
불타기 conviction게이트無·#12 2차진입 실발화 미추적(FILL에 leg_index/tranche/pyramid 메타 0=미장 holding_seconds와 동류
traceability 결함). 코인봇 방법론(slice별 replay +EV→2-lens→배선, slice1=결정3·4·9·17 +0.0864R)=내 S0 하네스와 동형.
**3차진입 정정**: STATUS 구 승인됨 "C4 미구현"은 stale — BACKLOG 진실=C4a 3-leg **구현완료(2026-07-12·28테스트)**. 단 실발화는
점화게이트 귀속(미검증). **②S0 manage-resim 하네스 코어 완성**(`trade/learn/measurement/manage_resim.py`·순수 resim·12 TDD·
실 manage+Position기하+D2비용 재사용·규약 adverse-first/gap=bar.open/bar당 불타기1회). 커밋 `792c8fd`. **③미장 대시보드 매매
패널 신설**(coder·`us_shadow_perf_reader.py`·경계준수·offline-honest·커밋 792c8fd) + 구 대시보드 2인스턴스(py3.9 stray) 정리·
3.11 단일 재기동(9101). **④미장 shadow 파탄 진단**: PLSM 1종목 10회 판박이 재진입(진입$7.67·−47%스탑·−1R ×10 = −$4837 적자
거의 전부). 근본=**us_trade가 국장 프로세스를 재구현(이원화)해 안전장치 누락** — us_shadow_book이 PositionManager.manage 미사용
(grep 0)·재진입 가드無·평단 동결(capture_price 재사용)·보유시간 null·스탑 −47%(KR §0 스탑병 동형). **owner 원칙=[[feedback-shared-trading-process-20260714]]**
(매매프로세스 시장무관 공유·데이터만 차이). **미장 러너 OFF·data/us/ 전부 wipe(휴지통)·통합fix=국장 마무리 후 backlog.**
**검증**: 전체 pytest 실패 0·ruff clean·경계 PASS·KR 무변경. verdict=`self-reviewed, no cross-model`.
**다음(국장 우선·fresh 세션)**: **국장 21결정 검증 커버리지 맵**(각 결정 file:line·정적/동적 판정 verified) → ❌/⚠️ gap을 conviction
엔진으로 동적화(S0 하네스 slice별 replay +EV 검증 선행·2-lens·§7-9②전면교체) → #11 conviction게이트·#12 leg 메타 태깅+실발화 검증 우선.
**운영 정리 필요**: 봇 ad-hoc detached 금지·전부 restart_bot.sh PID관리(off-스위치 `--stop`/`sweep`). 도는 봇=66999 KR러너·58353 discord·77659 대시보드.


## STATUS 커서 이관 (2026-07-19 cursor-cap·verbatim)

현재: **[2026-07-14 (loop·opus 세션7) — ★S-phase 스탑 뼈대 착수: S-U1 진입TF swing-low producer 완료 (owner 로드맵 "지금 당장 S1/S4/E2 → … → L+Grok")]**
**자율 루프 신 로드맵(owner PLAN.md §8)**: Phase S→E→M→A→P→L. SSOT=flow_V2/PLAN.md·FLOW_MAP.md. 상세=git 이력.
**★iter11-20·18 커밋·safety-audit 3회 No-S0·10531 passed. ⚠️owner 검수(2026-07-14): iter18 정지=성급·과대표현 정정.**
- **하드 배선(코드로 닫힘)**: S1 스탑TF(S-U1 `4775db5`·S-U2/U3 `6f19150`·단타×daily-scale intraday_swing_low 우선·F1 shadow structure_lo 가드·**범위=단타 일부·스윙/이벤트 일봉 유지**)·S4 관측(`1fb4404`[정정·구 1aa6f82=amend前 stale]·intake_summary·B1)·E2(`8f0f788`·do_not_chase→QUEUE·G8)·S5(`c1cc829`·SCREENER entry_strategy 언더레이 정합·G5·⚠️pullback 사이징 zone→ATR 전환 shadow 검증 잔여).
- **문서/부분**: S2(`e1d1a94`·matrix 필드 provenance-only=**의도적 미소비 재라벨**·G2/G3 기능해소 아님)·G1=**부분**(단타 경로만·표시↔실행 F2 잔여). A-scout(`16e152d`·prior-first·효과 미측정). **∴ "10갭 중 5해소"=과장. 실상 하드2(G5·G8)+부분1(G1)+문서2(G2·G3).**
- **★M-book 착수(`fede0b3`·정지 정정)**: 실 원장(n=7 closed) 산출 — mean_gross_R=**-0.041**·win 2/7·**TIME_STOP 5/7·TP히트 0·pyramid 0**·S04_breakout -0.47R → iter8 "진입/스탑 병목·승자 목표 미도달" **실데이터 확증**. exit_reason_distribution 재사용 배선.
**게이트 정직 재분류(owner 검수)**: **지금 가능(오프라인)**=M-book✅한·F2 하네스(resim→resolve_stop_source_level·ATR 일봉 재계산)·S3 producer 뼈대·ATR stamp·PLAN 갱신. **진짜 게이트**=역사 분봉 activation 완전재현(KIS 당일only)·Phase P 발화표면 통계(표본=시간)·라이브 점화(owner)·A-scout 임계 튜닝(측정前=과적합).
**★재개 실행(owner 검수 후·정지 성급 입증)**: **M-book**(`fede0b3`·실 원장 −0.041R·TIME_STOP 5/7 진단) + **F2+ATR stamp**(`60d34ec`·extract_stop_map 이 실행 stop[resolve_stop_source_level·intraday 우선] 재현·CandidateItem.atr_at_scan 영속·+6 TDD) 완료 = **"게이트라 못함" 2건을 코드로 반증**. 10534 passed.
**★owner 검수1(정지 성급·과대표현) 반증 — 5 offline-doable 실구현**: M-book(`fede0b3`)·F2+ATR stamp(`60d34ec`)·S3 producer(`b932b28`)·M-excursions(`56e3f22`·`003bcbd`·Position low_water→shadow MFE/MAE=M-book 3축 완결). safety-audit No-S0.
**★★owner 검수2(핵심 정정): measure-first 재발 금지.** 내가 "표본 후 배선"·"발화 표면 있을 때만"(=대표님 지시 아님·내 오귀속)로 관리/알파 동적화를 measure-first 게이트로 묶은 게 [[feedback-kill-measure-first]] 위반. **정답=이론/논문/상식 prior 로 지금 배선→shadow 돌리며 보정.** 표본은 검증용이지 배선용 아님. 확인: 내 전 변경은 shadow(observe_loop)에 이미 적용(라이브 점화=실자본만 별개). pykrx 일봉만이나 역사재현(M-harness) 자체가 measure-first 목발=불요.
**★관리 동적화 착수(prior-first) — #1 불타기 conviction 게이트(`3ce3ca9`)**: 완성된 conviction 엔진(exit_forecast·dead code)을 승자 레버로 배선 — 신고가·MFE 후 다축 conviction(ADD lean)일 때만 추가(EXIT lean=2571 prior 존중 미사용). env PYRAMID_CONVICTION_GATED 기본 ON·shadow 보정. safety-auditor No-S0/S1 demote-only·불변식 assertion 추가. 24 테스트 마이그레이션·10548 passed.
**다음(계속·prior-first)**: 관리 21결정 나머지 동적화를 prior 로 배선(동적 트레일 conviction·2차진입 계획 물타기·동적 TP 등)·add_thr env 노출. red line(raise-only/1R/anti-martingale) 제약 유지. 봇 평일 가동 시 shadow 가 발화 데이터 산출→보정. verdict=self-reviewed, no cross-model.


## STATUS 커서 이관 (2026-07-19 2차 cursor-cap·verbatim)

현재: **[2026-07-17 (loop·fable 캠페인) — ★UPGRADE_CAMPAIGN: 완성 캠페인 iter-39 — findings 15중 14 해소·전 스위트 green]**
**SSOT = flow_V2/UPGRADE_CAMPAIGN.md** (10분 크론·fable=지휘만·opus/sonnet 구현·grok+codex 교차[owner 재승인 캠페인 한정]).
**해소(커밋)**: S-1 발화 사건확증 재배선(84bd227·3채널)·S-2 leg2 ValidityGate(41492f2·3채널)·S-3 TP situation 분기(ab74a49)·A-1 enter2 단일 resolver(608bb1a)·A-4 종가 하방 무효화(d56f1c1)·A-5 min-floor style 완결(2319a6b+3140eb0)·A-6 접근성격 라우팅(dc60621)·B-1~B-5 전부·W5-I1 baseline 14건 수복(8f68fec·"KIS 404 플래키"=오진 정정)·W5-I2 scan_runner 분리(396596c)·W5-L1/L1b situation·regime 귀속(d587f42·a9583c6)·W6-S1~S3 대시보드 판독 정직화+도면(8bc821c·0852332).
**진행 중**: W1-C6(A-3 분봉 사건 어휘·auditor 검수 예정)·W6-S4(퍼널 패널). **잔여**: W5-L2(deny 원장)·W5-E1(rename)·W6-S5·종합 검증(G-E).
**owner 확인 대기(§7)**: P-1 EOD 승자 EXIT_OR_REDUCE·P-2 arm_r 0.35 사후 확인·P-3 M-harness 처분·P-4 at-touch 게이트(정보)·P-5 계획 사다리 leg2-우위 분배.
**검증**: 매 슬라이스 전체 pytest green(현재 11306 passed/0 failed)·ruff clean·원자 커밋. verdict = 슬라이스별 표기(order-path 2건 = cross-model grok-4.5/codex).
─────────────────────────────────────────
현재: **[2026-07-15 — ★C1c RETEST = 매매 루프 기본 ON (env true 강요 폐기)]**
**owner 정정**: flag default OFF·"env에 true 넣어야 동작" 금지 — EntryBand 동형으로 **시스템 기본 경로**.
**구현**: observe+order `advance` → `advance_retest` default **True** · `RETEST_LATCH_ENABLED` default True(opt-out only) · order_loop 파리티 배선 · wait_ctx 항상 주입(day_low). 발주 권위는 기존 fire_gate 불변(큐 상태만 전진).
**검증**: C1c TDD default-ON · ruff. verdict=self-reviewed, no cross-model.
**다음**: 평일 가동 표본(C1c-2) · 봇 켜면 래치 바로 동작(env 조작 불요).
─────────────────────────────────────────
현재: **[2026-07-15 (loop·opus 세션8) — ★자율루프 재진입 · S1 F2②·M-harness·C1c foundation(1a/1b-i)]**
(상세 git 이력 · 아래 세션7 블록 참고)


## STATUS 커서 이관 (2026-07-19 3차 cursor-cap·verbatim)

현재: **[2026-07-17 오후 — ★W7 운영 정상화 + 2-lane/re-intake 완주 (owner 주도·커밋 6종·tree clean)]**
**배경**: 캠페인 완주 직후 운영 조사에서 발견 — 시나리오 생성이 스캔 슬롯에만 묶임(re-intake 부재)·무효화→워치 강등 미배선·KIS 모의서버 종일 장애(09:04~ 서버측).
**해소(커밋)**: W7-1a re-intake(부팅+5분 주기·origin lane 축·`9f72d48`)·W7-2 무효화→워치 강등(`6658b55`)·W7-3 대시보드 2-lane(`c6c3d98`)·W7-1b 장중 stop 재산출 rescue+지표피드 prod 허용+rewrite_preentry 기하 버그픽스(`0b88666`). code-reviewer 4회 MERGE-OK·전체 pytest green·발주/risk/kill 무접촉.
**운영 전환(owner)**: 주 키 = **실전 조회 전용**(ENABLE_TRADING=false·주문 4중 방어 잠김) — 모의서버 의존 제거. 봇 실가동 검증(관찰 패스 0실패·re-intake 41/9·prod 잔고 정상).
**다음**: 월요일 장 = rescue/re-intake/워치 강등 첫 실데이터 관측 → prior 보정 · W7 polish 슬라이스(MINOR 10·로그 프루닝 S2) · 신규 실전 앱키로 주/시세 키 분리(owner) · UPGRADE_CAMPAIGN §7 P-1~P-5 owner 확인.
─────────────────────────────────────────
현재: **[2026-07-17 (loop·fable 캠페인) — ★★UPGRADE_CAMPAIGN 완주: 완료 게이트 5종 ✅ (iter-52·총 40+커밋)]**
**SSOT = flow_V2/UPGRADE_CAMPAIGN.md §2 완료 선언.** findings 15건 = 14 해소 + A-2 축소만 평일 실측 게이트(계측 배선 완료). qa 최종 검증 PASS: **11386 passed/0 failed·ruff 0·import 10/10·boot guard 60/60·안전 불변식 diff 0**.
**핵심 변화**: 발화=사건확증 기반(S-1 강등 브리지·리테스트 래치 승격), leg2 SetupValidityGate(S-2), TP situation 분기 8종(S-3), enter2/leg2 단일 SSOT, 접근성격 돌파/유지 라우팅, deny 원장(검열 방지), 분봉 확정봉 사건 어휘, 대시보드 트레이더 화면(W6-S1~5: R/MFE/MAE·도면·퍼널·cohort·SL 발산 감시). order-path 2건 = grok-4.5+codex 교차(owner 캠페인 한정 재승인).
**다음(owner)**: ①§7 승인 대기 P-1~P-5(EOD 승자·arm_r 확인·M-harness 처분·at-touch·leg2-우위 분배) ②평일 shadow 가동 → prior 보정 항목 일괄(각 plan.md 등재) ③라이브 점화 전 Grok 교차(attended 체크리스트).


## STATUS 커서 이관 (2026-07-19 4차·verbatim)

현재: **[2026-07-17 밤 — ★A-트랙(게이트 없는 미배선) 완주: 러너 구조 트레일·lattice inversion·DART 호재 conviction 축 (커밋 5종·11541/0)]**
**A3+A4(`d63dcf2`)**: RUNNER 구조 트레일(live_swing_low 3항 max — 구 structure_lo는 entry-캡이라 러너 inert 실측·raise-only grok 교차 TRUE·버퍼 0.3ATR prior) + 관리 우선순위 inversion 수정(이익보호 EXIT가 스탑상향 TIGHTEN 선점·위험 감소 방향·P0~P5 선언 lattice). safety-auditor 통과.
**A2(`6e1e256`·`729acec`·`dd2d203`)**: DART 호재(자사주+30·공급계약+20·무상증자+10 — 기생산·기폴링인데 미소비였던 "최대 알파 갭")→catalyst_bias 배선. 양성 전용·min_axes≥2 우회 불가(호재 단독 불타기 불가)·EXIT 불생성·추가 API 콜 0·prior env 3노브. owner 비전 "추세 좋고 뉴스 좋고 눌릴 때 불타기" = 축≥2+문턱+catalyst 문턱 넘김으로 구현.
**잔여**: ladder_forecast_gate catalyst 미관통(설계 판단)·stop-fill 캡(라이브 attended)·buffer/prior 보정(평일 shadow)·눌림-재개 AddSpec(승자 표본 게이트)·P-1~P-5 owner.


## STATUS 커서 이관 (2026-07-19 5차·verbatim)

현재: **[2026-07-18 — ★대시보드 W0 완료: market_context 관통·"오늘의 판"·섹터 압축 (커밋 f219bc1·11616/0·브라우저 실렌더 확인)]**
**감사 최대 발견 해소**: 봇이 매일 산출하는 시장 서사(레짐·수급·breadth)를 표면 provenance 화이트리스트(3키)가 전부 드롭 → 대시보드가 "오늘의 판"을 못 그렸다. `_read_market_context` 화이트리스트 투영 + board(KOSPI/KOSDAQ) 관통.
**화면**: "오늘의 판"(보드별 레짐 카드 bull_panic/bear_elevated·결정적 한 줄 서사 "코스피 주도 위주·코스닥 보수·스탑 못 버티는 국면"·종합 DETERIORATING) + 섹터 압축(상위5/하위5·절대+RS 병기·"시장 −6.04% 급락일 RS 플러스 27/28 오독" 경고·28개 토글) + 미사용 라우트 6·죽은 패널 2 제거 + freshness 26h 정직화. 브라우저 실데이터 렌더 확인(콘솔 에러 0).
**검수**: code-reviewer MERGE-OK·MINOR 3 즉시 봉합(market_context _finite=손상 NaN 이 Starlette 500→전 패널 blank 차단·blank shape 통일·섹터 중복). cum 단위 외부 교차검증(언론 "11일 ~22조"=일평균 2조 ↔ cum20 -40.6조/20일·파서 버그 아님).
**⚠️ 러너 재시작 필요**: 실가동 봇(PID)의 surface_export 는 구버전 데몬이라 스냅샷을 구스키마로 덮음 — W0 프로덕션 반영은 봇 재기동 후.
**다음**: 대시보드 W1(KIS 실시간 섹터 FHPUP02140000·미장 FHKST03030100·후보 sector 스탬프·뉴스) = 월요일 probe 게이트. 신선도 F-5 집행 재정의·F-P probe 도 월요일.
─────────────────────────────────────────
현재: **[2026-07-17 저녁 — ★W7 polish까지 전부 마감: MINOR/latent 16건 해소·활성로그 프루닝 S2 근본수정 (커밋 5종·tree clean)]**
**polish 커밋**: `9078294`(enqueue 병합 재설계=coord_source 정직+raise-only 단일로직·plan_risk 전-leg 재계산·resolve_state_dir 12사이트)·`1ef2674`(2-lane 표시 보완)·`81aed64`(retention 활성 데몬 로그 구조 제외 — 'mtime 최신=활성' 가정 오류 근본수정)·원장 정산 2종. 발주 경로 diff 0(git 실측)·전체 **11482 passed/0 failed**·code-reviewer 합산 MERGE-OK. 봇 = 실전 조회 전용 건강 가동(18:54 로그 활성).
**owner 결정 대기**: 모의서버 복구 시 롤백 여부·월요일 신규 실전 앱키 주/시세 키 분리 + UPGRADE_CAMPAIGN §7 P-1~P-5.
**월요일 개장 = re-intake·rescue·워치 강등·2-lane·사건확증 발화의 첫 실전 관측 → prior 보정 사이클 시작.**


## STATUS 커서 이관 (2026-07-19 6차·verbatim)

현재: **[2026-07-18 낮 — ★키 실사 정정→미장 API 5종 분석·Finnhub 클라이언트 + entry 제2벽시계 버그픽스 (커밋 2종 c660c2a·fcc6391·11630/0)]**
**키 실사 정정(owner 지적)**: "키 없어 신규 수집기 필요" = 오판 — 실상 **키 10종 전부 발급 완료·코드(클라이언트)만 부재**(원칙 E 위반 — 3개 env 파일만 보고 확대 단정. us_flow/research.md §9 에 2026-07-12 실측 기록이 이미 있었음). NAVER 는 코드+키 둘 다 있는데 **러너가 trade.env 단독 로드라 naver.env 를 못 읽던 배선 단절**. owner 결정 = 키를 trade.env 로 직접 이동(변수명 안내 완료: NAVER_CLIENT_ID/SECRET·DART_API_KEY·KRX_ID/PW). ⚠️ owner 스크린샷에 KRX_PW 등 노출 — 재발급 권고함.
**미장 API(`fcc6391`)**: 5종(POLYGON·FINNHUB·TIINGO·AV·TWELVE_DATA) investigate 3라운드 → `us_flow/data_apis.md`(무료 티어 지수 직접 = 사실상 전멸·ETF 우회 표준 / 뉴스 = Finnhub 압승 / 지표 시계열 = AV / 발표 캘린더 = 무료 부재 / 나중 실시간 = Massive$29~). **Finnhub 클라이언트 = us_trade 구축**(ETF 3종 1콜 pc+dp + market news·fail-soft·테스트 12종). 전일 지수 1순위 = KIS FHKST03030100(지수 직접). 국장 소비 배선 = 상황인지 컨텍스트 설계와 합류.
**entry 버그픽스(`c660c2a`)**: `_confirm_now = utc_now()` 가 주입 틱 now 무시(observe 는 `now or utc_now()` 인데 order 만) — 실행 시각이 점심 창에 들자 X-5 가 테스트 40건 breakout 을 QUEUE 강등하며 발견. now 를 order_tick→_tick_entry→_evaluate_and_submit_entry 관통 + 회귀 잠금 2종. safety PASS 4/4(VI hold 근사 불변·보수측만).
**컨텍스트 소비 원칙(owner)**: 섹터·자금·뉴스 = 고정 가중치 금지 — 애매한 결정 경계(손절 애매·스윙 전환·단타 연장)에서 상황 의존 참조. 대시보드 = 봇 사고과정 투영만(없는 사실 생성 절대 금지).

## STATUS 커서 이관 (2026-07-19 7차·verbatim)

현재: **[2026-07-19 — ★★상황인지 컨텍스트 트랙 완주: 슬라이스 D 사고과정 투영 (커밋 9341e41·tree clean·11688/0) — A·B·C·D 전부 ✅]**
**슬라이스 D(§5-D·표시 전용)**: manage 실소비 forecast attribution 을 대시보드로 단방향 투영 — `ManageResult.forecast_trace`(lean·score·n_axes·4 bias·`_result` 전 17분기 부착·per-call 리셋) → `ShadowPosition.last_forecast` 스탬프+D7 영속 → export/reader 화이트리스트 passthrough(재계산 0) → `forecastChips` 렌더(lean 배지+|bias|>0 칩·부재 "—"). **표시가 매매를 만들지 않음** = 결정 로직 trace 미소비(감사 grep 전수 확증). 검증 = 신규 8테스트+브라우저 실렌더(콘솔 0)·safety-auditor 5초점 **S0/S1/S2 = 0**. 실데이터 채움 = 봇 재기동 후 첫 manage 틱.
**트랙 총결(플랜 = flow_V2/manage/plan_situational_context.md)**: A sector_bias(340b940)·B chase-demote(dcf5bdb)·C velocity→catalyst max-join(e2269ca)·D trace 투영(9341e41) — 4슬라이스 전부 safety-audit S0/S1/S2 0·11688/0·tree clean. owner 원칙 집행 = 고정 가중치 0(margin only)·방향 비대칭(위험 감소 자유)·red line 무접촉·기존 primitive 재사용·대시보드 = 실소비 투영만.
**잔여(귀속)**: shadow prior 보정(w_sector/velocity_severity — 평일 관측)·flip 빈도·촉매 cohort(월요일 첫 실장중)·W1 후 장중 실시간 섹터 승격(§7)·write_json allow_nan latent = 별도 태스크 분리.
**다음**: **봇 재기동**(슬라이스 A~D 프로덕션 반영 — 현 가동 데몬은 구코드) · 월요일 = 4슬라이스 첫 실가동 관측+F-P probe+FHPUP02140000+F-5 집행 재정의.
─────────────────────────────────────────
현재: **[2026-07-19 — ★슬라이스 C 구현 완료: 뉴스 velocity → catalyst 채널 합류 (커밋 e2269ca·tree clean·11682/0)]**
**구현(SSOT §5-C ✅)**: NEWS_VELOCITY_SURGE(6층 관련성 필터 정화)를 관리 시점 catalyst_bias 에 합류 — **DART severity 와 OR(=max·같은 [0,scale] 축·이중계상 없음·catalyst 천장 불변 = velocity 는 발화 시점만 바꿈)**. 아키텍처 = caller(order `_tick_protect`/shadow `consider_manage_key`)는 candidate 기운반 raw 사실 2종만 추출(vote 유무+`catalyst_age_sec` 스캔시점 나이·추가 콜 0) → `ManageContext.news_velocity_surge/news_catalyst_age_sec` → 매핑·신선도·join = `exit_forecast._catalyst_bias` 단일 수행. prior: severity 10.0 = DART 최약 tier(무상증자)·신선도 상한 23400s = ActivationParams.catalyst_max_age_sec **동일 prior**(드리프트 가드)·age 미상 = 무기여(보수측). env VELOCITY_CATALYST_SEVERITY/MAX_AGE_SEC(0=off·양 루프 SAME env 가드 — 슬라이스 A SECTOR_BIAS_* 도 합류). catalyst 계약 전승(≥0 only·EXIT 불생성·min_axes 우회 불가).
**검수(safety-auditor 좁은 감사·self-reviewed, no cross-model + ollama narrow 보조 일치)**: 6초점(계약 승계·신선도·caller 파리티·stop-hit fast path 무접촉·red-line 도달성·latent flip) 전부 ✓ = **S0/S1/S2 = 0·apply now**. cosmetic S3(주석 setdefault↔reversed 불일치) 즉시 정정. 검증 = TestVelocityCatalyst 9케이스(max-join 증명 포함)·전체 11682/0·ruff clean. 잔여(귀속) = 스캔시점 나이 낙관 편향(후보만료+cap+재스캔 재계산 방어·조치불요)·surge flip(기존 DART 폴 변동 동류) → 촉매 cohort 첫 실장중 관측(월요일).
**상황인지 컨텍스트 트랙 = A·B·C 3슬라이스 완주**(340b940·dcf5bdb·e2269ca — 전부 S0/S1/S2 0). 잔여 = D(대시보드 투영·부산물)·shadow prior 보정.
**다음**: 슬라이스 D(owner 지시 시) · 월요일 = sector_bias+chase 강등+velocity catalyst 첫 실가동 관측·F-P probe·FHPUP02140000·F-5 집행 재정의.
─────────────────────────────────────────
현재: **[2026-07-19 — ★슬라이스 B 구현 완료: 후행섹터 chase 강등 — watcher 6번째 축 (커밋 dcf5bdb·tree clean·11673/0)]**
**구현(SSOT §5-B ✅)**: `_chase_demoted` OR-체인에 `SECTOR_LAGGING` engine_vote 축 추가 — breakout-family IMMEDIATE→QUEUE(리테스트 resting 허용·soft) 강등만. `SECTOR_LEADING` 미소비 = 격상(QUEUE→IMMEDIATE) **구조적 불가**(owner 비대칭: 추격 열기 = 위험 증가 금지). candidate 기운반 vote 직독(신규 배선·추가 콜 0). env `SECTOR_CHASE_DEMOTE_ENABLED`(prior true·opt-out·load_watcher_params 양 루프 단일 인스턴스 = shadow==live 자동). 로컬 리터럴 + producer SSOT 드리프트 가드 잠금.
**검수(safety-auditor 좁은 감사·self-reviewed, no cross-model)**: 6계약(격상 불가 S1 red-line·soft 유지·fail-open·이중 강등 무해·플립플롭 latent·manage 무접촉) 전부 반증 실패 = **S0/S1/S2 = 0·apply now**. 검증 = TestSectorChaseDemote 6분기 + env roundtrip·전체 11673/0·ruff clean. 잔여 = QUEUE↔IMMEDIATE 플립플롭 latent S3(**inherited** — 기존 5축[VI·점심·dnc·상한가·rr] 공통 클래스) → 평일 shadow flip 빈도 관측 귀속(plan §5-B).
**다음**: 슬라이스 C(뉴스 velocity → catalyst 합류·owner 착수 지시 시) · 월요일 = sector_bias+sector 강등 첫 실가동 관측·F-P probe·FHPUP02140000·F-5 집행 재정의.
─────────────────────────────────────────
현재: **[2026-07-18 밤 — ★슬라이스 A 구현 완료: 섹터 상대 RS → exit_forecast sector_bias 축 (커밋 340b940·tree clean·11667/0)]**
**구현(설계 SSOT = flow_V2/manage/plan_situational_context.md §5-A ✅)**: 섹터 강도를 manage() 애매 경계(불타기/트레일/손절)의 margin tiebreaker 로만 배선 — `_sector_bias`(±·eff 만·**action_ok 불변** = 강/약섹터 단독 lean flip 불가·knife-edge 차단) + `normalize_sector_strength`(rank 정규화·시장중립·min_sectors_for_rank(3) 하한) + env prior 2노브(SECTOR_BIAS_W/CAP 기본 0.3/0.3·boot fail-loud·양 루프 SAME env). 3경로 관통: shadow(`_run_shadow_step`→`consider_manage_key`)·live(`_tick_protect` catalyst 동형 working SELL/BUY 스킵)·producer(`build_sector_rs_lookup_for_session` = 두 조립 단일 진입점·`KrxBarProvider._cutoff` 미러 look-ahead-safe·전체 fail-soft None=inert).
**검수(safety-auditor·self-reviewed, no cross-model)**: S0/S1/S2 = 0 — 6초점(action_ok 우회·caller 파리티·look-ahead·fail-soft·env fail-loud·red-line 도달성) 전부 코드 증거 SAFE. finding A(S3 latent: n_sectors=2 정규화 ±1 풀강도 vs is_leading rankable n≥3 자격 불일치) = **즉시 봉합**(하한 SSOT 정합·demote-only·경계 테스트 잠금). 검증 = TestSectorBias 8케이스(margin-tiebreaker·단독 flip 불가 포함)·전체 11667/0·ruff clean·주말 KRX 빈응답 fail-soft 실측(월요일 개장 = 첫 live build).
**잔여(귀속)**: w_sector/cap prior 0.3 = 이론값 → 평일 shadow 보정 · 모델-독립 교차 = 라이브 점화 attended Grok 체크리스트 귀속 · W1 후 장중 실시간 섹터 승격(§7).
**다음**: 슬라이스 B(진입 chase-demote 약섹터 강등·owner 착수 지시 시) · 월요일 = F-P probe·FHPUP02140000·F-5 집행 재정의·sector_bias 첫 실가동 관측.
─────────────────────────────────────────
현재: **[2026-07-17 심야 — ★신선도 감사→W0+S2-1+F-4: "봇이 과거 데이터로 매매하나" owner 가설 CONFIRMED·근본 3축 수정 (커밋 3종 f28401f·40f79a7·df37801·tree clean·11586/0)]**
**감사(2렌즈+lead 대조)**: 공칭 5s 틱 = N≥2 에서 허구(실측 종목 재폴 28~76s vs HOT 목표 2s = 14~38배). 틱 콜 산식 `1+2(N+C)+13N`. 정당 판정(기각): 일봉 ATR/레벨/레짐 전일 기준 = look-ahead 의도·확정봉 필터 = 모범. 전 결함 = PLAN §6-1 F-표 등재.
**W0(`f28401f`)**: F-1 스톱 선평가(manage 前 blocking 분봉 fetch 제거 — 보호스톱은 price 만 소비·결과 동등성 테스트 고정) + F-2 스냅샷 나이 계측(ts_iso 첫 소비·ManageEvalRow.snapshot_age_sec) + **F-3 MAX_POSITIONS 회귀 복원**(2026-06-02 must-fix 가 flow_V2 재설계서 **테스트째 소실** — HardBlockCode+_chk+양 루프 env+shadow 미러). ⚠️적대검수가 초판 S1 2건 적발·수정: ①ShadowBook 오배선 크래시 ②**나이 클럭 역전**(ts_iso=fetch 시각 > 틱클럭 → age 항상 음수 = 게이트 영원 inert·테스트는 프로덕션 불가능 배치로 거짓 초록) → manage 시점 벽시계로 정정·재검수 4/4 FIXED.
**S2-1(`40f79a7`)**: priced-but-stale 무음 동결 해소 — `_note_snapshot_age`(age_staleness 연속 카운터→DATA_STALE CRITICAL 1회/에피소드·fresh 재무장) + **F-2 차단 활성**(기본 120s prior·SSOT=feed_models.DEFAULT_MAX_SNAPSHOT_AGE_SEC·env STALE_PROTECTION_MAX_AGE_SEC 양 루프 SAME·shadow 는 ShadowBook 생성자 소유+age_now_fn 벽시계).
**F-4(`df37801`)**: 분봉 TTL 자기무력화 절단 — 만료 시 증분 fetch(마지막 캐시 봉 stop_at·13콜→1콜·병합 신규우선). 검수 MAJOR 적발·수정: 빈 증분 transient 의 fetched_at 전진 = forming 봉 stale-partial 승격(C1c 오염) → 재전송 시에만 전진.
**KIS 조사(문서·probe 0회)**: 334 API 중 V3 27 사용. ①실시간 섹터 자금이동 = FHPUP02140000 1콜 ✅ ②섹터별 강한종목 = volume-rank+마스터 조인 ✅ ③실시간 수급 = 반만(정확치 EOD·장중 4회 수동추정·진짜 실시간은 프로그램매매 웹소켓뿐) ④전일 미장 = FHKST03030100 ✅. **대시보드 5핵심 API 모의투자 미지원 확증 → 모의 롤백 금지·실전 조회 전용이 구조적 정답**. 신규 앱키 3일 3건/초 유예 → 발급 앞당기기 권고. ⚠️발주 TR_ID 구세대 의심(TTTC0802U vs 공식 현행 TTTC0012U+EXCG_ID_DVSN_CD 미전송) = 라이브 점화 前 필수 확인.
**F-6(`4c852c0`·07-18)**: 시간 임계 현실화 — ①stale 판정 = 틱→**경과 초**(grace 60s·alert 180s·blind_since/age_stale_since 에피소드 시각·env GRACE_SEC/ALERT_SEC·구 TICKS 폐기) ②heartbeat = **진행 심장**(make_progress_pulse 30s 스로틀 — 틱 내부 폴/manage 가 스탬프 → 긴 정상 틱 오탐 0·임계 180s 유지). safety-auditor 6/6 + latent(prune 백스톱) 즉시 봉합. 잔여 = shadow stale_ticks 미러 초 축(F-7 파리티·persist 스키마 결부).
**F-5(`fcac092`·07-18)**: 계측 완료 — `total_calls` 단조 카운터 + `kis_calls_this_tick`/`_pass` 리포트(양 앱키·틱 전후 차 = 실측 축). "~121콜/틱" 문서 드리프트 정정. 집행 재정의 본체 = 월요일 벌크 후 실측 재평가(벌크 前 스케줄러 정교화 = 곧 버릴 구조물·기각).
**F-7(07-18)**: shadow-live 파리티 — shadow stale flatten 초 축(blind_since persist·SAME env GRACE_SEC)·후보 예산 공통 키 CANDIDATE_SNAPSHOTS_PER_TICK 기본 8 통일(구 order 12)·interval 2.0 통일. 잔여 = 체결 모델링(deferred-fill)·구 예산 키 단독 설정 여부 owner 1회 확인.
**F-8(`266a350`·07-18)**: limiter 앱키 단위 공유 완료 — `shared_limiter` 레지스트리(SHA-256 지문·cap 충돌 warning 으로 env 불일치 표면화)+스레드 안전(락·sleep 락 밖·재검사)·생성 5곳 전수 배선. safety-auditor PASS 6/6 refuted. latent: quote-split 미구성 시 주 키 쿨다운 공유(≤2s) — 주/시세 키 분리가 원천 제거.
**잔여(PLAN §6-1)**: F-5 집행 재정의(월요일 벌크 실측 후)·F-P prod 콜지연 probe(**월요일 개장**)·체결 모델링(deferred-fill)·prior 보정(shadow).
─────────────────────────────────────────
현재: **[2026-07-18 오후 — ★키 배선 완료·재기동 검증: 뉴스 태그 봇 역사상 첫 산출 (owner 키 이동→검증 전판 성공)]**
**재기동(restart_bot.sh)** 후 /scan refresh 마커로 CLOSE 스캔 1회(66후보·품질 OK·시나리오 36 전환): ①**NAVER 첫 작동** — NEWS_VELOCITY_SURGE 2·CATALYST_ORDER_WIN 2·CATALYST_EARNINGS 1·THEME_CLUSTER 23·THEME_LEADER 8("키 부재" warning 0) ②KRX authed — SECTOR_LEADING 16/LAGGING 20 ③DART 정상 ④**W0 프로덕션 관통** — 신버전 export 데몬이 market_context(bull_panic/bear_elevated)·board 를 스냅샷에 적재 = 대시보드 "오늘의 판"이 실봇 데이터로 가동. 러너 재시작 필요 항목 해소.
**W2 뉴스 표시(같은 날 오후)**: Provenance.news_digest(봇 실참조 기사만·캐시-only·추가 콜 0) → export 투영 → 브리핑 "주요 뉴스" 패널(태그 칩·상대시각). 실스캔 20건 영속·브라우저 실렌더 확인. NAVER 하이라이트 마크업 정리(양쪽 방어). ⚠️실데이터가 드러낸 한계 = 종목명 문자열 검색이라 무관 기사 혼입(카카오←축구 뉴스) — 화면 정직 표기·**뉴스 관련성 필터 = 신호 품질 트랙 후보**.
**뉴스 관련성 필터(같은 날 오후·owner 지시)**: is_relevant_article 위치 기반(제목 종목명=유지·desc-only=금융문맥 필요·무포함=제외 — 블랙리스트 아님: 엔터 종목 연예뉴스 역오탐 방지). fetch 1곳 관통(velocity·catalyst·theme·digest). 실스캔 = **위양성 첫 정량화(한국석유 11/100·한화갤러리아 16/100 kept)**·digest 축구/007 소멸. quant APPLY NOW·MINOR 3 인지(velocity 하방 편향 prior 수용·07-18 분포 regime break cohort 경계 주의·desc-only 광의어 shadow 튜닝).
**desc-only 튜닝(이어서·owner 지시)**: explain_relevance+desc_kw 히스토그램 관측 로그 → 실스캔 증거로 가설 수정(광의어 아니라 **시황/나열 상투어가 지배** — 증권 118=언론사 매칭·매수 121=매수세 확산). 제거 5어(증권·상장·매수·매도·인수)+계약→공급계약 좁힘·진성어 유지(high-recall). 재스캔 = 제거어 발화 0·digest 정화. 잔여 = 나열 시황 기사(진성어 경유) — desc_kw 로그 상시 관측.
**나열 시황 판별(이어서·owner 지시)**: _is_enumeration_mention — desc 내 전 등장이 나열 표지(·,콤마·" 등")면 제외·주체 문맥 1회면 유지(사전 불요·순수). 실스캔 = **69종목 1,267건 드롭(한화갤러리아 68/100 = 나열이 지배 모드 실증)**. 3층 필터(위치→상투어→나열) 완성. 잔여 경계 = 주체 문맥/계열사 부분매칭(기지·수용)·velocity 분포 재변동(cohort 경계 07-18).
**계열사 부분매칭 차단(이어서·owner 지시)**: _mention_indices 토큰 일치(좌확장 기각·suffix=조사 완전일치만 언급·사전 불요) — "카카오페이는"=비언급/"한화에서"=언급. 실스캔 = 카카오 kept 7/100·digest 키옥시아→**카카오 본체 기사(실적·목표주가)** 교정. **4층 필터(위치→상투어→나열→토큰) 완성**. 잔여 = 희귀 조사 위음성(관측 보정).
**상장사명 사전 모드(이어서·owner 지시)**: 위음성 재진단 — 희귀 조사보다 **서비스명 확장("카카오톡")이 큰 위음성**. 판정을 "조사냐"→"실존 타 상장사명이냐"로: KRX 섹터 분류 부산물(추가 콜 0·krx_sector 종목명 컬럼 추출)→provider 주입·미주입=조사 폴백. 실스캔 = 카카오 kept 7→10(회복 실증)·digest 본체 유지. **뉴스 필터 최종형 = 위치→상투어→나열→토큰→사전 5층**.
**비상장 자회사 처리(이어서·owner 지시)**: DART corpCode 전 법인명 사전(110,584개·일 캐시·비상장 포함 — 카카오 계열 25개 확보)을 상장사명과 합집합 주입. 판정 일관성 = "확장 토큰이 회사면 그 회사 기사"(자회사 중대 재료는 모회사 명시 언급으로 생존). 실스캔 = 캐시 생성·kept 안정. **뉴스 필터 최종형 6층**(위치→상투어→나열→토큰→상장사전→전법인사전). 관측 잔여 = 스포츠 '공시'(KBO 웨이버) 류 — desc_kw 로그 지속.
**KBO '공시' 위양성 재진단(이어서·owner "섹션 필터")**: 실측이 방법을 기각 — NAVER 검색 API 섹션 메타 無(코드 박제 probe)·originallink=언론사 원문이라 스포츠 도메인 경로 안 남음(URL 관측 118건 전수 일반 경제/언론·sports.naver 0건). KBO 기사는 극단 1건(desc-only 통과 목록서 부재)·잔여 표본 대부분 정당(HLB/로봇주/삼성전기 급등). **섹션 URL 필터 = 데이터 미지원·불요 판정**. NewsArticleRow.url 보존 인프라만 커밋(향후 유용·무해). 결론 = 6층 필터로 충분·미세 잔여는 로그 관측 지속.
**상황인지 컨텍스트 설계 확정(이어서·owner 지시)** = flow_V2/manage/plan_situational_context.md. 결정적 발견 = manage 애매 분기 6종이 전부 exit_forecast.lean 하나 소비 → sector bias 축 1개로 일괄 전파(regime/catalyst_bias 템플릿 재사용). 진입 = watcher chase-demote 약섹터 강등. quant 적대검증 2 필수결함 정정(①시장 전체 flow=regime 공선성→배제·상대 RS 만 ②min_axes 우회 금지=knife-edge 차단). 슬라이스 A(섹터 manage)→B(진입)→C(뉴스 velocity)→D(대시보드). prior-first·shadow 관측. **설계 확정·코드 0·구현 대기**.
**다음**: 슬라이스 A 구현(owner 착수 지시 시) · 월요일 = F-P probe·FHPUP02140000 장중 실시간·F-5 집행 재정의·촉매 태그 첫 실장중 관측(**필터 후 분포 기준**).
