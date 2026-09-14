---
type: research
status: final
date: 2026-09-15
owner_id: S2-B 검수
source: session 8517b372 scratchpad/s2b/safety_audit.md
---

# S2-B(5d2c108b) 적대적 안전 감사 — market-structure-analyst / 읽기 전용

범위: `git show 5d2c108b` 의 ①관리 위임(us_shadow_book) ②단일 장부 게이트(us_shadow_runner·
capital_accounting·risk_engine·kill_switch) ③러너 us_premarket 슬롯(runner·stock_analysis_worker).
실행한 것: 파일 판독·git show·grep 만. **pytest·프로세스 기동·live probe 0** (실행하지 않은 검증을
통과로 적지 않는다). Files changed: none.

심각도: S0 실자본·실주문 직접 위험 / S1 섀도우 관리·청산 전면 정지 또는 무성 사망 /
S2 게이트 판정 오류·측정 오염 / S3 잔여·테스트 품질.

집계: **S0 = 0 · S1 = 1 · S2 = 5 · S3 = 7**

---

## S1

### S1-1 env_float 의 SystemExit 이 매 틱 경로로 이동 → US shadow 스레드 무로그 사망
`stockbot/app/us_shadow_runner.py:904` · `stockbot/app/us_scan_runner.py:77-84` ·
`stockbot/app/runner.py:1585-1594`

    us_equity_usd = env_float(settings, "US_SHADOW_EQUITY_USD", 100_000.0)   # run_tick 무조건 경로
    ...
        except ValueError as exc:
            raise SystemExit(f"{key} must be numeric, got {raw}") from exc   # env_float

이 커밋 전에는 같은 호출이 등록 블록 안(구 diff `equity = env_float(...)`, 후보 파일 존재 ∧
`new_entries_allowed` 인 틱만)에 있었고, 지금은 NAV 조립 머리에서 **매 틱** 실행된다.

반례: 트레이드 env 파일에 `US_SHADOW_EQUITY_USD=100,000`(쉼표) → float() 실패 → SystemExit.
SystemExit 은 BaseException 이라 러너 감시 루프의 `except Exception`(runner.py:1585)이 잡지 못하고,
threading 이 스레드 내 SystemExit 을 조용히 삼킨다 → **경고 0·재시작 0·알림 0 으로 US shadow 루프가
사라지고 보유 포지션의 스톱·target·time-stop·stale 강제청산이 영구 미평가**. 구 코드에서는
"관리 전용 틱"(후보 파일 없음/진입 보류)은 살아남았다 = 이 커밋이 노출면을 넓혔다.
권장: env_float 를 EnvLoadError(Exception 계열)로 바꾸거나 run_tick 진입부에서 BaseException 을
분리 포착해 보류 사유로 강등한다.

---

## S2

### S2-1 US 총-오픈리스크 실효 한도 약 3배 완화(US 자본 2% → 합산 NAV 6%)
`stockbot/app/us_shadow_runner.py:944-960`(신) · 구 코드 `max_aggregate_risk_usd=equity *
env_float(settings,"US_SHADOW_MAX_OPEN_RISK_PCT",2.0)/100.0` 삭제

    portfolio_heat_limit_pct=portfolio_limits.portfolio_heat_limit_pct,   # RiskParams 기본 6.0
    nav_krw=nav_view.nav_krw,                                             # KR 명목 + US 명목×FX

수치(코드 기본값 실측 — `SizingParams.risk_per_trade_pct=0.5`(shared/quant/risk_sizer.py:128) ·
`DEFAULT_SHADOW_RISK_BUDGET_KRW=100_000`(shadow_lifecycle.py:223) → KR 명목 = 100,000×100/0.5 =
**20,000,000원**, US 명목 $100,000 ≈ **139,000,000원**(FX 1,390 가정)):
- 구: US 오픈리스크 상한 = 2% × $100,000 = **$2,000**
- 신: 상한 = 6% × 159,000,000원 = 9.54M원 ≈ **$6,860**(KR 약정분 차감 전)

반례: 계획 R $500 짜리 US 시나리오 14건 → 구 게이트는 4건에서 차단, 신 게이트는 13건까지 통과.
섀도우 net-R 표본이 이전 코호트와 다른 리스크 예산에서 생성되므로 성과 비교도 오염된다.
권장: 합산 heat 를 쓰더라도 US 측 하위 캡(구 2% 상당)을 유지하거나, 한도 변경임을 CHANGELOG·
STRATEGY 에 명시하고 owner 승인을 받는다.

### S2-2 합산 NAV = 두 **명목자본의 단순 합** + KR 게이트는 여전히 KR-only(비대칭)
`stockbot/portfolio/capital_accounting.py:306-318` · `stockbot/app/runtime/shadow_lifecycle.py:1280-1284`

    nav_krw=kr_equity + us.equity() * fx_rate,   # kr_equity = KR 명목 + KR 손익
    eq_base = self._nominal_equity               # KR 게이트 분모 = KR 명목만(US 미포함)

STRATEGY.md §1 = "단일 장부 1개·자본 칸막이 없음". 그런데 분모는 서로 독립인 두 명목자본
(20M + 139M ≈ 159M)의 합이라 **실자본(섀도우 명목 2,000만원) 대비 캡이 약 8배 느슨**하고, 반대편
KR 게이트는 US 노출을 못 본다.
반례: US 가 합산 heat 6%(≈9.5M원 리스크)를 채운 직후에도 KR 진입 게이트는 "KR 오픈리스크 0 / 한도
6%×20M = 1.2M" 으로 읽어 KR 진입을 계속 허용 → 합산 오픈리스크 10.7M원 = 합산 NAV 의 6.7%(단일 6%
한도 초과). STRATEGY.md §1 이 배선 전 완화책으로 적어둔 "US open risk 2% 를 KR heat 에서 선차감"은
코드에 없다(grep 확인).
권장: KR 게이트도 compose_shadow_nav_krw 를 분모로 쓰게 대칭 배선하거나, 그 전까지 US 하위 캡 유지.

### S2-3 peak NAV 가 FX 포함 HWM → 환율 단독으로 누적 DD 발화(peak 은 영구 미리셋)
`stockbot/execution/us_shadow_book.py:915-933` · `stockbot/portfolio/capital_accounting.py:174-181` ·
`stockbot/app/us_shadow_runner.py:941-951`

    if self.peak_nav_krw is None or nav_krw > self.peak_nav_krw:   # nav_krw = ... + us.equity()*fx
        self.peak_nav_krw = nav_krw
    return (peak_nav_krw - self.nav_krw) / peak_nav_krw * 100.0

`_roll_equity_day`(us_shadow_book.py:900-913)는 "peak 은 날짜 축이 아니다"라며 리셋하지 않는다.
반례: 기본값 기준 US 항이 NAV 의 약 87%. USD/KRW 1,450 에서 peak 이 래칫된 뒤 1,316(-9.2%)으로
내려오면 매매 손익 0 이어도 DD = 8.0% = cumulative_drawdown_limit_pct 기본값 → nav_holds 에
`portfolio_drawdown_breached` 가 붙어 **US 신규 진입이 환율만으로 무기한 잠긴다**(HWM 은 내려가지
않으므로 환율 회복 전까지 해제 불가). KR DD 게이트는 KRW-only 라 같은 사건에 반응하지 않는다 =
같은 자본에 두 개의 다른 DD 진실.
권장: peak/DD 를 FX 고정(앵커 FX) 환산 자본에서 재거나 FX 기여분을 분리 각인하고 판정에서 제외.

### S2-4 KR realized_today_date 를 판독하지 않아 어제 손익이 오늘 일손실 분자에 섞인다
`stockbot/portfolio/capital_accounting.py:220-223` (writer = `shadow_lifecycle.py:3815-3820`)

    realized_today = _finite_or(equity.get("realized_net_today_krw"))   # realized_today_date 미판독

KR writer 는 `"realized_today_date": self._realized_today_date` 를 같은 블록(3818행)에 쓴다. 판독기가
그 provenance 를 버리므로 "언제의 오늘인가"를 소비자가 알 수 없다.
반례: 월요일 KR 이 -3% 실현 → 화요일이 KR 휴장(또는 KR 러너 정지)이라 `_rotate_partition` 이 안 돌면
파일의 realized_net_today_krw 는 월요일 값 그대로 → 화요일 US 세션의 daily_pnl_pct 분자에 월요일
손실이 통째로 들어가 `portfolio_daily_loss_breached` 로 US 신규 진입이 하루 종일 잠긴다(없는 손실로
인한 오탐). 반대 방향(막 롤된 0 을 읽어 실제 손실이 분자에서 사라짐)도 같은 결함의 다른 얼굴이다.
권장: realized_today_date 를 함께 읽고 US 판정 거래일과 다르면 KR 당일항을 0 이 아니라 **미확인**으로
처리해 전용 hold 사유(kr_daily_date_mismatch)를 붙인다.

### S2-5 일손실 축 불일치 — 분모 앵커는 US ET 거래일, 분자 KR 항은 KST 거래일
`stockbot/execution/us_shadow_book.py:900-913` · `shadow_lifecycle.py:3631-3641` ·
`stockbot/shared/utils/time_utils.py:47-56`

    def _roll_equity_day(self, current_trading_date: str):   # current = market_trading_date("US")
        self.session_anchor_nav_krw = None
    date = market_trading_date("KR", now)                    # KR: KST 자정 롤
    if date != self._realized_today_date: self._realized_net_today_krw = 0.0

US 거래일은 ET 자정(≈13:00~14:00 KST)에, KR 당일항은 00:00 KST(= 미 정규장 한가운데, 10:00/11:00 ET)
에 롤한다.
반례: KR 이 -2.1% 로 마감 → 22:30 KST US 개장 시 daily_pnl_pct ≈ -2.1% → daily_loss_limit_pct 2.0%
초과로 US 신규 진입 보류. 00:00 KST 가 되면 KR 항이 0 으로 리셋돼 **포지션·손익 변화 없이 같은 세션
안에서 hold 가 스스로 풀린다**. 또 13:00 KST 의 US 앵커 재동결은 오전 KR 손실을 이미 흡수한 NAV 를
분모로 잡으므로 같은 손실이 분모·분자에 중복 반영된다.
권장: 합산 일손익의 기준 거래일을 하나로 고정하고 각 시장 항을 그 거래일 스코프로 판독한다.

---

## S3

### S3-1 손상 스냅샷 = 관리 격자 **영구** 정지(에스컬레이션 없음)
`stockbot/execution/us_shadow_book.py:1799-1812` · 테스트 `tests/unit/test_us_shadow_book.py:803-820`

    except ValueError as exc:
        log.error("us_manage_position_invariant ...")
        report.rejects.append(f"{pos.symbol} manage_position_invariant")
        return False

PositionError 는 상태를 고치지 않으므로 다음 틱도 같은 예외다 → 그 포지션은 1단 stop 관통과 4단 세션
time-stop 만으로 관리된다(본전 arm·TP·트레일·giveback 전부 없음). 도달 경로는 손상 영속뿐이다
(atr_at_entry 는 us_scenario.py:342-348 이 ">0 or None" 으로 강제, 상태 문자열은 KR enum 값 verbatim
= 정상 생산자로는 미도달 — **가설**: 수기 편집·리플레이 복원·파일 손상).
권장: 연속 N 틱 invariant 실패면 알림 + 운영자 개입 요구로 승격(조용한 반쪽 관리 금지).

### S3-2 같은 틱 "체결 → 즉시 스톱아웃" 창이 남아 있다
`stockbot/execution/us_shadow_book.py:1210-1217`(step2 체결) → `:1687-1697`(step3 스톱) ·
`:1975-1988`(`_reap_pending_under_stop` 은 `p.price <= pos.stop` 만 회수)
반례: 스톱 101 로 래칫된 포지션(평단 103)에 지정가 102 leg 이 남는다(102 > 101 이라 회수 대상 아님).
last=100.5 틱 → step2 가 102(seen_above)로 체결 → step3 이 `last <= stop` 으로 전량 청산 = 같은 틱에
102 매수 / 100.5 청산. 실계좌에서도 생길 수 있는 모양이라 **날조는 아니나**, 커밋이 노린 "체결 즉시
스톱아웃 예정 매수 제거"의 취지는 스톱 위 한 틱 거리에서 그대로 열려 있다.
권장: 회수 기준을 스톱 + 완충(틱/ATR)까지 넓히거나, step2 에서 `last <= pos.stop` 이면 그 심볼 체결을
건너뛴다.

### S3-3 KR writer 키 계약 테스트가 소스 substring 스캔(거짓위안)
`tests/unit/test_capital_accounting.py:146-165`

    source = inspect.getsource(shadow_lifecycle)
    missing = [key for key in self._WRITER_KEYS if key not in source]

문자열이 **주석·다른 dict·판독부** 어디에 있어도 통과한다. 게다가 판독기가 실제로 의존하는 중첩 키
`"position"`(capital_accounting.py:232 `row.get("position")`)은 _WRITER_KEYS 에 없다 → KR 이 positions
행 구조를 평탄화해도 red 가 안 나고, 그때 US 분모는 조용히 명목자본만 남는다.
권장: shadow_lifecycle 로 실제 book 을 만들어 `_persist()` 산출을 read_kr_shadow_side 에 먹이는 값
대조 왕복 테스트로 교체.

### S3-4 equity.realized_net_usd_total 중복 기록(판독자 0)
`stockbot/execution/us_shadow_book.py:656-661` — 최상위와 equity 블록에 같은 값을 두 번 쓰고
`_load`(627-628)는 최상위만 읽는다. 대시보드 판독기도 최상위 키만 본다
(`stockbot/surface/dashboard/us_shadow_perf_reader.py:475`). 두 진실이 생기는 자리 → 삭제 권장.

### S3-5 21:45 경계 1분 중첩(러너 슬롯 시작 허용 ∧ 워커 폴백 개시)
`stockbot/app/runner.py:174`(`("us_premarket","US_PREMARKET",2100,2145)` · `_maybe_scan` 은
`now_hm > expiry` 에서만 만료 = 2145 정각은 아직 트리거 가능) ·
`scripts/ops/stock_analysis_worker.py` `_US_PREMARKET_FALLBACK_KST_HHMM = 2145`(`>= 2145` 에 개시).
21:45 정각 1분 동안 양쪽이 동시에 자식을 띄울 수 있다. 실해는 `.us_scan.lock` 이 막지만(한쪽이 무산출
exit 0), 러너 쪽은 mtime 검증에서 us_scan_no_output 실패 1회를 계상하고 21:46 에는 창 만료로 done
마커가 찍힌다 = "실패했는데 완료"로 남는 영수증.
권장: 폴백 개시를 2146 으로 하거나 슬롯 만료를 2144 로 한 칸 어긋나게 둔다.
(반증된 우려: 자식 타임아웃 시 lock 잔존 — file_lock 은 OS 락이라 프로세스 종료로 해제된다.)

### S3-6 us_* → markets.kr.sources 의존이 경계 테스트 서술과 불일치
`stockbot/app/us_shadow_runner.py:106-110`(`from stockbot.markets.kr.sources.night_market import ...`)
vs `tests/unit/test_us_layer_boundary.py:10`("stockbot.markets.kr … KR sources" 금지 서술) 대
`:25-30`(_FORBIDDEN_PREFIXES 는 kr_tick·cost_model·surface 만). 강제는 통과하지만 문서가 금지한
방향이다. 권장: FX/야후 판독기를 shared 또는 market_data 로 올리거나 경계 테스트 서술을 정정.

### S3-7 RUNNER 고정-R 트레일은 마크 위 스톱을 세울 수 있다(KR 상속)
`stockbot/position/stop_manager.py:87`(`candidate = high_water - trail_r*per_share_risk` — 구조항과
본전 arm 에만 mark_price 가드가 있고 fixed-R/샹들리에 항에는 없다) → US 는 TP2 이후 이 값을
raise_stop 으로 그대로 받는다. 반례: high_water 100·R 1·trail_r 1 에서 price 98.5 면 새 스톱 99 >
시장가 → 다음 틱에 98.5 부근에서 TRAILING 청산. 신규 결함은 아니나 위임으로 US 에 처음 들어온 경로다.

---

## 확인했고 결함이 아닌 것(기각·통과)

- **청산 경로 보존(축1)**: manage_enabled=session_open 은 kill·fx_stale·nav_unavailable·daily/DD 와
  무관(us_shadow_runner.py:1225·1272), force_close_stale 도 session_open 만 본다(1318). 등록만
  new_entries_allowed 로 막힌다(1040). entry_holds 는 CORE 레인에서도 매수만 막는다(1372-1383).
- **스톱 불변식·look-ahead(축2)**: 위임의 TRAIL/TIGHTEN 은 전부 raise_stop 1지점을 지나고
  (us_shadow_book.py:1839-1849), 스톱 판정(1687)이 상향(1840)보다 **앞**이라 같은 틱 자기 스톱 체결
  불가. 스냅샷의 high_water=max(mfe, avg)(1778)는 사다리 2차·부분익절 후에도 KR 계약(high≥entry)을
  만족한다. TP1 이후엔 _reap_pending(1897-1900)이 그 심볼 pending 전량을 걷으므로 TP2 시점에 회수
  누락 leg 이 남지 않는다.
- **위임 어휘 전수성(축2)**: _MANAGE_* 배정표가 position_manager.py 리터럴을 양방향으로 잠근다
  (tests/unit/test_us_shadow_book.py:676-701) — 미배정·죽은 어휘 모두 red.
- **conviction 축 미발화 주장(축2)**: US 스냅샷은 structure_lo 하나로 n_axes=1 인데
  min_axes_for_action=2(exit_forecast.py:93)이고 thesis_bias 입력(anticipatory/close_confirm/
  bars_held)이 전부 None 이라 action_ok=False → lean HOLD. docstring 주장과 일치.
- **FX 단독 일손실 발화(축4)**: 분자 today_pnl_krw 는 손익 항만이라 FX 레벨 이동이 직접 들어가지
  않는다 → 기각(DD 축은 S2-3 으로 성립).
- **equity 롤 지점(축4)**: reap_expired_pending 은 run_tick:878 에서 세션·게이트와 무관하게 매 틱
  호출된다 → _roll_equity_day 를 건너뛰는 경로 없음. 구 장부 키 부재는 0/None 정직 복원(613-641),
  같은 날 재기동은 anchor·당일 실현을 보존한다.
- **KR 파일 반쪽 판독(축5)**: write_json = tmp+fsync+os.replace, read_json_or_none 은 부재만 None 이고
  손상·경합은 raise → read_kr_shadow_side 가 (OSError, ValueError) 로 잡아 None = US_ONLY(분모 축소 =
  보수). TransientAccessError ⊂ PermissionError ⊂ OSError 확인.
- **core 이중계상(축5)**: core 취득원가는 gross 에만 더하고 NAV 에는 안 더한다 → 보수 방향. 판독 불가
  시 (0.0, 사유) 로 등록 보류(fail-closed).
- **KR 명목자본 env 이원화(축5)**: US 러너는 KR 과 같은 settings 객체로 load_shadow_sizing_context 를
  부른다(us_shadow_runner.py:919) → 값 드리프트 없음.
- **kill(축6)**: KillSwitch._load 는 MISSING=inactive·UNREADABLE/non-dict/non-bool=ACTIVE, read_active
  는 총함수(kill_switch.py:66-139). 삭제된 us_kill_switch 와 의미 동일. 파일명은
  KILL_SWITCH_FILE="kill_switch.json" 공유이고 us_order_runner.py:84 와 동일(테스트
  test_kill_filename_matches_the_order_runner_file 이 잠금). KR·US 어느 쪽 ACTIVE 든 US 진입만 보류,
  청산 무접촉. resolve_kill_switch_path 이동 후에도 KILL_SWITCH_PATH override·절대경로 강제 규약 유지.
- **RiskParams 로더(축7)**: load_portfolio_risk_limits 의 4키·기본값이 RiskParams 기본
  (2.0/8.0/100.0/6.0)과 일치하고, order_loop(8102-8116)·observe_loop(4793·4856-4863) 둘 다 같은 로더로
  전환됐다 → 인라인 사본 잔존 0(grep 확인).
- **러너 슬롯(축8)**: 개장일 판정 None 은 실행하지 않고 영수증만(runner.py:985-1000), 만료 시 done
  마커, 자식 exit 0 무산출은 mtime 검증으로 실패 처리(1120-1127), US_PREMARKET 은
  _MANIFEST_REPUBLISH_SCAN_MODES(100)에 없어 KR 승인 재발행과 분리. 파일명 규약은 러너·워커·writer 가
  PREMARKET 에서 동일. DST: 21:00 KST = 07:00(EST)/08:00(EDT) ET 로 양쪽 다 PRE 국면·같은 ET 날짜이고
  KST 평일 게이트도 US 거래일과 어긋나지 않는다.
- **주문 0 불변식**: 이 변경 어디에도 주문 client 생성·submit 경로가 없다(shadow book 은 emit 콜백과
  파일 I/O 만). 비밀·계좌·토큰이 새 로그/요약에 실리지 않는다(entry_gate 각인은 NAV·pct·FX 뿐).

## 미확인(정직 표기)

- 운영 env 값은 열지 않았다 — S2-1·S2-2·S2-3 의 수치는 **코드 기본값 기준 산출**이고 실제 env 가
  다르면 배수가 달라진다.
- 테스트 미실행(코디네이터 지시) — 새 테스트가 green 인지, S3-3 교체 테스트가 red 를 내는지 미검증.
- 러너·워커 실가동 로그 미확인 — 21:00 슬롯이 실제로 트리거된 증거는 보지 않았다.

## 작업 트리 상태(감사 종료 시점 실측)

`git status --short` = `M PLAN.md · M STRATEGY.md · M stockbot/execution/us_shadow_book.py ·
M stockbot/portfolio/capital_accounting.py` + 미추적 로그/.serena. **내가 만든 변경은 0건**이며(이
감사는 읽기 전용) 위 수정은 병렬 세션의 진행 중 작업이다. 인용 줄번호는 전부 `git show 5d2c108b:<path>`
사본과 대조해 **커밋 기준으로 유효**함을 확인했다.
참고: 작업 트리의 capital_accounting 변경은 이미 S2-4 방향(당일 실현 `None` = 미확인 · daily 판정
skip)으로 가고 있다 — 그 패치가 들어가면 S2-4 는 해소되나 **S2-5(거래일 축 불일치)는 그대로 남는다**
(날짜 키를 읽어 US 판정 거래일과 대조하는 축이 아니라 값 유무만 다루기 때문).
