# STOCKBOT V3 — 전체 현황 보고 (2026-10-14 14:3x KST)

> 정민님 요청: "전체 진행상황, 최종 목표 형태, 구현된 것, 남은 것, 매매 논리·전략·시나리오·진입·포지션 관리, 보완점, 실거래 연결, 데드코드·불필요·복잡한 코드 정리 방안 — 추측 없이 팩트로".
> 작성 = 이 세션(읽기 전용). 근거는 줄마다 `파일:줄` 또는 명령 결과. 실행한 것 = 문서 직독, git 읽기, 운영 DB 읽기 전용(`mode=ro&immutable=1`), 데스크 조회 API GET, 예약 작업·프로세스 목록 조회. **cargo·테스트·env·실주문은 하나도 실행하지 않았다.** 에이전트 4개(레거시·Rust 복잡도·실거래 경로·재구조화 진척)의 읽기 전용 조사는 §7·§6 에 "에이전트 조사(표본 확인)" 표지로 싣는다.

## 0. 먼저 — 지금 "코드"는 네 가지가 공존한다

| 라벨 | 위치 | 커밋 | 뜻 |
|---|---|---|---|
| **① 설치본(가동했던 코드)** | `C:/stock/src`, `C:/stock/deploy/release-bundle-521799c5.json` `git_commit` | **521799c55** (2026-10-12 05:39) | 10-12 설치 → Shadow 가 10-13 22:31 까지 돌린 코드 |
| **② 본 트리** | `C:/Users/ddolm/orca/stockbot-v3` (s2a-stockbot) | c204e3a6d(조사 시작) → 2a826bd91(14:40, 리드 세션이 STAGE-BOUNDARIES 등 문서 커밋 중) | 문서(STATUS·PLAN·STAGE-BOUNDARIES·리드 노트)는 최신이지만 **코드(`rust/`)는 10-13 04:26 a64cbb366 그대로 = ③보다 1,157 커밋 뒤**(`git rev-list --count s2a-stockbot..wk/33-tonight-base` = 1157, 역방향 174 = 문서 커밋) |
| **③ 통합 머리(미빌드)** | `C:/t/6e-int` (wk/33-tonight-base) | **e4c98691d** (2026-10-14 14:12) | 10-13 밤 작업 전부 + 10-14 재구조화(stock-judge·features·reasons·filings)가 들어간 트리. **한 번도 빌드·시험되지 않음** |
| ④ 작업 브랜치 | wk/de-judge · wk/84-desk · wk/8f-codemap · wk/5a-report · wk/af-intraday 등 | 각자 | ③에 아직 안 들어간 작업 |

이 보고서에서 "현재 코드" = ③, "가동 실적" = ①. 둘을 섞지 않는다. CODEMAP(`plan/impl/TRADING-PIPELINE-CODEMAP.md`)의 판정은 10-13 저녁 rel/20261013(ada257c59, 설치 후보였으나 미설치) 기준이고 §7~§14·§17 만 10-14 재대조됐다.

## 1. 최종 목표 형태 (정본에 적힌 그대로)

### 1-1. 사업 목표
- 작은 시드의 공격적 복리, **주 10–30 %**(정민님 10-13, `plan/impl/TRADING-PIPELINE.md` §0-1). 롱 전용, KR·US 같은 깊이, 계좌는 시장별 완전 독립(KR KRW · US USD).
- 수익 엔진 5가지(같은 문서 §0-2): 고르기(셋업 31쌍·순위·섹터 열기) → 자리(존에서만, X·H 를 진입 전 고정) → 크기(위험 예산만, 종목당 30 %) → 키우기(존 돌파마다 시나리오 재생성·불타기, 손절 계단식 상향) → 잘라내기(X/H 에서 짧게, 보유 시간 청산·고정 익절 없음).
- 성공 판정은 Shadow·모의 실측(정민님 "백테스트는 못 믿겠다"). 일봉 백테스트 = 검색식 선정력(S1)만.

### 1-2. 플랫폼 완성 정의 = PLATFORM-100 (`PLAN.md` §0-1)
10 CONTRACT FREEZE ✅ → 20 PURE KERNEL ✅ → 30 STRATEGY PLUG-IN ✅(1차) → 40 LIFECYCLE → 50 DATA PLANE → 60 HUMAN/OPS → 70 VALIDATION → 80 SHADOW REALISM → 90 FAULT/SOAK → 95 LEGACY RETIRE → **100 = SHADOW_COMPLETE + LIVE_READY_DRY** (`verify_platform_100` green). 100 이후에만 `[L]` 실거래 승격·`[R]` 알파 연구.

### 1-3. 매매 파이프라인 최종 형태 = `plan/impl/TRADING-PIPELINE.md` v1 (10-13) 16단계
데이터 → 유니버스 → 발굴 → 셋업 → 레벨·존 → 맥락 → 시나리오(E·X·H·다리) → 점수·등급·배분 → 진입 트리거 → 사이징 → 사전검사·주문 → 보유 관리(존마다 시나리오 재생성) → 청산 → 킬·복구 → 데스크 → 측정. 상세는 §4.

### 1-4. 구조 최종 형태 = 10-14 단순화(정민님 07:4x·08:1x 전권 위임)
`docs/research/2026-10-14-architecture-simplification.md` §2 + `plan/impl/STAGE-BOUNDARIES.md` §1:
```
stock-reasons  사유 코드 정본(TOML → Rust enum + 데스크 사전)
stock-features 특징 층(레지스트리·텐서·as-of·DAG·술어 열) — 검색식·점수·셋업 = 텐서 위 쿼리
stock-judge    판단 층(상태×사건 전이표 + 해석기 + 규칙 행렬) — manage/plan/runner 의 손 전이를 표로
stock-host     스케줄러·입출력·영속만
```
- 원칙: 단계(발견→후보→시나리오→진입→포지션→청산)는 서로 import 하지 않음, 판단 층과 특징 층은 술어 표로만 만남, 같은 계산 두 번째 구현 금지, 대체한 옛 코드는 같은 작업에서 삭제, **대응 없는 옛 코드는 지우지 않음**(기능 보존 대응표).
- 마지막 빌드 한 번 → 실거래일 재생 비교(태그 `pre-restructure-20261014` = 96f3731d4 vs 새 구조, 행 단위, 설명 안 되는 차이 0) → 리허설 → 설치.

## 2. 지금까지 구현된 것 (사실)

### 2-1. 구조·프로세스 (설치본 ① 기준, `ARCHITECTURE.md` §2)
- Rust 감독 스택 `stockctl start`: `stock-runtime`(판단) · `stock-execd`(집행·장부·브로커 키 단독) · `stock-surface`(read model, 127.0.0.1:9120) · `stock-stream`(KIS WS + REST 수집기) · `stock-broker-view`(토스 GET 전용). 구 Python 러너·루프·주문·데스크(9101)·토스 폴러·KIS 차트 스트림은 **삭제됨**(STR-25, `stockbot/shared/legacy_retirement.py` RETIRED_MODULES 로 import 거부).
- Python = one-shot 데이터 잡(예약 작업 → `C:/stock/bin/*.cmd` → `scripts/ops/data_jobs/*.py`, `stockbot_io.jobs.*`)과 `desk_sections` 수집기만.
- 데스크 = Svelte 5 + TS(`ui/desk/`), `stock-surface` 가 서빙. ③ 기준 조회 라우트 65개(`grep -rhoE '"/api/v1/...' rust/stock-surface/src rust/stock-host/src | sort -u | wc -l` = 65).

### 2-2. Rust 코드 규모 (③ 통합 머리 e4c98691d 실측, `find rust/*/src -name '*.rs' | xargs wc -l`)

| crate | src 줄 | tests/ 줄 | 역할 |
|---|---|---|---|
| **stock-host** | **293,622** | 143,956 | 러너 조립·composition(manage 12,566 · runner 14,021 · plan 6,205 · derive 5,183 · scan 4,424) — **전체 src 의 49 %** |
| stock-data | 54,738 | 34,066 | 순수 커널(지표·구조·달력·틱·비용) |
| stock-analysis | 35,754 | 9,601 | 종목분석·리포트·밸류에이션 |
| stock-stream | 33,684 | 11,303 | 수집기(KIS WS/REST·순위·VI·호가·NXT) |
| stock-strategy | 30,778 | 28,760 | 패키지 컴파일러·레지스트리·가드 언어·점수 |
| stock-runtime | 27,287 | 21,520 | 판단 프로세스 |
| stock-execution | 17,459 | 20,074 | 주문 FSM·preflight·reconcile |
| stock-domain | 16,924 | 17,978 | 계약 타입·FSM 전이표·DDL |
| stock-position | 14,219 | 13,536 | 포지션 reducer(표 같은 상태 기계) |
| stock-migrate | 11,735 | 6,185 | runtime.sqlite 세대 이전 |
| stock-py | 10,360 | 0 | PyO3 `stockcore` 휠 |
| stock-lake | 10,257 | 8,994 | Parquet lake |
| stock-broker-kis | 7,759 | 0 | KIS 모의 주문 TR·프로브 |
| **stock-features** | **7,408** | 0 | 10-14 특징 층(새) |
| stock-provider · broker-view · surface · feed · symbol · ipc | 6,657 · 6,457 · 4,488 · 3,162 · 2,702 · 2,005 | | |
| **stock-judge** | **4,233** | 3,770 | 10-14 판단 층(새, 14 모듈) |
| stock-filings | 1,391 | 0 | DART 문서·IR 공시(새) |
| **stock-reasons** | **672** | 372 | 사유 코드 정본(새) + `registry/*.toml` 29개, `[[` 항목 2,467 |
| **합계** | **≈603,800** | **≈334,700** | `#[test]` 6,536 · crate 23 |

- 새 crate 배선 상태(③): stock-judge 를 쓰는 host 파일 19 · stock-features 17 · **stock-reasons 는 host/surface 통틀어 1 파일, 전 crate 합쳐 5**(레지스트리 `code =` 1,825 는 있고 소비는 거의 없음). `strategies/features/registry.toml` 은 ③에 아직 없음. 판단 표 `strategies/judge/*.toml` 17개(251행)는 wk/de-judge 에 있음.
- 단순화 제안서가 잰 기준선(bc020e2e5, 10-14 아침): manage.rs 14,753 → ③ 12,566(−2,187), runner.rs 13,870 → 14,021(+151). 즉 **de 의 표 이관은 manage 에서 시작됐고 runner 는 아직 줄지 않았다.**

### 2-3. 전략 패키지 (`strategies/packages/`)
- ③: S03S · S04 · S04R · S06 · S07 · S08 · S09 · S10 · S11 · ACC_HIDDEN_GEM = 10 디렉터리. 판: S04 1.0.0~**1.6.2**, S03S 1.0.0~1.2.1, S11 1.0.0(장중 모멘텀, 새).
- ② 본 트리: S04 최신 1.5.1, S11 없음(1,157 커밋 차이의 한 예).
- ① 설치본 활성 세트(`scripts/ops/deploy/deploy-20261006.ps1:221` @521799c55): S04 1.5.1 · S04R 1.0.0 · S03S 1.0.0 · S06 1.0.0 · S07/S08 1.0.0 · S09 1.0.0 · S10 1.0.1. 열린 lot 4개의 패키지 핀이 이것과 일치(§2-5).
- 설치 때 전환 예정(리드 노트 6e §2): S04 1.6.2 · S04R 1.1.1 · S03S 1.2.1 · S07/S08/S10 1.1.1 · S06/S09 1.2.0(D1 warmup 260→60·W1 20→12), S04 1.0.0–1.3.0 퇴역(PACKAGE_RETIRED). ACC_HIDDEN_GEM 은 10-06 Shadow 에서 뺌(STRATEGY §7-2) — 디렉터리는 남아 있음.

### 2-4. 데이터·운영 (10-14 14:1x 실측)
- 예약 작업 `\STOCK\` 117개 + 루트 `STOCK Rust runner`(Ready, 실행 중 아님). 실행 중 4: Collector standalone · Broker view standalone · Data analysis_requests · Data desk_sections. 꺼짐(Disabled): Brief 9 · Sem 4 · outlook_summaries · **runner_inputs disclosures_kr/us** · kr_status_hot · Deploy tiered tape · OneOff 9.
- 프로세스: stock-surface 669 MB · stock-stream 210 MB · stock-broker-view 26 MB · python 잡 다수(각 ≤101 MB) · ollama 62 MB. **stock-runtime·stock-execd 없음.**
- `/api/v1/stack/health`: stockctl NOT_RUNNING, runtime/execd/stream/broker-view EXITED, age 56,751,507 ms(≈15.8 h, 10-13 22:31 정지와 일치).
- `/api/v1/runtime/system` 경보: `sla:HOST_STEP_P99_NS observed=177,620,800 budget=25,000,000`(p99 177.6 ms vs 예산 25 ms), count 4,994 — **러너 틱 지연이 예산을 7배 넘긴 채 쌓여 있었다.**
- 디스크 C: 953 GB 중 82 GB 여유(92 % 사용) · `rust/target` 20 GB · RAM 여유 6.9 / 31.3 GB · worktree 37 · `wk/*` 브랜치 158(전체 201) · 본 트리 미커밋 = 수정 3(`env/kis-paper.env.example`·`plan/OPS.md`·`scripts/mem_watch.ps1`) + 미추적 3(`US/`·`ui/node_modules/`·`docs/research/2026-10-08-stage1-readiness.md`).

### 2-5. Shadow 가동 실적 (`C:/stock/state/runtime.sqlite`·`execution.sqlite` 읽기 전용, 10-14 14:2x)

| 항목 | 값 | 비고 |
|---|---|---|
| 계좌 KR-SHADOW-1 | opening 20,000,000 KRW · cash 15,705,254 · deployed 4,294,100 · fee 646 · realized 0 | `execution_accounts` 열 = account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw, deployed_raw, open_fee_basis_raw, accrued_fee_raw, realized_pnl_raw, revision |
| 계좌 US-SHADOW-1 | $15,000.00(scale 4) · lot 0 | US 진입 0 |
| 후보 `candidate_record` | **3,302**(2026-09-28 10:29 ~ 10-13 20:30) = CLOSED 1,936 · SCENARIO_READY 1,266 · OBSERVING 100 | |
| 주문 `orders` | **8 = BUY FILLED 4 · BUY REJECTED 4**(000815·030000·067290·103140, 사유 열 없음) | 전부 10-13 14:49 한 틱 |
| 체결 `fills` | 4 (전부 KR-SHADOW-1, 매도 0) | 005830 S06 C1_HOLY_GRAIL_T5 7주@197,200 · 011780 S09 D3 6주@115,000 · 048410 S04R B2_FLIP_RETEST_T4 250주@6,380 · 090430 S03S D2_CONFLUENCE_ZONE_T4 5주@133,300 |
| 열린 lot | 4(위와 같음) · **매도 체결 0** · `position_state` 8행 = 열린 4 + 진입 주문이 거절된 4(000815·030000·067290·103140, lot 핀만 남음) | `open_positions` 4 |
| 거절 4건 사유 | `execution_events` PreflightDenied: 000815 = **QUOTE_STALE**(호가 56.2 s, 허용 30 s) · 103140 = **SESSION_CLOSED**(15:30 KST 관측) · 030000·067290 미확인 | 사유는 orders 표가 아니라 `execution_events` 에 JSON 으로 있음 |
| **no-trade 원장** `no_trade_record`/`no_trade_reason` | **55,153행**(09-28 12:00 ~ 10-13 22:31), 전부 POLICY_COUNTERFACTUAL · 품질 HEALTHY 49,822·STALE 5,070·MISSING 257 | 왜 안 샀나의 1차 출처 |
| why_not 분포(전 기간) | **SAFETY_DENY 52,317(95 %)** · DATA_NOT_READY 2,145 · ENTRY_NOT_TRIGGERED 568 · THESIS_INVALIDATED 86 · CAPITAL_DENY 20 · EXPIRED 9 · FAMILY_MISMATCH 8 | |
| 10-13 하루만 | SAFETY_DENY **52,313**(후보 59개, 09~15시 매시간 7,2xx~9,6xx 행 — 틱마다 재기록) · 표본 3,000 의 detail 전부 **`TRUTH_LAPSED: broker truth of <종목> is not MATCHED and valid at …`** · DATA_NOT_READY 507 · ENTRY_NOT_TRIGGERED 120 · THESIS_INVALIDATED 82 · CAPITAL_DENY 20 | 10-13 러너는 하루 종일 59 후보의 신규 위험을 "브로커 truth 미대조"로 거부했다 |
| would-submit | 4(`TTTC0012U` KRX order-cash 본문, mode SHADOW, 실전송 0) | `execution_would_submits` |
| 모의 전송 | 0 (`execution_broker_submits` 0) | `[[paper]]` 미선언 |
| kill | KR-SHADOW-1 inactive(0), 마지막 = 데스크 HUMAN_COMMAND | |

- **창 주의**: 지금 DB 는 10-12 설치(세대 10→21 이전) 뒤 상태다. 09-29 컷오버 ~ 10-12 의 Shadow 결과는 `C:\stock\backup\pre-deploy-20261012b` 에만 있고 이 보고서에서 확인하지 않았다. 10-12 "급등 13종목 중 러너 매수 0"(메모리)은 그 구간 실측.
- 결론: **설치본에서 Shadow 는 후보 3,302건을 만들고 진입 4건·청산 0건**. 승률·R 을 말할 표본이 없다.

### 2-6. 완료 이력(큰 덩어리만, `CHANGELOG.md` 헤더)
09-14 문서 재편 → 09-15 코드 트리 개편·규칙 정합·서킷·채점·자본 → 09-19/20 정답지 v2·Brain 골격·언어/도구 확정(IN-0011) → 09-20/21 S8 A(계약)·B(순수 커널)·C(패키지 컴파일러) → 09-22~25 Shadow 러너 조립 → 09-26~28 컷오버·구 데스크 퇴역·lake 전환 → 10-03~05 오픈데이터·존·Rust 이관 1차 → 10-06 보유 시간 없는 구조 관리(SWING_PM_V4) → 10-08/09 호가 10단·예탁원·관계 데이터 → 10-11 셋업 카탈로그 22종(STR-31) → 10-12 결정 c·설치 521799c55 → 10-13 TRADING-PIPELINE 정본·CODEMAP 대조·정민님 결정 ①~⑫ → 10-14 구조 단순화 착수.

## 3. 남은 것 (두 층)

### 3-1. 층 A — 10-14 재구조화 마지막 빌드까지 (`STAGE-BOUNDARIES.md` §8 · `6e-lead.md` §2-9)
1. 세 영역 구현 완료 + 기능 보존 대응표 전 줄 처리 — de(판단 층: D1–D10·A1–A15·I1–I4·S7-7·NXT·US 사다리를 표의 행으로, manage/plan/runner 손 전이 삭제) · 8f(특징 층: 레지스트리 TOML·중복 지표 하나로·검색식/점수/셋업을 쿼리로, 리포트 R2/R3) · 84(사유 코드 소비 연결·데스크 전면 정비 G2·G5·G8·G10·G14).
2. 리드 병합(정적 검사) → 영역별 검수.
3. **Windows 빌드·clippy -D·전체 시험·휠·pytest·vitest/svelte-check** — ③ 전체가 Windows 게이트를 한 번도 지나지 않았고, **새 crate 넷(stock-features 7,408·stock-judge 4,233+3,770·stock-reasons 672+build.rs 941·stock-filings 1,391 ≈ 13,700줄)과 host 안 `manage/judge/` ≈6,600줄은 어느 트리에서도 컴파일된 적이 없다**(에이전트 D: 작업 브랜치 단독으로는 stock-reasons 가 없어 빌드 불가, ③ 에서만 해석됨). 리드 노트 §2-9 의 "약 5,600줄 미빌드"는 desk_sections 이관분 추정값. 맥 n15 에서 플랫폼 무관 빨강 4(golden_level_engine_real·no_vague_blank·runner truth hold·runner_setups an_x_broken), svelte-check 오류 1.
4. 골든 재생성 목록(§2-9): discover·candidates·screener·briefing · 데스크 chart 5 · atlas US · 밸류 fixture · level_engine_real · `STOCK_REASONS_UPDATE=1`.
5. 실거래일 재생 비교(P = 10-12·10-13 사본, L = live 정지 시점 사본) — 도구 완료(wk/6e-replay, 미빌드).
6. 데이터: KOSDAQ 지수 D1 1,000세션(지금 **0행** → KOSDAQ 종목 국면·RS·사이징 not ready) · US 재무 재적재+1단 재계산 · SEC 8-K 91일 백필(없으면 US 신규 진입 DATA_NOT_READY) · af 매물대 단계 · 신용잔고 예약 작업 없음.
7. 리허설(live 사본, 세대 21→26, `stockctl lots migrate-memory` 사이드카 변환 4 lot) → 설치(체크리스트 `2026-10-13-release-integration.md` §10 + §2-9 설치 항목: desk_collect 작업·deploy b/i/rollback·universe-stage·IR 공시 작업·LLM 정지 표지) → 첫 1시간 점검 → Shadow 재기동 → 모의 전송 켬.

### 3-2. 층 B — PLATFORM-100 열린 항목 (`plan/*.md` `- [ ]` 개수)

| 문서 | 열림 | 성격 |
|---|---|---|
| STR | 19 | STR-1·2·4·10·14·16·19·20·21·22·24·25·26·27·31 `[100]`, STR-7·29·30 `[R]`, STR-23 결정 대기 |
| DAT | 23 | `[100·C]` 10 + `[R]` 13 |
| MEA | 17 | `[100·C]` 7 + `[R]` 9(검증 3층 L1/L2/L3·홀드아웃·Calibration Registry 등) |
| OPS | 18 | `[100·C]` 7 + `[H]` 11(ReleaseBundle·DR·soak 5일) |
| LIVE | 13 | LIVE-1~7·10~13 `[100·C]`(dry-run 엔지니어링), LIVE-8·9 `[L]` |
| **계** | **90** | PLATFORM-100 게이트 `verify_platform_100` 은 아직 green 아님 |

### 3-3. 층 B' — 파이프라인 대조표 (CODEMAP 집계, 10-13 저녁, 250행)
OK 128 · OK(미빌드) 4 · 부분 63 · 공백 37 · 모순 14 · 미확인 4. 10-14 재대조는 §7~§14·§17 만(de), §1~§4 일부(84). 공백 37 의 상위(TRADING-PIPELINE §18-1): #1 보유 중 존 기준 시나리오 개정 · #2 진입 전 개정 · #3 PB-MOM 주문 한도 버그 · #4 BRK-PB ready_at 회귀 · #5 신규 상장 260봉 차단 · #6 HOT 용량·판단 지연 · #7 장중 셋업 재판정 · #9 US TF M15 · #10 US 8-K · #11 US 불타기 꺼짐 · #14 목표 측정 숫자 없음 · #15 매물대 일일 빌드 없음. 이 중 ③에 코드가 들어간 것(US 8-K·US M1·KOSDAQ·TIERS·사유 레지스트리 등)은 **빌드 전이라 전부 "OK(미빌드)"** 상태다.

## 4. 매매 논리 (명세 기준 = TRADING-PIPELINE v1 + 정민님 10-13 ①~⑫·10-14 D1–D10; STRATEGY.md 가 다르게 말하는 곳은 "STRATEGY 미반영"으로 표시 — §20 목록)

각 규칙의 상태 열: **명세** / **③ 코드(미빌드)** / **① 가동**.

### 4-1. 유니버스
- KR 시총 ≥ 500억 · 20세션 공식 거래대금 평균 ≥ 10억(n ≥ 5 세션) · 거래정지/관리/위험/경고/정리매매 제외 · ETF/ETN 제외 · 우선주 포함. US 보통주 NASDAQ/NYSE/AMEX · $3억 · $1,000만, 월 판본, 보유 종목은 판본에서 빠져도 유지. 의미 = "참여율 1 %로 5거래일 안에 나올 수 있는가". ③ OK(US n≥5 02 묶음) · ① KR OK.

### 4-2. 발굴
- **일봉 검색식 = 셋업 카탈로그 22종 × 타이밍 T1~T6 = 33쌍 → 결정 c 로 31쌍**(A4·E2 제외). 완료 D1 마다 러너가 `setups::scan` 커널로 `STRUCTURE.SETUPS` 게시. 후보 = READY ∧ 진입선 0.5 ATR 안 ∧ 관측 전용 아님. 플레이북별 패키지: S04 돌파(A1·A2·A3×4·A5·A6·A7·A8·A9) · S04R 재시험(B1·B2) · S03S 눌림(C2·C3·C4·C5·D1·D2) · S06(C1·C6) · S09(D3·E3·E4) · S10 스프링(E1) · S07/S08 이벤트(F1·F2·F3) · S11 장중 모멘텀.
- **장중 발굴 S11(PB-MOM)**: 수집기 매분 순위(KR 거래량·등락률 보드별+가격대, US 상승·거래대금) → lake `rank_snap` → 유니버스 게이트 통과 = 승격, 촉매는 점수(가중 상한 0.25)로만(정민님 ③). ③ OK(미빌드) · ① 없음(S11 미설치).
- 데스크 종목 검색 = 같은 커널로 31셋업 판정 → `DESK_PATTERN` 시나리오(표시 전용).
- 공백: 장중 셋업 재판정(SETUP_WATCH·M15 합성봉, 02 B v1) · HOT 용량(후보 1,691 vs 테이프 ≈400종목/분).

### 4-3. 셋업·레벨·존
- 셋업 = 기하 사실(피벗·레일·베이스·존). 판정 봉 t 앞까지로 구조, t 는 발화·근접·무효에만. A3 베이스 `.6 bases_v2`(추세 템플릿 + 수축 2–6회 + 거래량 고갈 + 피벗 = 마지막 수축 고가). `.7`: 판정 봉 저가가 H 에 닿으면 셋업 아님.
- 존 근거 TF 별: E1/E6 ATR 지그재그 피벗(W1·D1·H1·M15) · E2 매물대 POC/VAH/VAL(60세션, M1/M5) · E4 전일/전주/전월 고저종·갭·52주 · E5 EMA10/21·SMA50/150/200. 묶기 폭 = min(0.5×자기 TF ATR, 1.0×D1 ATR) ≥ 3틱. 강도 = Σ근거 가중 × TF 가중(W1 4·D1 3·H1 2·M15 1) × 터치 × 반응 × 최근성 [U]. 상태 Untested/Tested(n)/Flipped/Broken. 존마다 버팀(hold) 대 압력.
- 공백: 앵커 VWAP(E3)·세션 VWAP·BOS/CHoCH(af) · 매물대 일일 빌드 생산자 · 데스크 레벨 ≠ 러너(CONFLUENCE).

### 4-4. 맥락
- 국면 `REGIME.COMPOSITE` → UPTREND/RANGE/DOWNTREND/HIGH_VOL 은 **점수표 세트를 고르는 축**(곱수 아님). 기준 = KR 보드 지수(KOSDAQ 종목은 KOSDAQ, 지수 행 0 → not ready), US SPY.
- 섹터 열기(정민님 "상한가 치는 종목도 거의 한 섹터") = 섹터 RS 20세션 · 당일 섹터 수익 · 섹터 내 강세 수 · 대장 순위, 모든 플레이북 점수에 0.15–0.20. KR 업종 46 장중(둘째 키 60 s) OK · US SPDR 11 장중 OK(③).
- 공시: block 5종(감사거절·횡령·상폐·부도·거래정지) = 즉시 청산 + 신규 금지, warn(감자·유증) = 불타기 동결, 촉매 = MOM 점수, no_news = PULL/REV 점수. US 8-K 대응(4.02·1.03 차단+청산, 3.01 신규 차단, 3.02·3.03 동결, 1.01 촉매) ③ OK(미빌드, D5). 뉴스 = 데스크 표시만(정민님 ②).

### 4-5. 시나리오 (E·X·H·다리·만료)
- **E** = 셋업 진입선(피벗·존 상단·EMA). **X** = 논지가 틀리는 가격: `STRUCTURE.CONFLUENCE` 지지 띠 중 폭 상한 안 가장 깊은 띠 하단 × (1−50 bp), 없으면 셋업 X. **H** = X − ⌈0.5 ATR⌉. **1R = 계획 평단 − H.**
- X 는 **종가 확인**(D1 종가 < X×(1−50 bp) → EXIT_BY_AVG: 평단 아래면 손절, 위면 익절), H 는 **장중 즉시**. X 위 하락 = 정상 눌림(2·3차 다리 자리). 가격이 내려갈 때 나빠지는 지표(RSI·VWAP·RVOL)는 단독 무효화 사유 아님.
- 폭 상한: (E−H) > 8 %×E → STOP_TOO_WIDE 로 시나리오 단계에서 닫힘(사다리 프로필 C3 30 %, **돌파 계열 12 % [U]** — 정민님 ⑥, `BREAKOUT_STOP_WIDTH_CAP_PPM`). ① 8 % 단일 = 10-12 급등 13종목 매수 0 의 원인 중 하나.
- 다리(PB-PULL T4): 1차 = E, 2·3차 = X~E 사이 가장 강한 띠(≥ 0.5 ATR 간격), 금액 **1:2:2**, 세 다리 체결 뒤 H 손실 = NAV 4 % × 등급 단계, 종목 30 % 상한, 갭 관통 = X 위면 더 싼 체결·X 아래면 폐기(X10). 정민님 ⑤: 1:2:2·NAV 4 % 를 **PB-PULL 전 쌍**으로(③ 반영 여부 = 재대조 대상).
- 만료: 미체결 TTL 5거래일, 체결 뒤 시간 규칙 없음(다리 시간 만료 폐기 #27). 종결 사유 7종.
- 플레이북 공장 V2: PB-BRK(피벗/띠 규칙) · PB-BRK-PB(돌파 확정 뒤, X = (E−0.5 ATR)(1−b)) · PB-PULL · PB-RET(E×(1−b)) · PB-REV(스프링 저점) · PB-EVT(V1 공장) · PB-MOM(ORB/VWAP, M3 스윙 저점 또는 VWAP−30 bp, 세션 만료).
- **시나리오 개정(핵심 공백 #1·#2)**: 불변 revision, 존을 넘거나 새 존에 닿으면 새 E·X·H·다리. ① 없음(SCENARIO_ALREADY_ATTACHED) · ③ de 가 표(scenario 기계 Own(rev)·BrkPb·Support(depth)·Closed, S7-7 거절 → 지지 개정 1회 → 닫기)와 reducer `LadderRevised`(D3)로 구현 중.

### 4-6. 점수·등급·배분
- 점수 = Σwᵢfᵢ/Σwᵢ(아는 행만) + coverage. 표 = 플레이북 5 × (기준 1 + 국면 4) = 25표, rule `.6`(문헌 사전값). 등급 A ≥ 0.75 · B ≥ 0.55 · C ≥ 0.35 · **D < 0.35 = 진입 안 함 + '진입했다면' 기록 + 워치리스트**(정민님 ④). 등급 = 점수(coverage 와 무관, 강제 B 버그 수정 rule `.8`).
- 위험 단계 A ×1.25 · B ×1 · C ×0.75(50 bp → 62/50/37 bp, 사다리 4 % → 5/4/3 %) = '상대 분배'(정민님 ④ 유지). **STRATEGY §6 등급 배수 A 1.5/B 1.0/C 0.5 는 미반영(§20).**
- 배분 순서(같은 틱): 등급 → 점수 → 우선순위 표(`setup_priority.v2.json`, 설치 때 v1→v2) → 진입 키. 틱이 다르면 먼저 트리거된 것.
- 기록 행(가중 0): 수급 9행·프로그램·호가 깊이(book_imbalance·spread·pivot_sell_depth)·재무 태그(§3-2a 차트 핵심+재무 거르개).

### 4-7. 진입 트리거 (정의 1 + 확인 1, 결정 h)
- TF 계층: 가격 조건 M1(KR) · 확인 M5 · 관리 격자·선제손절 M15 · 구조 D1/W1. US = S1→M1/M5(③ SB-47, ① M15 단일).
- 플레이북별: PB-BRK 무장 M1 종가 ≥ E−0.5 ATR → **정의 M1 종가 > E**, 확인 없음, 주문 ⌊E(1+3 %)⌋ 시장성 지정가 · PB-BRK-PB M5 띠 터치 → **M5 되찾기** · PB-PULL T4 E 휴식 지정가(터치=체결, 다리 DAY) · T3/T5/T6 M5 E 터치 → M5 되찾기 · PB-RET E+50 bp 터치 → retest hold → E 휴식 지정가 · PB-REV M5 E 터치 → 되찾기 · PB-MOM ORB 돌파/VWAP 되찾기(M1), 3 %.
- 기록만: RVOL·종가 위치·스프레드·호가·섹터·거래량 고갈. 거르개(실행·안전): 추격 상한 · 가격제한 띠(D-5) · VI 60초 · 킬 · 공시 block · 세션 · broker truth · DATA_NOT_READY · **점수 < 0.35**. 호가 = 진입 필수 입력(30 s 안, 없으면 DATA_NOT_READY).
- 스타터: T2 돌파 쌍은 계획 1R 의 1/3 즉시(정의 1 + 확인 1, "등급 A" 조건은 삭제 — STRATEGY §5-2 미반영).
- **STRATEGY §5-1 추격 강등 4축·§5-3 곱수 체인(grade·vol·regime·overheat·rr)은 결정 h 로 "기록만"** — STRATEGY 본문 미반영(§20).

### 4-8. 사이징·자본
- 수량 = ⌊capital_base × risk_bp ÷ (10⁴ × (지정가 − H))⌋, risk_bp = 50 bp × 등급 단계, 지정가 = 최악 체결가. 사다리 = L(NAV 4 %) × 단계, Σqᵢ(pᵢ−H) ≤ L. 상한 = 종목당 **30 % 전 종목**(STRATEGY 20 % 미반영) · ADV 1 % · 호가단위 · 가격제한 · 현금. 손절폭이 넓다고 수량을 줄이지 않음(식이 자동).
- 현금 = 현금 − hard_reserved, 2·3차 다리 몫은 미리 빼지 않음. 셋업별 동시 보유 상한 없음(STRATEGY "쌍별 2" 미반영). heat·일손실·DD·연패·상관 = 표시만.
- Shadow 명목 KR ₩2,000만 · US $15,000. 모의 = 대회 계좌 1억(KR).

### 4-9. 사전검사·주문·실행
- 권한: broker write = `stock-execd` 단독, 러너 = OrderIntent 만. 경로 하나: OrderIntent → execd → preflight(계좌 truth·세션·종목 상태·호가단위·가격띠·매수가능·포지션 revision·호가 신선도) → idempotency → would-submit → venue(SHADOW 반사실 / PAPER KIS 모의 / 실계좌 토스 S5 미구현).
- FSM INTENT → PREFLIGHT → SUBMITTED → ACK → PARTIAL → FILLED | CANCELLED | REJECTED | UNKNOWN_RECOVERY (+PENDING_CANCEL). UNKNOWN 재전송 금지, reconcile 5 s. 매수 UNKNOWN 은 보유분 매도를 막지 않음(SB-50). 정지 = 보호 매도 유지 + 취소 매수 60 s(SB-48).
- 공백 → ③: 진입 미체결 잔량 10 s 취소(WP8, #21) · FAILED_TO_EXECUTE_PROTECTION(#22).

### 4-10. 보유 관리 — 존을 넘을 때마다 시나리오 재생성 (핵심)
| 상황 | 판정 | 행동 |
|---|---|---|
| 진입 직후 | — | 다리 유지, H 고정 |
| 다리 남음·X 위 하락 | — | 다리 체결(계획 물타기), 트레일 금지 |
| +1R(고정 H 기준) | — | 본절(평단+왕복비용). PULL = 다리 다 찬 뒤 · BRK = 다리 무관, 아래 다리 회수 · MOM = 본절 없음 |
| 위 저항 존 접근 | 존 ±0.3 ATR 집중관찰(M15) | 돌파형/거부형 두 갈래 준비 |
| **저항 돌파 + RVOL** | M15 종가 > 존 상단 ∧ RVOL ≥ anticipatory_rvol_min | **불타기**(직전 다리×0.5, 처음 1R 안, 30 %), 새 X = 넘은 존 하단, 새 H, stop ≥ 직전 |
| 저항 거부(**터치 먼저**, D1) | 감시 뒤 고가 ≥ 존 하단 뒤 M15 종가 < 존 하단−버퍼 | 강도 ≥ 중·종가 > 평단 → 전량 익절(PM_TP_ZONE_REJECT, 정민님 ①) · 약한 존 → M15 스윙 저점으로 조임 |
| 새 지지 되돌림 | M5 되찾기 | 재진입 불타기(BRK-PB 형) |
| 구조 진행 | D1 | 트레일 = EMA10(BRK, +3R 부터) / EMA21(PULL, 1R 본절 즉시) |
| 새 지지 이탈 | D1 종가 < X | EXIT_BY_AVG |
- 존 기계 시작 = 모든 다리 체결 ∨ res1 돌파(D2), 존 불타기 최대 3회, 손절 raise-only, 계획 밖 물타기 금지, 보유 시간 청산·고정 익절 없음. 연장 세션(NXT·US 프리/애프터) = 신규 없음, 손절 이탈은 느슨하게(−0.3 ATR, D7·⑦), 모의 계좌는 개장 첫 정규 체결가 재판정(D6).
- ① 가동: PM 변형(PULL·BRK·MOM) 본절 1R·M15/M3 스윙 트레일·D1 EMA 전환·플레이북별 불타기 1회, **존 기준 재생성 없음, US 불타기 꺼짐**. ③: de 가 pm·zone·invalid·exit·extended·ladder 기계를 표로, compose 순서(보호 먼저 → 재량 매도 하나 → 손절 상향 최댓값 → 불타기 틱당 하나 → 기록).

### 4-11. 청산 (명세 4 + 코드 2)
① 손절선 터치(평단 위면 익절) ② X 종가 확인 이탈 EXIT_BY_AVG(KR 동시호가 직전 체결·US 15:55 ET 근사) ③ 실패 돌파(PB-BRK: M15 종가 < 피벗−버퍼 ∧ 돌파 봉 저가 이탈) ④ block 공시. 코드에 더 있는 ⑤ 선제손절 ANTICIPATORY_STOP(M15 3연속 X 아래 ∧ RVOL ≥ 1.5) ⑥ 역신호 REVERSE_SIGNAL → 정민님 ⑨ "플레이북별 핵심 무효 조건 세트(청산/대기/손절 상향)로, Shadow 로 조정". 보호 청산은 킬·정지·VI·가격띠·UNKNOWN 이 막지 않음. 폐지: TP1/TP2·time-stop·60일·0.75R 본절·giveback·chandelier.

### 4-12. 킬·리스크·복구
킬 = 계좌·범위별, 신규만 막음, 정민님만 해제, fail-safe. 손실 한도 전부 표시(차단 없음). stale 5/15/30분. 복구 = Reconciliation FSM, 재시작 = 브로커 truth 대조 후 재개, 멱등키.

## 5. 보완하면 좋을 것 — 실측에 묶어서

| # | 실측 | 뜻 | 제안(안전 명분 감액 아님) |
|---|---|---|---|
| 1 | 설치본 Shadow 2주: 후보 3,302 → 진입 4 → 청산 0, 10-12 급등 13종목 매수 0. **no-trade 원장 55,153행 중 95 % 가 SAFETY_DENY 이고 10-13 하루 52,313행의 detail 은 전부 `TRUTH_LAPSED`(브로커 truth 미대조)** — 전략 조건이 아니라 **안전 관문(execution_truth 가 MATCHED 가 아님)이 하루 종일 59 후보를 막았다** | 고르기는 되는데 **안전·데이터 관문에서 걸러짐**. 거절 4건도 QUOTE_STALE·SESSION_CLOSED(실행 가능성 관문) | ① 설치 전 리허설에서 `execution_truth` 가 MATCHED 로 유지되는지(reconcile 5 s·SLA p99 177 ms 와 같은 뿌리인지) 먼저 확인 — 이게 안 풀리면 새 구조여도 진입 0 ② why_not 을 틱마다 같은 사유로 재기록하지 말고 구간당 1회(J-S6-1 과 같은 규칙) ③ 그 뒤에 10-12 급등 13종목 재생으로 전략 관문(warmup·X 폭·HOT)을 본다 |
| 2 | `HOST_STEP_P99 177.6 ms vs 25 ms`, count 4,994 | 러너 틱이 예산의 7배 — "판단 지연 0"과 어긋남, HOT 용량(테이프 ≈400종목/분 vs 후보 1,691)과 같은 뿌리 | 재구조화의 규칙 행렬(lot×술어 일괄)과 특징 층 열 연산이 이걸 줄여야 함 → 마지막 빌드 리허설에서 p99 를 합격 기준에 넣기(지금 sla.json 은 보고만) |
| 3 | stock-host src 293,622줄(49 %), runner.rs 14,021(기준선 대비 +151) | 표 이관이 manage 쪽만 시작, runner 는 아직 40여 모듈을 손으로 엮음 | STAGE-BOUNDARIES §1 "host = 스케줄러·입출력·영속만"을 측정 가능한 기준으로: runner.rs 줄 수·fn 수 상한을 마지막 빌드 검수 항목에 |
| 4 | stock-reasons `code =` 1,825 항목인데 소비 파일 5(host/surface 는 1) | 레지스트리만 있고 코드는 여전히 문자열 리터럴(composition 959) | 84 의 "사유 코드 소비 연결"을 데스크보다 먼저(측정·glossary·재생 비교기가 같은 목록을 읽어야 §3-3 '설명 안 되는 차이 0' 판정이 기계적) |
| 5 | US lot 0 · 판단 TF M15 · 불타기 꺼짐 · 8-K 영수증 3일치 | US 는 KR 과 같은 깊이가 아직 아님(정민님 "당연한 거") | 설치 전 SEC 91일 백필·US M1 레인·불타기 켬은 목록에 있음. 추가로 **US 첫 진입 전 KR 과 같은 재생 비교(US 실거래일)** 를 리허설에 넣기 |
| 6 | KOSDAQ 지수 D1 0행 | KOSDAQ 종목 국면·RS·사이징 축 전부 not ready → 소형주 엣지(§0)가 꺼져 있었음 | 18:30 적재 뒤 **KOSDAQ 종목의 등급 분포가 바뀌는지** 재생으로 확인(코스피 기준으로 D 였던 종목이 몇 개 살아나나) |
| 7 | 청산 ⑤⑥(선제손절·역신호)이 모든 V4 lot 에 살아 있음 | "X 는 종가 확인"과 충돌, 흔들기에 잘림 | 정민님 ⑨대로 플레이북별 세트로 옮기되, **Shadow 에서 ⑤⑥ 발화 건의 반사실(안 잘랐으면)** 을 같이 기록해야 조정 근거가 생김 |
| 8 | 존 강도·TF 가중·쿠션·버퍼 전부 [U] | 측정 전 사전값 | 재보정 규칙(n ≥ 100, 이동 상한)은 있음. **어느 [U] 가 결정을 가장 많이 바꾸는지**(민감도, BP-6)를 재생 비교기로 먼저 — 표본이 4건이라 지금은 못 함 |
| 9 | 사다리 1:2:2·NAV 4 % 를 PB-PULL 전 쌍으로(⑤) | 위험 예산이 8배 커지는 쌍 있음 | 결정은 났으니 **쌍별 계획 손실 합이 계좌 30 % 상한과 어떻게 겹치는지** 데스크 자동매매 탭에 숫자로(§5 '유효 베팅 수' 행과 같은 자리) |
| 10 | 매물대 일일 빌드 생산자 없음·앵커 VWAP 없음 | 레벨 근거 E2·E3 가 낡거나 비어 존 강도가 틀림 | af 목록에 있음. 존 강도 [U] 재보정 전에 생산자부터 |
| 11 | 설치본 Shadow 매도 체결 0(§2-5) | §4-10·§4-11 의 보유 관리·청산 경로 전체(본절·트레일·존 거부·EXIT_BY_AVG·보호 청산·사다리 회수)가 **운영에서 한 번도 실행된 적이 없다**. 재생 비교 P/L 판도 그 하루에 청산이 없으면 청산 행을 비교할 수 없다 | 리허설에 **청산 경로를 반드시 지나는 날(또는 합성 입력)** 을 넣어 표 행이 실제로 발화하는지 보고, 첫 1시간 점검 항목에 "매도 경로 1회 확인"을 넣는다 |

## 6. 실거래 연결 — 세 갈래 (에이전트 조사 file:line 은 §6-4 에 추가 예정)

### 6-1. 모의(PAPER, KIS 모의투자) — 코드 완료, 배포 미선언
`plan/LIVE.md` LIVE-13 절차 0~4 그대로: ⓪ `C:\stock\etc\deploy.toml` 에 `[[paper]]` 1개(account_id KR-PAPER-1·env_file·token_cache_dir·approved_by) → `stockctl deploy init` → execd 를 `--features kis-paper-order` 로 빌드(배포 스크립트가 함) ① 정민님이 `env/kis-paper.env.example` 복사해 7키(`KIS_PAPER_APP_KEY`·SECRET·ACCOUNT_NO·PRODUCT_CODE·HTS_ID·`KIS_PAPER_ENV=paper`·`KIS_PAPER_SUBMIT=0`) ② 읽기 전용 프로브 `kis-paper-probe.exe` 1회 ③ `[[paper]] submit = false` 로 재기동 → venue ENABLED·계좌 EXCLUDED(전송 꺼짐) ④ `submit = true` + `stockctl deploy init` + 재기동 → 첫 HEALTHY 현금 + 보유 0 → 계좌 OPEN → 모의 intent·`execution_broker_submits`. 되돌리기 = false 로 바꾸고 재기동. **코드 변경 0, 설정·env·재기동만.** (주의: LIVE-13 본문의 `KIS_PAPER_SUBMIT=0/1` 는 SB-38 이후 낡은 문구 — 값은 무시되고 스위치는 deploy.toml 이다, §6-4.) 정민님 10-13 14:22 계좌 왕복 확인 완료, 10-13 05:4x "설치 통과 뒤 켬".

### 6-2. KIS 실계좌 — 구조상 venue 하나 바꾸는 것, 그러나 결정과 충돌
- 있는 것: would-submit 본문이 이미 실전 TR(`TTTC0012U` 매수·`TTTC0011U` 매도, US `TTTT1002U/1006U`)로 만들어지고 영속된다(§2-5 `execution_would_submits` 4건 실측). `ExecutionMode` 5종 + PAPER.
- 켜려면(LIVE-3 40 D): `ExecutionMode ≥ LIMITED_LIVE` ∧ `ENABLE_TRADING ∧ CONFIRM_LIVE_TRADING` ∧ `human.sqlite` approval 이벤트 durable ∧ `safety.rs` 자격증명 소유 계약 = **격리 서비스 계정 필수(모의 예외는 모의 키만)** ∧ 주문 feature 빌드. KIS 가 그 본문을 실제로 받는지는 [U](실전송 전엔 모름, LIVE-1).
- **정민님 결정 e(10-12)**: 실계좌 KIS 키 2개 = 시세·데이터 전용, 실거래 = 토스. 그래서 이 갈래는 결정 번복 없이는 길이 아니다.

### 6-3. 토스 실계좌 — S5, 미구현
- 지금: 토스 = `stock-broker-view`(GET 전용 allowlist: 계좌·보유·주문가능현금·주문 이력), 주문 endpoint 0. STRATEGY §14 "승인 전까지 봇은 주문표를 만들고 owner 가 토스 앱에서 수동 집행, 봇은 GET 체결 이력으로 대조"(Human Decision Ledger).
- 만들 것: 같은 `BrokerOrderClient` 계약 위 토스 주문 어댑터를 `stock-execd` 안에(submit/cancel/replace·idempotency·reconcile·partial·UNKNOWN), 토스 주문 API 가용성·요율·PDT 정책 [U7·U8]. 그 뒤 §6-2 와 같은 잠금 4중 + LIVE-9(점화 직전 safety-auditor·외부 교차 검수·시드·한도·정민님 승인 = config 이벤트).
- "간단한가"에 대한 정직한 답: **판단·시나리오·사이징·관리 코드는 그대로이고 venue 어댑터 하나 + 승인 이벤트만 바뀐다**(ARCH §2 설계대로). 단 LIVE-1~7·10~13 의 dry-run 엔지니어링 13건이 열려 있고(§3-2), 토스 어댑터는 0줄이다.

### 6-4. 코드 근거 (에이전트 조사 ② 기준 + 리드가 ③ 에서 표본 확인한 줄)
- **venue 는 모의 하나뿐**: `enum PaperVenue { KisPaper => "KIS_PAPER" }` — ③ `rust/stock-execution/src/preflight.rs:356-359`(확인). `BrokerAdapter::venue()` 가 이 타입만 돌려주므로 실계좌·토스 venue 는 이름조차 없다.
- **DB 가 실전송을 거부**: ③ `rust/stock-domain/migrations/execd_execution.sql:13` `mode IN ('REPLAY','SHADOW','LIVE_DRY_RUN','PAPER')`, `:15-16` `real_submit_count > 0` 은 PAPER 만, `:107` `venue IN ('KIS_PAPER')`(확인). 실계좌를 열려면 execution 스키마 세대(`EXECUTION_SCHEMA_VERSION` 8) 올림이 필요.
- **승인 증거는 생산자 0**: `ApprovalEvidence::none()` 만 호출 — ③ `chain.rs:1043,1053`·`composition/dispatch.rs:114`(확인). preflight check 5 `MODE_APPROVAL` 은 live 모드면 항상 `APPROVAL_MISSING`. `LIVE_ENABLE` 사람 명령은 거부(`stock-runtime/src/human.rs`).
- **`ENABLE_TRADING`·`CONFIRM_LIVE_TRADING` 를 켜는 쪽으로 읽는 Rust 코드 0**: 등장 파일 5개(broker-kis config·lib, exec_mode, preflight, stream config)는 전부 **거부 가드·문서**(확인: `grep -rln ENABLE_TRADING rust/*/src`). 모의 env 에 넣으면 `PAPER_ENV_FORBIDDEN_KEY`, 수집기 env 에 넣으면 BootRefused, 프로세스 env 는 무시.
- **모의 전송 스위치는 env 가 아니라 `deploy.toml [[paper]] submit`**(SB-38): `KIS_PAPER_SUBMIT` 는 읽되 값 무시 — ③ `rust/stock-broker-kis/src/config.rs:37,68,298,426`(확인), `shadow_config.rs:883 pub submit: bool`. **`plan/LIVE.md` LIVE-13 절차 ③④ 와 STRATEGY §14 의 `KIS_PAPER_SUBMIT=1` 문구는 낡음** → §6-1 의 "env 만 바꿔 재기동"은 "deploy.toml `submit = true` + `stockctl deploy init` + 재기동"으로 읽어야 한다.
- **모의 TR 만 존재**: `stock-broker-kis/src/tr.rs` = VTTC0012U/0011U/0013U/8434R/8908R/0081R/VTSC9215R/H0STCNI9, 시험이 실전 `TTTC0012U`·`H0STCNI0` 부재를 단언. 실전 TR 은 Shadow would-submit 본문 상수(`shadow_adapter.rs`)에만. 모의 호스트 상수 고정, 실전 호스트는 `HostNotPaper` 거부. `lib.rs:11-12` "Production support is deliberately absent: 자기 네임스페이스·타입으로".
- **live 거부 층 11개**(에이전트 C, ② 기준): deploy 생성기 boot mode Shadow 고정 → shadow_config 비-SHADOW 거부 → runner "Shadow only" → planner `UNSUPPORTED_MODE` → tick `plan_mode` → `IntentHandoff::validate` → preflight 5 → `drive_broker` PAPER 만 → SQL CHECK → `LIVE_ENABLE` 거부 → broker crate 모의 전용.
- **preflight 13검사** 순서 고정(③ `preflight.rs:39-53` 확인): KILL · ACCOUNT_TRUTH · POSITION_TRUTH · RECONCILE_STATE · MODE_APPROVAL · SESSION_CAPABILITY · INSTRUMENT_STATUS · MARKET_FRESHNESS · QTY_POSITIVE · TICK_LOT · BUYING_POWER · POSITION_REVISION · QUOTE_FRESHNESS. 가격띠는 ② 에 없고 ③ 에 `PreflightIntent::price_band`(`preflight.rs:484-520`, D-5 띠)로 들어와 있음. 집중도(concentration)·min/max 검사는 ③ 에도 `DenyReason` 없음(IN-0059 명세와 차이).
- **킬**: `runtime.sqlite` `kill_switch`+`human_account_control`, execd 는 읽기 전용 250 ms(`kill_source.rs`), 판독 불가 + 위험 증가 = 보류·재시도, 판독 불가 + 보호 = engaged 취급, check 1 은 `adds_risk()` 만 거부(매도 `KILL_RISK_REDUCING_ONLY` 통과), 해제 = 사람 명령 `KILL_RELEASE` 만(OS SID 바인딩, 데스크는 operator SID 만 전달).
- **토스**: `stock-broker-view/src/client.rs` GET 4경로 + `POST /oauth2/token` 만 허용(`unauthorized_calls` :67-78, 시험이 `POST /api/v1/orders` 를 비허용으로 단언 :604), `Transport` 는 get·post_form 만. 주문 코드 0.
- **실계좌(KIS 든 토스든)로 가려면 소스 변경이 필요한 곳**(에이전트 C §8a, 리드 동의): ① 새 브로커 네임스페이스·타입·실전 TR·feature ② venue 타입 확장 + live `BrokerAdapter` + drive 경로 ③ 모드 고정 해제 6곳 ④ 승인 이벤트 생산자(human.sqlite) ⑤ execution 스키마 세대 ⑥ 격리 서비스 계정 + `execd_has_broker_credentials=true` ⑦ 운영 파일 `[[live]]` 류 + 빌드 분기 ⑧ 집중도·min/max preflight. **따라서 `plan/LIVE.md` 머리말 "production 전환 = 소스 변경 0" 은 지금 코드와 맞지 않는다** — 판단·시나리오·사이징·관리는 0 이지만 집행 층은 ①~⑧ 이 소스다.

## 7. 데드코드·불필요·복잡도 — 정리 방안 (에이전트 A·B·D 조사 + 직접 실측)

### 7-1. 직접 실측한 위생 사실
- worktree 37개(`git worktree list`), `wk/*` 브랜치 158, 전체 201. `rust/target` 20 GB + `.claude/worktrees/5a-parity` 11 GB. 디스크 여유 82 GB(92 % 사용). 본 트리 미추적 `US`(0바이트 파일)·`ui/node_modules/`(vitest 캐시 8 K)·`stockbot_v3.egg-info`·`src/`(빈 bin)·`research/`(16 MB, 개발 전용) — 상세 §7-2d.
- `strategies/packages/ACC_HIDDEN_GEM` 은 10-06 Shadow 제외됐는데 디렉터리 잔존. `S04_SWING_BREAKOUT` 1.0.0–1.3.0 은 퇴역 예정(PACKAGE_RETIRED, 디렉터리는 package_set_hash 불변을 위해 남김 — STAGE-BOUNDARIES §6).
- `stockbot/` 구 Python 패키지 14 하위 패키지 잔존(analysis·app·entry·learning·market_data·markets·portfolio·position·risk·scenario·shared·strategies·structure·surface). ARCHITECTURE §3 이관표상 "삭제 완료" = execution·integrations/toss·app 러너·surface 데스크, "유지" = analysis(LLM 해석)·surface/desk_sections·telegram·learning 일부·shared quant(parity 기준선).

### 7-2. 재구조화 진척 실측 (에이전트 D, git 읽기 — 리드가 표본 확인)

| 영역 | 있는 곳 | 실측 | 리드 확인 |
|---|---|---|---|
| de 판단 층 | wk/de-judge 57d3a191f(14:14) → ③ 에 1 커밋 전 상태 | stock-judge 30 .rs 8,003줄(src 4,233 + tests 3,770) · 판단 표 **`strategies/judge/*.toml` 17개(`[[row]]` 251 · `[[predicate]]` 272 · `[table]` 15)** · host 쪽 `composition/manage/judge/` 19~20 파일 ≈6,600줄 · manage.rs 14,753 → **12,062**(de-judge) · runner.rs 13,880 → 14,021 · **plan.rs 6,205 무변경** · composition/ 전체 태그 대비 +7,575/−3,473 | 표 17개·251행·manage 12,062 확인 |
| de 설계 문서 | **wk/de-codemap 에만**(판단 층 설계 703줄·보존 대응표 608줄·기계별 코드) — ③·본 트리에 없음 | 보존 대응표 322행, 상태 머리글 "코드 전 초안"은 낡음(실제 S1~S6 진행, S6 = 사다리 2부) | 파일 존재 확인 |
| 84 사유 코드 | ③ | `registry/` 26 owner + `_families`·`_inputs`·`_out_of_scope` = 29 TOML, **`code =` 1,825**(+ 범위 밖 507), 최대 owner = desk 390·feature 309·ops 185·report 166. `stock_reasons` 소비 파일 5(features·host surface_http·judge 3) | 1,825 확인 |
| 84 데스크 | ③ = wk/84-desk | `ui/desk/src` 태그 대비 98파일 +81,668/−2,727(생성 JSON 45,658줄 포함, 순수 +8,698) · 분석 탭 7개 삭제 → `analysis/blocks/` 재편 · `companyReport.ts` 896줄 · 구 Python 시나리오 체인 29파일 −3,796 | — |
| 8f 특징 층 | wk/5a-report = ③ (wk/8f-codemap 은 문서만) | stock-features 22 .rs 7,408줄(setup 853·catalogue 728·invalid 580·held 571·disclosure 516) · **`strategies/features/registry.toml` 은 어느 브랜치에도 없음** · `stock-data/src/feature_registry.rs` 614줄 태그 그대로 · BarStore 이관 미착수 · 리포트 `stock-analysis/src/report` 1,679 → 3,377줄, `stock-host/src/report` 6,847 → 11,181줄 | registry.toml 부재 확인 |
| 공용 계약 | **`plan/impl/STAGE-BOUNDARIES.md` 는 본 트리(s2a-stockbot)에만, ③ 에 없음** | 세 영역이 ③ 에서 읽는 계약이 ③ 에 없다 | 확인(`git cat-file -e` no) |
| 빌드 가능성 | 미확인(cargo 금지) | wk/de-judge·wk/5a-report 는 단독으로 stock-reasons 가 없어 못 빌드 — ③ 에서만 해석됨(중간 빌드 없음 정책과 일치) | — |

- 의미: **재구조화는 "표·레지스트리 자료 + 새 crate + host 안 judge 하위 모듈"까지 왔고, 옛 손 전이 삭제(manage −2,691)는 시작, runner·plan 은 미착수, 특징 레지스트리 TOML 은 미착수**다. 설계 문서 3종이 세 브랜치에 흩어져 있고 공용 계약은 통합 트리에 없다 — 병합 전에 문서를 ③ 로 모아야 "경계 위반 정적 검사"를 할 수 있다.

### 7-2b. 정리 후보 (에이전트 D 목록, 리드 재집계: ③ 에 병합된 `wk/*` 62개)
- **worktree 제거 후보(브랜치가 ③ 에 병합됨)**: C:/t/2a-ext(wk/2a-ext7) · 33-kisq2 · 33-regvol · 6e-replay · af-preinstall · af-sb31 · af-sb43 · af-wp4a · ec-reviewC(wk/ec-mig22) · ec-sb52 · rankfields(wk/02-final) · confirm · deskgate · deskpat · rel7fix02 · sb16 · wp5 · wp5-tod · `.claude/worktrees/agent-a6d30fa7…` · C:/t/33-int(detached 9284119cb, 빌드 전용 — 회차 때만) — 20개. 제거 순서 = junction 해제 → cargo clean → `git worktree remove`(메모리 `cleanup-after-work`).
- **병합됐지만 확인 뒤**: C:/t/af-intraday/wt(태그 이후 커밋 0, stale) · C:/t/84-desk(활성, +1).
- **유지(미병합)**: de-judge 1 · de-codemap 137(문서) · 8f-codemap 108(문서) · 5a-brief 1 · 5a-scores 11 · af-e41fix 1 · af-sb54 2 · af-tiers 5 · krrel 2 · 5a-parity 4 · C:/pt/wt_ui_original_migrate(detached, 23) · 본 트리 174(문서).
- 브랜치: `wk/*` 158 중 병합 62 는 worktree 정리 뒤 삭제 가능(`git branch --merged wk/33-tonight-base --list 'wk/*'`).

### 7-2c. Rust 복잡도·중복·dead-code 실측 (에이전트 B, 세 트리 비교 — 리드가 ③ 에서 표본 확인)

**단순화 제안서 §1 의 숫자는 bc020e2e5 에서 거의 그대로 재현된다**(Rust 896,010줄 · crate 20 · `#[test]` 6,336 · manage.rs 14,753/fn 328 · runner wires 43/52 모듈 · plan↔manage 상호 import). runner.rs 13,870/fn 273 만 ③(e4c) 값과 일치해 제안서가 뒤 상태를 쟀을 가능성. "derive 92 const" 는 사유 코드가 아니라 capability 키 상수(`"FEATURE.atr_14"` 류 95개).

| 항목 | ③ e4c98691d 실측 | 리드 확인 |
|---|---|---|
| 전체 | 941,080줄 · tests/ 335,064 + 인라인 40,828 · `#[test]` 6,536(+183 tokio) · crate 23 | 줄 수 §2-2 와 일치 |
| 가장 큰 파일 | manage.rs 12,566(fn 304) · runner.rs 14,021(fn 273) · plan.rs 6,205 · chart.rs ≈5,665 · symbol_plan.rs ≈5,662 · shadow_config.rs ≈4,600 · canonical.rs 4,010 | — |
| 가장 긴 함수 | `stock-analysis/compute.rs compute_with` 1,059 · **`report/…/valuation.rs fill` 1,022(새)** · `setups.rs judge` 890~1,350 · `local.rs run` 795~892 · **`manage/judge/bar.rs bar_tick` 787(새 — bar_step 636 을 대체하며 더 길어짐)** · `runner.rs boot_with_paper` 723 · `symbol_plan.rs compose` 509~761 | bar_tick :233 · fill :66 · compute_with :1085 존재 확인 |
| 긴 함수 분포(② 기준) | ≥100줄 420개 · ≥200 98 · ≥300 33 · ≥500 8 | — |
| `#[allow(clippy::too_many_lines)]` | **18**(② 11) | 확인 |
| `#[allow(clippy::too_many_arguments)]` | **144**(② 110) | 확인 |
| `#[allow(dead_code)]` src | 7(전부 serde wire 필드) · `todo!`/`unimplemented!`/`#[deprecated]` 0 · `// TODO` 1 | — |
| 중복 계산 — **ATR** | 구현 3벌: 정본 `stock-data/src/indicators.rs:105 true_range·:139 wilder_atr`(Fixed) · f64 포트 `screen/pyf.rs:119·138·155`(레거시 Python 연산 순서 보존) · 인라인 f64 `screen/setups.rs:715 atr·:719 atr_n`. 직접 호출 생산 파일 **36**(③) — derive·manage·counterfactual·derive_grade·research_l2·chart·scenario·attribution 등이 각자 봉 슬라이스로 재계산 | 세 정의 줄 확인, 36 파일 확인 |
| 중복 — **SMA/EMA** | SMA: indicators.rs 정본 · pyf.rs · setups.rs:695 · regime.rs `sma_local` · accumulate/chart.rs sma50/150/200 · score_geometry `sma50_slope`. EMA: indicators.rs `ema_series` · setups.rs:703 `ema_c` 자체 복사 | setups.rs 줄 확인 |
| 중복 — **VWAP** | VWAP 이름 함수 **18**(③): 앵커 VWAP daily.rs ×2 · intraday_levels · intraday_momentum · intraday_bands · level_engine · host derive.rs ×2 · disclosure · score_inputs · manage.rs 인라인 세션 VWAP · paper.rs 체결 평균가(다른 개념) | 18 확인 |
| 중복 — RVOL · session_window | RVOL: intraday.rs `rvol_pace` · regular_sessions.rs `rvol_baseline` · intraday_levels `rvol_time_of_day` · runner.rs `rvol_tod`. session_window 4곳 중 2곳은 다른 개념(사건 창 vs 최근 N 세션) | — |
| 결합 | plan.rs:453 `use super::manage::{LadderOrigin, PlannedRung, StarterPlan}` ↔ manage.rs:644 `use super::plan::{…}` **상호 import 그대로**. runner.rs 가 composition 52 중 43 모듈 + 다른 crate 48 모듈 참조. derive·scan 은 다른 넷을 import 하지 않음(이미 한 방향) | 두 줄 확인 |
| 사유 코드 문자열 | composition/** 959 리터럴 / 589 distinct · stock-host/src 4,898 / 2,039(③). 상위 = `NOT_READY` ×95·`UNKNOWN` ×54·`MISSING` ×46 같은 상태 enum 문자열이라 상한값 | — |
| 미참조 모듈 후보 | ② 에서 `stock-data::order_price`(399줄) 참조 0 → **③ 에서는 preflight·plan·runner·derive_basis·broker-kis 8파일이 씀(WP8 배선됨, dead 아님)**. 시험에서만 경로 참조되는 모듈: `stock-domain::ipc_domain`(502) · `stock-host::recovery`(232) · `stock-surface::trade_review`(436) · `stock-runtime::{fault 587, pressure 524, schedule 286}` · `stock-strategy::{invariants 383, parse 52, typecheck 288, wait_better 403}` · `stock-data::quality`(786) — 항목 단위 확인 전엔 "후보" | order_price ③ 8파일 확인 |
| 이름이 legacy 인 코드 | `stock-host/src/legacy_import{.rs,/}` 13,272줄 + `supervisor/legacy.rs` 1,051 — **살아 있음**(account_toss.rs·analysis/bot.rs 가 사용) | — |
| 바이너리 | stock-host 12개(stock-runtime·stock-execd·stock-human·stock-surface·release_bundle·verify_platform_100·stockctl·stock-standalone·stock-launch·us-universe·stock-research·kis-paper-one-name) + stock-analysis·kis-paper-probe·stock-broker-view·stock-migrate·stock-stream·stock-filings. ARCH §2 가 이름 붙인 배포 5개 + stockctl 밖의 것 = stock-human(배포 스크립트는 설치함, 문서 누락)·release_bundle·verify_platform_100·stock-launch·us-universe·stock-research·kis-paper-probe·kis-paper-one-name·stock-standalone(③만)·stock-filings | Cargo.toml 확인 |

- 읽는 법: **중복 지표(ATR 3벌·36 호출처, VWAP 18, SMA/EMA 7+)와 긴 함수(≥300줄 33개)·clippy 예외(162개)가 제안서 §1 이 말한 복잡도의 실체**이고, 재구조화가 지금까지 줄인 것은 manage.rs 뿐이다. 새 코드에서 이미 1,000줄 함수(valuation fill)와 787줄 함수(bar_tick)가 생겼다 — "표로 옮기면 작아진다"가 자동으로 성립하지 않는다는 실측.

### 7-2d. Python 레거시·도달 집합 (에이전트 A, 정적 import 추적 — 리드가 표본 확인)

방법: 이 PC 의 예약 작업 `\STOCK\` → `C:\stock\bin\*.cmd` → `.py` 진입점에서 import 를 고정점까지 따라간 **정적 도달 집합**(venv-dev 파서만, 실행 0). 함수 안 import 도 세므로 "도달"은 과대, "도달 불가"는 최소치.

| 항목 | 실측 | 리드 확인 |
|---|---|---|
| `stockbot/` 크기 | **447 .py / 152,233줄**(markets 41,015 · shared 27,482 · analysis 25,135 · strategies 22,386 · learning 9,151 · scenario 8,039 · market_data 4,708 · entry 4,474 …) | 447/152,233 확인 |
| 예약 작업에서 도달 | **276 파일 / 100,219줄**(analysis 63 · markets 98 · shared 56 · market_data 14 · learning 9 · strategies 18 · structure 5 · surface 9) — 대부분 `scripts/analyze_stock.py`(company_analysis 가 경로로 로드, 177 파일을 끌어옴)·`run_core_screen.py`·`run_data_completeness.py` 경유 | — |
| Disabled 작업으로만 도달 | 14 파일 / 4,777줄(`analysis/semantic/*` 11 · llm_runtime · outlook_summary · session_brief) — Brief 9·Sem 4·outlook 작업이 꺼져 있는 동안 | — |
| **예약 작업 도달 불가** | **171 파일 / ≈52,000줄** = 비-ops 스크립트만 import 65/20,744 · **시험만 import 103/30,964** · 아무도 import 안 함 2/190 | — |
| 시험만 쓰는 덩어리 | **`entry/` 18 파일 전부(4,474)** · **`scenario/` 13 파일 전부(8,039 — scenario_queue 2,814·trade_plan 1,619)** · specialists 27/37(패턴 검출기 anchored_vwap·cup_handle·vcp·double_bottom …) · adapters 6 · learning 8(backtest·cross_validation·overfitting·triple_barrier …) · structure 5(level_map·trendline…) · risk/models · position 4 | `kospi_regime_feed` 부재 확인 |
| 비-ops 스크립트만 쓰는 덩어리 | 65 파일 — 주로 `scripts/run_weekly_review.py`(54 파일을 살림, 코드 참조 0·예약 작업 0) 와 `run_retention.py`(맥 plist 만) 가 붙듦: portfolio/*(equity_curve·toss_account_ledger) · risk/portfolio_gates · position/models · learning/exit_attribution 6 · weekly_review · signals/enrich · shared/quant(risk_sizer·setup_geometry·slippage…) | — |
| 아무도 안 씀 | `shared/contracts/market_brief.py`(190) · `app/scan/__init__.py`(0 B) · `__pycache__` 만 남은 유령 디렉터리 6(entry/assembly·learning/measurement/reject_tracker·market_data/{bars,feed,gates}·strategies/classify) | — |
| RETIRED_MODULES | 41 이름, **전부 디스크에 없음**(이름만 남아 부활 차단) · FENCED 3(scenario_queue·scenario_intake·thesis_store)은 시험만 | 41·0 확인 |
| 깨진 스크립트 | `scripts/parity/gen_forecast_inputs_parity.py`(:66 `kospi_regime_feed`·position.anticipatory_exit·close_confirm_break·shared.kis.holiday_calendar 없음) · `gen_manage_grid_parity.py:65`(퇴역 position_manager) — 이들이 만든 fixture(`rust/stock-host/tests/fixtures/forecast_inputs/parity.json`·`rust/stock-position/tests/fixtures/manage_grid_parity.json`)는 Rust 시험이 지금도 읽음 | :66 import·파일 부재 확인 |
| 맥 시절 잔재 | `scripts/launchd/*.plist`(`/Users/ljm/…`, 훅 보호 경로) · `run_core_screen_daily.sh` · `Makefile` 이 `.venv/bin`(AGENTS §5 venv-dev 규칙과 충돌) · 참조 0 인 probe 스크립트 9개 | — |
| 루트 잡동사니 | **`US` = 0바이트 파일**(디렉터리 아님, 9-27 셸 리다이렉트 실수 추정) · `src/` = 빈 `src/bin` · `scratchpad/` 빈 폴더 · `ui/node_modules` = vitest 캐시 8 K(ui/ 에서 잘못 실행) · `stockbot_v3.egg-info` 43 K(ignored, SOURCES 687 중 281 부재, 세 venv 모두 dist-info 사용) · `logs/` 38 MB(9-25 구 데몬 로그; **디렉터리는 유지** — `surface_http/system_ext.rs:711-712` 가 tail) · `research/mcp_research_poc/output` 16 MB(ignored) · `.codex-test-tmp` 13 MB · `.claude/worktrees/5a-parity` **11 GB** + 미등록 `agent-*` 스텁 ≈13 | US 0 B·system_ext 확인 |
| ACC_HIDDEN_GEM | 배포 세트 밖(`deploy-20261006.ps1:228-231 $RetireStrategies`), 그러나 **S04 1.5.1 이 `HIDDEN_GEM.GRADE`(optional·CONFIRMATORY)를 바인딩**해 `STOCK ACC inputs KR/US` 작업과 `derive_acc.rs` 는 필요 · 패키지 파일은 Rust 시험 7곳이 `include_str!`(scan.rs·golden_acceptance_s04_acc·golden_eval·golden_lower·golden_policy_params·golden_schema…)로 컴파일 시 포함 → **삭제 불가, 퇴역 판으로 남김** | 7 파일 확인 |
| Python 이 Rust 계산을 복제한 곳(배포 잡이 씀) | `market_data/indicators/daily_indicators.py`(wilder_atr·rsi·sma = indicators.rs 복제, company_analysis 가 사용) · `market_regime.py`(_sma·_wilder_smooth = regime.rs 복제, core_screen 경유) · `breadth_internals.py` · `specialists/_util.py sma` · `structure/swings.py` — IN-0011 "같은 규칙을 Python 으로 재구현 금지"의 잔여이며 `test_stockcore_kernel_parity.py:37-85` 가 이들을 **parity 오라클**로 씀 | — |
| `config/*.json` 8 | 전부 코드 참조 있음(2개는 Disabled semantic 잡만) | — |
| tests/ | `tests/unit` 475 `test_*.py`, integration 은 빈 패키지. **390 이 `stockbot.*` import**, 197 이 "예약 작업 도달 불가" 모듈을 import(100 은 그것만). `stockcore` 참조 50 | — |

**정리 묶음(삭제가 아니라 분류 — AGENTS §1·단순화 §4-1 안에서)**
- 묶음 0(근거 없이 지워도 되는 것): `US`·`src/`·`scratchpad/`·`ui/node_modules`·`egg-info`·`logs/*.log`·`mcp_research_poc/output`·`.codex-test-tmp`·`market_brief.py`·`app/scan/__init__.py`·유령 `__pycache__` 6 — 모두 참조 0.
- 묶음 A(스크립트와 함께): `run_weekly_review.py`·`run_retention.py`·plist 를 결정하면 65 파일/20,744줄이 "시험만"으로 내려감. 주간 회고(STRATEGY §13)가 Rust 로 간다는 결정은 아직 없음 → **정민님 결정 항목**.
- 묶음 B(시험과 함께): entry/·scenario/·specialists 27·adapters·learning quant 등 103 파일/30,964줄 + 시험 ≈100 파일 — Rust 가 같은 기능을 가진 것(`stock-strategy lifecycle`·`stock-data screen/patterns`)의 골든이 있으면 삭제, 없으면 "parity 기준선"으로 남김. `FENCED_MODULES`·`test_legacy_retirement.py:196` 갱신 동반.
- 묶음 C(Disabled 작업 운명): semantic 14 파일 — LLM 작업 복귀(개발 종료) 결정에 종속.
- 묶음 D: 예약 작업에 없는 scripts/ops 15·stockbot_io 8(oneoff-*.cmd 가 부를 수 있어 확인 뒤).
- 유지: 276 파일(분석·마켓·shared)·ACC 패키지·config 8·logs/.

### 7-3. 체계적으로 잡는 방안 (AGENTS §1 "이관 안 된 경로 추정 삭제 금지" · 단순화 §4-1 "대응 없는 옛 코드는 남김" 안에서)
1. **삭제는 '대응표'로만**: 영역마다 "지금 위치(file:fn) → 새 위치(표 행·특징 이름·코드)" 한 줄씩 적고, 대응이 있는 옛 코드만 같은 커밋에서 지운다(이미 규칙). 대응이 없는 것은 "의도적 제거(정민님 결정 근거)" 또는 "남김"으로 분류해 둘 다 표에 남긴다.
2. **중복 계산은 특징 레지스트리가 흡수**: SMA 3·ATR 9·VWAP 8·session_window 4 를 `registry.toml` 한 줄씩으로 — 정본 커널(stock-data) 하나, 나머지는 레지스트리 참조로 바꾸고 삭제. 재생 비교의 V-MERGE 라벨로 값 차이를 설명.
3. **사유 코드 문자열 → `Reason` enum**: `code =` 1,825 항목 레지스트리를 host/surface/measure 가 실제로 읽게 바꾸면 composition 의 문자열 리터럴 959개(distinct 589)가 컴파일 검사 대상이 된다(지금 소비 파일 5, host/surface 1).
4. **stock-host 를 쪼개는 기준은 줄 수가 아니라 의존 방향**: judge·features 가 host 를 import 하지 않는 것(이미 규칙)을 CI 정적 검사(의존 그래프)로 고정하고, runner.rs 가 "사건을 단계에 넣고 결과를 다음 단계로"만 남을 때까지 함수 단위로 옮긴다. 마지막 빌드 검수 항목에 runner.rs·manage.rs 줄 수와 fn 수를 숫자로.
5. **구 Python `stockbot/` 은 '도달 집합'으로 판정**: 배포 진입점(예약 작업 117 → `.cmd` → `.py`)에서 import 로 도달하는 모듈만 "유지", 나머지는 "parity 기준선(삭제 전 Rust 골든 대조용)" 또는 "도달 불가(정적)"로 표에 올린다. 런타임 미확인은 그렇게 적는다.
6. **worktree·브랜치·target 정리**: 통합 머리에 병합된 `wk/*` 브랜치의 worktree 는 설치 뒤 바로 제거(junction 해제 → cargo clean → worktree remove, 메모리 `cleanup-after-work`). 37 → 작업 세션 수 + 통합 1 + 빌드 1 + 재생 태그 1 수준으로.
7. **시험은 계약·불변식만**: `#[test]` 6,536 중 구현 세부를 따라 쓴 시험은 새 경계에 맞게 고쳐 쓰고(기대값 하향 금지), 표 성질 시험(막다른 상태 없음·보호 행 항상 존재·같은 입력 같은 행)으로 대체 — 단순화 §2-2.

## 8. 이 보고서가 확인하지 않은 것
- cargo·테스트·휠·pytest 실행 0 → "③ OK" 는 전부 "코드 존재, 미빌드".
- 09-29~10-12 Shadow 결과(백업에만 있음).
- env 파일은 아무도 읽지 않음. `C:\stock\etc\deploy.toml` 은 리드가 읽지 않았고, **에이전트 A 가 패키지 목록 줄(:24-32, 8 패키지·ACC 없음)만 읽어 보고**했다(계좌 필드·비밀 출력 없음). 운영 예약 작업 인자(실 deploy.toml 의 `[collector] ranks`·`OHLCV.M1` 표) 미확인.
- `plan/impl/STAGE-BOUNDARIES.md` 는 14:0x 판(c204e3a6d) 기준으로 인용했다. 이후 리드 세션이 J-S6-11(불타기 봉 가격 공급 → EXIT_WORKING 관문) 한 행을 더했다(14:40 2a826bd91, `git diff --stat` 2 insertions).
- 설치본 ① 의 코드 세부는 CODEMAP(rel/20261013)과 1일 차이가 있어 그대로 쓰지 않았다.
- 에이전트 결과는 file:line 표본 2~3개씩 직접 열어 확인한 뒤 싣는다(§6-4·§7-2).
