# 워치리스트 thesis 상태머신 + 지지선 resting-limit 진입 — 구현 설계 (SSOT)

> 출처: 설계 워크플로우(`wl-restlimit-design`, 8 에이전트 grounded 탐색→합성→Codex 2회 적대검증, 2026-06-09).
> 본 문서 = **검증 findings 반영 후 정정본**(원본 합성 산출의 원칙-A 오기·원칙-G 위반·안전 CRITICAL 전부 수정 반영).
> 카탈로그(`watchlist_scalein_design_catalog.md`)의 Phase C(센터피스)+Phase B(resting-limit) 묶음의 구현 설계.

## 0. 검증으로 확정된 핵심 사실 (file:line)

- **resting-limit = 순수 배선 갭**(primitive 다 있음): `submit_buy(symbol, qty, *, order_type, limit_price)`+LIMIT `ORD_UNPR`(`kis_order_client.py:111-135`)·`cancel`(`:154`); OSM `register(limit_price)`(`order_state_machine.py:255-261`); PaperBroker LIMIT 즉시체결(`paper_broker.py:139-148`, ⚠️resting/미체결 시뮬 불가); exit가 working-BUY에 defer(`order_loop.py:849-854`); **`_build_position_on_fill`(`:1218-1367`)는 order-type-agnostic** — `side is Side.BUY` & `cum_filled_qty>0`면 첫 체결주에 build+합성스톱 무장(MARKET/LIMIT 무관).
- **현재 갭**: `order_loop.py:1729-1734` — `trigger is not IMMEDIATE`면 `no_submit` 반환(PULLBACK_LIMIT 관측만, 시장가만 제출).
- **durable store 패턴**(정정): `v3_trader/runtime/position_store.py` — `_SCHEMA_VERSION=3`, 루트필드 `"version"`(❌`schema_version` 아님), frozen dataclass+명시 to_dict/from_dict+`atomic_json.write_json`(tmp+os.replace), load: 부재→empty(cold), 손상/version불일치→`StateStoreError` fail-loud, additive→`.get(default)`(peak_equity_krw 패턴).
- **ranker는 family_scores 랭킹 제외**(`candidate_ranker.py:28,37,74`) = scout_score만 정렬 → thesis가 랭크에 영향 주면 measure-before-weight.

## 1. 불변식 (이 묶음이 절대 안 깨는 것)

1. **원칙 G**: thesis state(WATCHING/READY/days_tracked)는 forward 증명(≥2 disjoint cohort, improvement_loop probation) 전까지 **랭킹·emission·진입에 0 영향**. 순수 관찰/측정 태그(후보 선정 *후* 기록). → 회귀테스트: thesis store 채워도 ranker 출력 byte-동일.
2. thesis 폐기 ≠ 강제매도. 트레이더는 thesis 파일을 **안 읽음**(관리 포지션은 position_store 독립).
3. 프로세스 경계: thesis store는 **scanner-private**(트레이더 미read), discord↔trader 직접 import 금지.
4. resting-limit은 **단일 첫진입**(scale-in 아님). 보유심볼 skip_submit이 add-to-loser 차단.
5. 합성스톱 raise-only·EXIT 무게이트·long-only·합성스톱=트리거(가격플로어 아님) 그대로.

## 2. PART 1 — 워치리스트 thesis 레이어 (scanner-side, trade-inert)

### 2.1 데이터 모델 — `v3_discord/scanner/thesis_store.py` (신규)
position_store 3-layer 패턴 동형. 루트필드 `"version"`, `_THESIS_SCHEMA_VERSION=1`(candidate.v1·position_store v3와 독립).

```python
@dataclass(frozen=True)
class ThesisScorePoint:
    trading_date: str            # 스캔 trading_date (created_at 아님)
    observed_at_utc: str         # 측정 look-ahead 게이트용 (created_at_utc)
    scan_mode: str
    rank: int
    context_score: float
    intraday_potential_score: float
    engine_votes_summary: tuple[str, ...]

@dataclass(frozen=True)
class ThesisRecord:
    symbol: str
    first_seen: str              # ISO date, 1회 set 후 불변
    first_seen_at_utc: str       # 측정 look-ahead 앵커 (불변)
    last_seen: str
    seen_trading_dates: tuple[str, ...]   # ← days_tracked = len(set(...)) (idempotent: lost-update/재스캔 안전)
    state: str                   # WATCHING|READY|RETIRED (enum 검증)
    thesis_text: str             # 템플릿(archetype+key_levels+days), LLM 없음·날조 없음
    score_history: tuple[ThesisScorePoint, ...]  # append-only, _MAX_SCORE_HISTORY cap
    last_updated_utc: str

    @property
    def days_tracked(self) -> int:
        return len(set(self.seen_trading_dates))
```

**정정 반영**: ①`days_tracked`를 저장값 increment 대신 `seen_trading_dates` set에서 파생 → 동시 same-day 스캔 lost-update에도 idempotent(퀀트 MAJOR-5). ②`first_seen_at_utc`/`observed_at_utc` 영속 → thesis-cohort 측정 look-ahead 게이트(퀀트 MAJOR-6).

**(역)직렬화·load**: 명시 to_dict/from_dict, from_dict 불변식 재검증→`ThesisStoreError`. 부재→empty dict(cold), 손상/version불일치→raise. additive→`.get(default)`. atomic write_json.

**위치(정정, 퀀트 MINOR)**: **scanner-private**(트레이더 미read) — discord 소유 state dir. shared/candidates 외 두번째 트레이더 경계 신설 금지. (보관 위치는 구현 시 discord state dir 실측 후 확정.)

**동시성(퀀트 MAJOR-5)**: 같은 날 PREMARKET+INTRADAY+CLOSE_REVIEW가 1파일 read-modify-write → atomic-rename만으론 lost-update. → `seen_trading_dates` set 파생(idempotent) + 스캔 직렬화(단일 writer) 또는 lock/CAS. MVP는 set-파생 idempotency로 day/score 손실 방어 + 직렬 스캔 가정 문서화.

### 2.2 상태머신 WATCHING→READY→RETIRED
stateless per-tick ActivationEngine 위 scanner-side 오버레이.

| From | To | 조건 |
|---|---|---|
| (none) | WATCHING | ranked 첫 등장 → first_seen 설정 |
| WATCHING | WATCHING | 새 trading_date 재등장 → seen_trading_dates 추가, score point append |
| WATCHING | READY | `days_tracked≥READY_MIN_DAYS` ∧ 차트성숙 태그(pullback/support-hold/squeeze-fire) — **label only, 진입신호 아님(원칙 G)** |
| any | RETIRED | `today−last_seen>STALE_DAYS` ∨ risk_flags 하드부정(DISCLOSURE_BLOCK/halt) |
| RETIRED | (prune) | RETENTION_DAYS 후 pruning(파일 무한성장 방지) |

cross-day carryover: `_update_thesis_tracking`이 prior load+today ranked merge → 어제 WATCHING 자동 이월.

### 2.3 배선(W3)
`scan_orchestrator.run_scan()` `write_candidate_file` **반환 후** `_update_thesis_tracking` 호출. try/except fail-soft(thesis 실패가 후보생산 abort 금지, `market_breadth_failed` 패턴). 후보파일=SSOT, thesis=파생(crash-window self-heal). **랭킹/emission에 미반영**(원칙 G).

### 2.4 thesis_text
candidate 필드(archetype+key_levels.support+성숙태그)로 결정론 템플릿. 부재 세그먼트 omit(honest-None). LLM·날조 없음.

## 3. PART 2 — resting-limit 진입 (order-path, 게이트)

### 3.1 갭·수정
`order_loop.py:1729-1734` no_submit → `_submit_limit_buy` 라우팅. sizing/risk/decide 블록을 IMMEDIATE·PULLBACK_LIMIT 공유, 최종 submit만 action별 fork(시장가→`_submit_market_buy`, ENTER_LIMIT_PULLBACK→`_submit_limit_buy`).

### 3.2 `_submit_limit_buy` (`_submit_market_buy` 동형, 순서 load-bearing)
1. order_id 생성 2. `osm.register(order_type=LIMIT, limit_price=decision.limit_price)` 3. `osm.submit` 4. `sidecar.register_intent` 5. **`ledger.open_buys[symbol]=OpenBuyIntent(stop=decision.stop_loss)` (broker 호출 *전*, Fix D·MAX_POSITIONS 슬롯, 안전 MAJOR-4)** 6. `submit_buy(order_type=LIMIT, limit_price=)` 7. ack→acknowledge+attach_ack 8. KisApiError→mark_unknown+alert(BLOCKING).

### 3.3 체결→포지션 (신규코드 0)
reconcile→`_build_position_on_fill`(order-type-agnostic)→첫 체결주 build+합성스톱 무장. 부분체결 `_grow_position`. **체결가=OSM 실체결**(`decision.limit_price` 아님).

### 3.4 안전 CRITICAL 수정 (L1/L2 선결, 검증 필수)
- 🟥 **CRITICAL-1**: 스톱을 **limit_price 기준** 사이징(snapshot.price 아님) + pre-submit 하드블록 `decision.limit_price > decision.stop_loss`(아니면 제출 안 함). limit 체결가가 스톱 아래면 build 거절→naked 방지. 테스트: stop이 limit·price 사이.
- 🟥 **CRITICAL-2**: resting-LIMIT **첫 부분체결 즉시 잔량 request_cancel**(추가체결 정지) → cancel terminal 후에만 deferred 보호SELL 허용. breached 스톱 무한defer 방지.
- 🟥 **CRITICAL-3 / L3 BLOCKED**: reaper는 `request_cancel`(→PENDING_CANCEL)만, reconcile이 실 ODNO로 confirm_cancel 구동(로컬 단축 CANCELLED 금지=부분체결 drop). **2 라이브 probe 선결**.
- 🟧 **MAJOR-5**: cancel-failure는 submit-UNKNOWN과 별개 — cancel raise 시 주문 "still-working" 유지(exit defer 유지), cancelled 가정 금지.
- 🟧 **MAJOR-7**: L2 리팩토링 전 시장가 진입 회귀스위트 핀(ENTER_NOW/SMALL·KisApiError→UNKNOWN·MAX_POSITIONS·dedup), diff /codex-safety.
- 🟧 **reaper 재무장 루프**: reaped 후 watcher가 같은 band서 즉시 재제출 → per-symbol reap cooldown/suppression(price band 이탈 또는 N틱까지 재제출 금지).
- 🟨 **MINOR-8**: limit_price KR 호가단위 반올림 후 스톱 재검(int() truncation).

### 3.5 라이브 probe (원칙 A, L3 BLOCKED)
- **PROBE #1**: KIS paper 지정가 세션수명(마감 자동소멸 vs 익일 carry-over) — repo 사실 0, 추정 금지.
- **PROBE #2**: paper reconcile이 미체결 working-LIMIT 가시 여부(봇 cancel 가능 vs operator-cancel only).
- PaperBroker는 resting/미체결/expiry 시뮬 불가(즉시 full fill) → OSM+reconciler 단위테스트가 유일 pre-prod 커버.

## 4. PART 3 — thesis-cohort 측정 (measure-first)
reject_tracker substrate 재사용(forward 룩어헤드 게이트·is_missed net-of-cost·dual gate). 신규: `ThesisCohort`(first_seen 앵커·N 거래일 윈도우)·`thesis_maturation_verdict`·`thesis_tag_lift`·cohort DSR/purged-PBO. **look-ahead(퀀트 MAJOR-6)**: first_seen_at_utc+observed_at_utc 영속·tag_verdict dual gate(created_at_utc<09:00 KST ∧ scan-date==trading_date) verbatim·intraday continuation을 same-day EOD high로 채점 금지. small-T DSR caveat·≥2 disjoint cohort probation·F2 held-out split. family 비움 유지.

**M1 신규 피처(대표님 채택 2026-06-09, 설계 시 반영 시작)=thesis_velocity**: W2 score_history에 이미 쌓이는 일별 (rank, context_score) 궤적의 **추세**(rank 상승/score 개선 = "익어가는" 종목). 새 데이터소스 0(W2 산출물만)·forward-testable. M1이 측정할 가설=*상승 궤적 thesis가 평탄/악화 thesis보다 forward edge가 높은가*. ⚠️원칙 G: family 비움 유지·측정 substrate로만(증명 전 랭킹/진입 0영향). look-ahead 동일 게이트(궤적은 observed_at_utc 순서 과거 관측만, 미래 점 혼입 금지). 산출=회귀 기울기 or 단순 monotone-improve 카운트(M1 설계 시 확정).

### 검수 후속 (deep-review 하니스, 2026-06-09) — W2/W3 강화감사 반영 + M1/NXT 선결과제
강화 self-review(6 렌즈 find→refute, `.claude/workflows/deep-review.js`)가 W2/W3에서 적발·수정/연기:
- **수정(W2)**: ①RETIRED→READY 1-day 점프(block-risk 롤오프 후 즉시 READY) → **RETIRED는 WATCHING으로만 부활**(재성숙 cool-down, 임팩트 종목 READY 코호트 오염 차단) ②score_history insertion-order/backfill 시 최신 drop → **observed_at_utc sort-on-insert**(M1이 정렬 없이 위치 읽기 안전·"most recent" 계약 정직화) ③build_thesis_text nan/inf → `math.isfinite` 가드.
- **🔴 M1/NXT slice B 선결(연기, 미해결)**: score_history upsert 키가 legacy 3값 `scan_mode`인데, **NXT_AFTER→"CLOSE"·NXT_PRE→"PREMARKET"로 fold**(scan_profile.py)된다. NXT slice B가 NXT_AFTER runnable로 만드는 순간, 같은날 NXT_AFTER와 CLOSE_REVIEW가 동일 `(date,"CLOSE")` 키로 **서로 score point를 덮어씀**(reject_tracker는 scan_profile로 구분해 회피). 오늘은 NXT runnable=False라 latent. **NXT slice B 또는 M1 착수 전 ScorePoint에 scan_profile 추가 + upsert 키 교체 필수**(지금은 소비자(M1)·NXT 둘 다 없어 원칙 D dangling 회피로 연기).
- **별도 fix(candidate 스키마)**: `_opt_price`가 NaN/inf 통과(NaN<=0·inf<=0 둘 다 False) → support에 비유한값 허용. 라이브 producer는 전부 `>0` 가드라 도달 불가지만 스키마 robustness 갭 = 별도 수정 트랙.
- **M1 선결 완료**: ScorePoint에 `scan_profile` 추가 + upsert 키 `(trading_date, scan_profile or scan_mode)` (NXT_AFTER↔CLOSE_REVIEW 비충돌). 위 🔴 해소.

### M1 measurement core (구현, 2026-06-09) — `v3_discord/scanner/thesis_cohort.py` (pure·trade-inert)
구현: `thesis_forward_outcome`(N일 forward·net-of-cost hit via VerdictParams.is_missed)·`compute_thesis_velocity`(per-day rank monotone-improve fraction)·`compute_maturation_lift`(상태/velocity 버킷 hit-rate vs overall lift+binomial p+BHY q+caveats). reject_tracker substrate(compute_eod·VerdictParams)·common/quant(binomial_sf_ge·bhy_qvalues) 재사용. deep-review(29 에이전트) 검증 — **실 MAJOR look-ahead 적발·수정**.
- **★ 측정 anchor 결정(deep-review 적발 후 확정)**: forward 앵커 = **record `last_seen`**(스냅샷 시점), NOT first_seen. 피처(state/velocity/days_tracked)는 last_seen서 확정되므로 forward 윈도우가 last_seen 이후여야 피처가 윈도우 밖(누수 불가). first_seen 앵커면 velocity가 forward 윈도우 안 관측을 읽어 'rising' 버킷 순환 부풀림 = MAJOR-6. **설계 §4 "first_seen 앵커"는 cohort 그룹핑 축**(별개), forward 측정 앵커는 last_seen. velocity는 score_history(전부 ≤ last_seen)서만 산출 → 구조적 clean.
- **연기(데이터 누적 후)**: 라이브 forward-bar runner(dual gate+_forward_session_complete fetch)·cohort DSR/purged-PBO·≥2 disjoint cohort probation·F2 held-out — small-T no-op라 `run_overfitting_analysis`/`improvement_loop` 재사용해 데이터 쌓인 후 배선(원칙 D). 잔여 NIT(session date 중복 dedup·legacy ""profile transient 2점·malformed-date fail-loud)=caller계약/transient/fail-loud-수용.

## 5. 슬라이스 (scanner-side 안전 먼저 → order-path 게이트)
| # | 슬라이스 | order-path | 게이트 |
|---|---|---|---|
| W1 | ThesisRecord·ScorePoint·WatchlistStore(frozen·to/from_dict·versioned atomic·fail-loud) | ✗ | 저위험 |
| W2 | 상태머신 transitions·dedup-by-date·retention·thesis_text | ✗ | /codex-quant(look-ahead·label-only) |
| W3 | scan_orchestrator 배선 fail-soft·trader↛thesis guard | ✗ | /gpt-structure(경계) |
| M1 | thesis-cohort 측정 substrate | ✗ trade-inert | /codex-quant(MAJOR-6 게이트) |
| L1 | _submit_limit_buy + 단위테스트 | ✓ | /codex-safety 필수 |
| L2 | PULLBACK 라우팅·sizing on limit_price·CRITICAL-1 수정 | ✓ | /codex-safety+redteam, MAJOR-7 회귀핀 |
| L3 | _reap_stale_limits·CRITICAL-2/-3·cooldown | ✓ | **2 라이브 probe BLOCKED** |

순서: W1→W2→W3→M1(전부 trade-inert) → L1→L2(attended+검증+셰이크아웃) → L3(probe 후).

## 6. 이 묶음이 안 하는 것 (명시)
멀티트랜치 scale-in(Phase D, 게이트)·50% 집중·cash-pool enforcement·thesis→trade 가중(원칙 G, 증명 후)·트레이더-side thesis reader(경계, 후속).
