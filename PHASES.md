# STOCKBOT V3 — Phase 할일 & 고려사항

> 이 파일 = **살아있는 미완료 작업**만. 완료 기록(역사·근거)은 [`docs/phases_archive.md`](docs/phases_archive.md).
> 살아있는 문서 — 대화 중 "Phase N에서 고려" 발언이 나오면 즉시 해당 절에 추가한다. 완료=✅ / 진행=🔄 / 보류·결정필요=⚠️.
> 마지막 업데이트: 2026-06-11 (2파일 분리: 839줄/157KB → 완료 박제를 archive로 이관)

---

## 📍 SSOT 인덱스 — 어디를 보나

- **큰 그림 진척** = 아래 §STAGE 0–5 표
- **미완 세부 작업** = 아래 §게이트 0 / §스캔 잔여 / §트랙 A·B 잔여 / §Phase 6
- **진행 커서**(지금 무엇을 하는 중) = `aibrain/state/STATUS.md` (손으로 안 적음, sync 자동)
- **backlog** = `aibrain/state/backlog/AB-*.md`
- **완료 기록·근거 이력** = [`docs/phases_archive.md`](docs/phases_archive.md) (Phase 0–5·SCAN-1~9·트랙 A/B 완료분·V2 포팅 매트릭스)
- 계획은 **이 파일 + archive** 두 곳으로만 본다 — 그 외 별도 계획 파일 만들지 않는다(분산=누락).

---

## 🗺️ 발전 로드맵 STAGE 0–5 (대표님 확정 2026-06-10, "국장 완성 → 미장 통합 → 세계최고")

> **이 STAGE 표가 "큰 그림 어디까지 왔나"의 SSOT다.** 비공식으로 흩어져 있던 "Stage0/3" 라벨을
> 대표님이 6-단계로 공식 정의 → 여기 박아 혼선 제거. 세부 작업 단위는 아래 §미완 트랙 절.
> ⚠️ 섀도우 트레이딩(paper 양성경로 가동)은 **Stage 1의 시작점**이지 "Stage1 완료 후 시작"이 아니다.
> 섀도우 성과→소액 실계좌는 Stage 2→3 경계(섀도우-퍼스트: 게이트=시점 아닌 성과 기준).

| Stage | 목표 | 핵심 작업 | 상태 |
|---|---|---|---|
| **0** | 결함 청산 (즉시·이번 주) | 점화차단 해제(#5/#3/#4/#6+M3)·M1 key_levels playbook-짝(provenance, 레벨 thesis 측정축 획득)·측정증거 3종(M5 DSR n_obs·M6 진입가·M7 비용basis)·M4 tier(시총 계약+sizer 배선)+M2 양봉 게이트·MINOR 드리프트(세션시각 7곳→market_session 수렴·임계 이중정의·kill_switch 절대경로+atomic) | ✅ **완료(2026-06-10)** — 커밋 `7be431f`·`bb9db62`·`0016442`·`2b1993e`·`9dff461`·`d9f2288`·`af67682`·`e73da02`·`65c966d`·`4a0728a`·`6caf62b`·`cb22c38`·`b314ec4`. deep-review ×3회(②③ raw 89건 전수 반증검증)·2775 passed |
| **1** | 국장 라이브 검증 (게이트 해소·~2주) | 상승장 attended **양성경로 셰이크아웃**(주문→체결→C3 합성스톱→build 실증)·Codex 6/11 gold 교차·장중 L3 probe 2종(KIS 지정가 세션수명·paper 미체결 가시성)→L3(reaper/cancel/reconcile) 완성→워치리스트 풀백 풀가동·VALUE_PULLBACK VP1–VP3(trade-inert)·M1 라이브 runner+verdict/tag 일일누적·frgnmem/VI 장중 probe | 🔜 **다음**(Codex 6/11 후 착수) |
| **2** | 측정→가중 첫 사이클 (1~2개월) | 누적 데이터 첫 promotion 판정(수정 DSR·size-aware 비용·≥2 disjoint cohort)→통과 신호만 family 가중=**랭킹이 처음으로 측정된 알파 기반**(진짜 변곡점)·C1b/C1c 양방향 제어(안전 방향만)·텔레그램 알림(B-2)·자동 브리핑(A-3)·DART/BOK 잔여 | ⏳ |
| **3** | 국장 prod 전환 | 소액 실계좌+working-order inquiry(paper 구조적 맹점 해소)+sidecar 영속+prod boot guard 검증+리스크 거버너 order-path 배선(AB-0003)·무인 운영시간 점진 확대 | ⏳ |
| **4** | 미장 통합 ("이식" 아닌 "파라미터화") | 4a probe-first(KIS 해외 TR/모의지원/시세요율 실측)·4b 시장 추상화(비용모델 패밀리·세션캘린더+DST·호가단위·universe provider·통화/환리스크 회계)·4c 측정-우선(US 신호 family 비우고 historical replay로 라이브 진입 없이 측정 먼저=측정 인프라 최대 레버리지)·4d 한국 밤 시간대=Stage2~3 무인 안전 성숙이 하드 선행 | ⏳ (US 아키타입 13건 archive 보존) |
| **5** | 세계최고 (통합 운영) | 교차시장 포트폴리오 리스크(CVaR/VaR·correlation·drawdown throttle을 KR+US 자본풀 배선)·레짐 기반 자본배분(measure-then-weight)·24h 운영(KR 주간+US 야간)·improvement_loop 승격 owner-승인 반자동·체결품질 실측→비용모델 자가보정 | ⏳ |

> Stage 0의 "세션시각 7곳 수렴"은 Stage 4 시장 추상화의 선행 정지작업이기도 하다(시장별 세션 캘린더로 갈리기 전 단일 SSOT 확보).

---

## ⚙️ 모든 작업 공통 의무 — Codex 교차검수 (2026-06-02 대표님 지침)

**아래 모든 작업 단위는 Codex 검수를 거치지 않으면 "완료"가 아니다.** Pro 쿼터는 널널하니
토큰 아끼지 말고 적극 쓴다. 상세 규칙 → `.claude/rules/workflow.md` "Codex/GPT 교차 호출".
- **메인 루프**: 코드/슬라이스 작성 → `mcp__codex__codex`(gpt-5.5, read-only, `xhigh`)로 적대적 검수 + 아이디어 수렴 → 채택/기각 1줄 근거 → pytest/ruff 검증. 설계 단계엔 GPT Pro 심층조사 동원.
- **서브에이전트**: spawn 시 프롬프트에 "막히거나 검수 필요하면 Codex를 read-only로 호출하라"를 **반드시** 깔고, output에 "Codex 사용 여부 + 채택/기각" 보고를 의무화.
- **맹신 금지**(원칙 A/E): Codex 지적도 실코드 1차대조 후 진짜만 채택.
- **Codex-optional 티어드 검증**(2026-06-09): scanner-side·focused = `deep-review` + 자체 narrow-verifier 자급. order-path·라이브 점화 = 가용한 가장 센 독립검증(Codex 가산, 영구 차단 아님). 상세 → `.claude/rules/internal_review.md`.

---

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

## 공통 / 대표님 결정 필요 (검토 보고서 §5)

- [ ] CandidateBrief seam 위치 → `common/contracts/` 확정 권고(A-3-1)
- [ ] EntryReadiness → 신규 enum ❌, 기존 `ActivationState+EntryAction+Archetype` derived view(중복 금지)
- [ ] replay/백테스트 인프라 → (a)신규 (b)V2 흡수 (c)외부도구 — V3에 replay 모듈 부재 (AB-0001 historical replay feed로 일부 해소, 잔여 검토)
- [ ] OpenAlice 통합 보고서 합본 여부(별도 Phase / 통합 / 일부 흡수)
- [ ] CRYPTO IMP-228/229/289 흡수(R-multiple 불변·position_reconstructor·EXTEND_ON_PROOF)

---

## Phase 6 — 실계좌 연결 (조회 only) ⏳ (= STAGE 3)

**목표:** 실계좌 잔고·포지션 조회. ENABLE_TRADING=false 유지. 소액 실거래는 이 Phase 완전 검증 후에만 검토.

**완료 기준:**
- prod env boot guard 검증 통과
- 실계좌 잔고·보유 포지션 조회 정상
- ENABLE_TRADING=false → 주문 코드 진입 불가 확인
- 대표님 결정 전까지 실주문 코드 실행 없음

### 할일

#### Prod Boot Guard 강화
- [ ] KIS_ENV=prod + ENABLE_TRADING=false → 조회만 허용 확인
- [ ] KIS_ENV=prod + ENABLE_TRADING=true + CONFIRM 없음 → 부팅 실패 확인
- [ ] prod env에서 v3_discord import 시도 → 차단 확인

#### 실계좌 조회
- [ ] `v3_trader/execution/quotation_client.py` — 잔고·포지션·주문 조회 (read-only)
- [ ] Dashboard에 실계좌 데이터 연동
- [ ] Telegram에 계좌 요약 알림

#### 테스트
- [ ] tests/unit/test_prod_boot_guard.py
- [ ] tests/integration/ — KIS 실계좌 조회 smoke test (CI 제외)

### 서브 에이전트
- **Security Threat Model** — 실계좌 연결 전 threat model 필수
- **Risk/Safety Reviewer** — prod boot guard 우회 경로 검토

### 고려사항·주의
- ⚠️ 소액 실거래 검토는 이 Phase 2주 이상 안정 운영 후에만
- ⚠️ prod env 파일은 절대 git commit 금지
- ⚠️ 대표님 결정 필요: 실거래 전환 시점 및 초기 포지션 크기 한도

---

## 아이디어 큐 (미확정 — Phase 미정)

> 구현 확정 전 대기 목록. 대표님과 논의 후 해당 Phase로 이동.

| 아이디어 | 근거 | 후보 Phase |
|---|---|---|
| missed_winner 피드백 루프 — activation_rate 자동 조정 | 지나친 hard block이 alpha를 차단할 가능성 | Phase 4+ |
| 옵션 플로우 데이터 소스 추가 | 대형주 방향성 선행 신호 | Phase 3+ |
| 외인·기관 쌍끌이 필터 (V2 kr_institutional_flow 참조) | V2에서 win rate 75% 확인된 신호 | Phase 1 specialist |
| Kelly 동적 fraction (V2 kelly_dynamic 참조) | 연속 손실 시 포지션 축소 자동화. full Kelly 금지·0.25 cap/drawdown-scaled(Codex) | → §Regime RG-G5 통합 |
| 섹터 로테이션 필터 (V2 kr_sector_rotation 참조) | 약세 섹터 종목 score 페널티 | Phase 1 family_score |
| OllamaAdvisor 뉴스 해석 — scout 상위 후보만 | Phase 1에서 전체 종목 LLM 금지 확정 | Phase 2~3 |
| RVOL candidate_type 정규화 계수 실데이터 보정 | rvol_band.py 계수 현재 1.0(identity) — EVENT/GAP vs SWING 구조적 RVOL 격차 보정에 실제 분포 필요. 추정 금지 | Phase 4 (paper 로그 누적 후) |
| 진짜 per-symbol RVOL 히스토리 (Q1-C) | cross-symbol percentile은 종목별 베이스라인 차이 미반영 | Phase 4 |
| 동적 atr_mult (실현 adverse-excursion-in-ATR percentile) | RiskSizer tier 배수를 closed-trade 결과 기반으로 동적화. **현재 closed-trade 데이터 0건 → cold-start 영구 fallback = dead code + 0데이터 fitting = 오버피팅.** Risk Reviewer 합의: defer 확정. 온라인화 시 tier당 N≥30 closed trade 미만이면 tier base fallback 게이트 필수 | → §Regime RG-G5 통합 (Phase 4) |
| 포트폴리오 gross-exposure 캡 | RiskSizer max_position_pct=20%는 종목당 한도일 뿐 — 5개 20% 포지션 = 100% 노출. _chk_liquidation_buffer는 call별 total equity 기준이라 누적 미반영. RiskEngine 레벨 집계 캡 필요 | → §Regime RG-M2 통합 (Phase 3~4) |
| RiskSizer 파라미터 env 와이어링 | risk_per_trade_pct/max_position_pct가 현재 dataclass 하드코딩 default. docstring은 "expose via env" 명시 — 미구현 | Phase 3 (main.py 배선 시) |
| PaperBroker 호가단위(tick) 반올림 | 체결가를 KR 호가단위로 스냅. tick 테이블이 가격대별 가변 + 제도 변경 이력 → 현재 추정 금지로 미적용. 권위 있는 현행 호가단위 테이블 확보 후 적용 | Phase 4+ |
| PaperBroker 적응형 슬리피지 | 고정 bps 대신 스프레드/RVOL 기반 동적 슬리피지. paper 체결 로그 누적 후 실제 분포로 보정 | Phase 4 (paper 로그 누적 후) |
| PositionManager 시간기반 기회비용 청산(time-stop) | INITIAL_RISK에서 예상 보유기간을 넘겨 TP1 미도달 시 리스크예산·자본이 묶임. 보유시간 초과 시 부분 디리스크/청산으로 자본회전율↑. **보유기간 분포는 paper 로그 없이는 추정 → defer.** 도입 시 candidate_type별(INTRADAY 짧게/SWING 길게) 호라이즌 + 청산은 리스크 라우팅이므로 Risk Reviewer 합의 필수 | Phase 4 (paper 로그 누적 후) |
| PaperBroker env 비용율 와이어링 | PaperBrokerParams(commission_rate_pct/tax_rate_pct/slippage_bps)가 dataclass default. env(PAPER_*) 배선 미구현 — RiskSizer와 동일 패턴 | Phase 3 (main.py 배선 시) |
| PositionManager env 와이어링 + ManageParams 범위검증 | ManageParams(tp1_r/tp1_fraction/tp2_r/tp2_fraction/trail_r) dataclass default. env 노출 시 __post_init__ 범위체크 필수(음수 fraction → 무한 HOLD). Risk Reviewer NIT-1 | Phase 3 (main.py 배선 시) |
| Watcher limit_price 호가단위 반올림 | QUEUE/PULLBACK_LIMIT의 pullback target은 raw 레벨값. KR 호가단위로 반올림 안 하면 KIS가 거부. PaperBroker tick 반올림과 동일 테이블 공유 | Phase 5 (KIS broker 배선 시) |
| Watcher pullback band(1%)·reclaim cap(1.5%) paper 검증 | WatcherParams.pullback_band_pct=1.0, reclaim_chase_cap_pct=1.5는 V2 직접 근거 없음(chase_cap 3%·buffer 0.5%만 V2). paper 체결 분포로 확정. Quant 검토 defer-to-paper | Phase 4 (paper 로그 누적 후) |
| Watcher/ActivationParams env-binding | WatcherParams·ActivationParams 모두 dataclass default. reader 없는 env 키 = dead config 회피로 미배선. 라이브 루프 배선 시 일괄 | Phase 5 |

---

## 결정 대기 (D-항목)

> 대표님 결정이 필요한 항목. 결정되면 해당 절 할일로 이동.
> ✅ 결정 완료분(archive): D-1(대시보드 포트 9101)·D-3(US 시장=STAGE 4 미장 통합 채택)·D-5 세율(증권거래세 0.20% A1 확정)·D-6(MAX_POSITION_SIZE_PCT 단위 정합 완료).

| # | 내용 | 관련 Phase |
|---|---|---|
| D-2 | 실거래 전환 시점 및 초기 포지션 크기 한도 | Phase 6 / STAGE 3 |
| D-4 | Ollama 모델 확정 (llama3 기본값) | Phase 2~3 |
| D-5′ | 위탁수수료율(브로커별) 권위값 — 증권거래세는 0.20% 확정, 수수료율만 잔여 | Phase 3~6 |

---

> 📦 **완료 작업 전체 기록** = [`docs/phases_archive.md`](docs/phases_archive.md)
> (Phase 0–5 · SCAN-1~9 · 게이트 0/트랙 A·B 완료분 · V2 포팅 매트릭스 · 권장 실행 순서 원본).
