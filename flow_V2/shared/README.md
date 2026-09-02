# shared 계층 — 기저 사전 (작동원리 한눈에 보기)

> **이 파일 = "shared 층의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> `trade/shared/` = **기저(base) 계층** — 계약(contracts)·read-only KIS 1차요소·영속 경로·순수 수치/유틸을
> 담는다. 코어(`observe/strategy/entry/risk/execute/manage/learn/infra`)와 표면(`surface/`·`dashboard/`)이
> 이 계층 위에 얹힌다(단방향 의존). 코드에 흩어진 docstring을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 현행 계획과 완료 조건 = [plan.md](plan.md). 과거 재설계 이력은 Git에 보존한다.

파일 수·줄 수 스냅샷은 구조 변경 때 즉시 낡으므로 유지하지 않는다. 현재 구성은 아래 코드 지도와
`find trade/shared -type f -name '*.py'` 결과로 확인한다.

## 0. 의존 방향 다이어그램

```
┌─────────────────────────────── trade/shared (기저 — 계층 위임 규칙) ───────────────────────────────┐
│                                                                                                    │
│   contracts/          indicators/        kis/              paths.py         quant/       utils/    │
│  (계층간 계약        (순수 ATR/RVOL     (read-only KIS     (data/ 4계층    (순수 측정   (env·atomic  │
│   dataclass)          Wilder 수식)       1차요소)           경로 SSOT)      프리미티브)   json·로깅)  │
│                                                                                                    │
└──────────────────────────────────────────┬───────────────────────────────────────────────────────┘
                                            │ (third-party: httpx 등 — 허용)
                    ┌───────────────────────┼────────────────────────────────┐
                    ▼                       ▼                                ▼
        trade/{observe,levels,strategy,entry,risk,execute,manage,learn,infra}  (코어)
                    │                                                          │
                    ▼                                                          ▼
        surface/{discord,telegram}                                       data/ 4계층
        dashboard/  (표면: shared 유틸·contracts·                    (state·ledger·learning·observe —
         learn 판독층만 소비, 실행 로직 금지)                            경로 SSOT=trade/shared/paths.py)
```

- **규칙(architecture.md)**: "기저 의존 0" = shared가 코어·표면을 **절대 import하지 않는다**(third-party
  라이브러리[`httpx` 등]는 허용 — [../../trade/shared/kis/auth.py:29](../../trade/shared/kis/auth.py) 등).
- **역의존 6건 해소됨(2026-07-12)**: 뿌리는 순수 어휘 모듈 3개가 코어 층에 잘못 거주한 것이었다 —
  `strategy_catalog`·`daily_bar` → **`trade/shared/contracts/`**, `market_session` → **`trade/shared/` 루트**로
  이동(`git mv`·이력 보존). 이제 `candidate_schema`·`grant_reconstruction`·`scanner_models`·`quant/market_regime`·
  `utils/time_utils`·`utils/log_partition`은 전부 shared 내부만 import한다. 재발 방지 = `tests/unit/test_layer_boundary.py::test_shared_never_imports_core`
  (AST 스캔으로 `trade/shared/**`의 코어 prefix import를 0으로 기계 강제 — 위반 시 파일·모듈 출력).

---

## 1. contracts — 계층 간 계약 — [../../trade/shared/contracts/](../../trade/shared/contracts/)

> 계층 경계를 넘는 데이터의 **단일 정의**(dataclass). "이 JSON/객체의 필드가 무엇인가"를 producer/consumer
> 양쪽이 재정의하지 않고 여기 하나만 본다.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **instrument_evidence** | scan/candidate/instrument의 불변 ID, PIT cutoff, source revision·health·coverage·결측·reject receipt 계약 | Phase 1 Research identity 폐회로 | [instrument_evidence.py](../../trade/shared/contracts/instrument_evidence.py) |
| **scenario_match** | 후보×playbook의 독립 scenario identity와 `SUPPORTED/REJECTED` 전수 결과, confirmation/invalidation/timeout/freshness machine predicate 계약 | Phase 1 bot-readable Research 계약 | [scenario_match.py](../../trade/shared/contracts/scenario_match.py) |
| **company_analysis** | 회사 정체성·근거문장·기간별 재무 3표·공시·가격/수급·뉴스를 하나의 evidence revision으로 묶고 매매 좌표를 구조적으로 제외 | Phase 2 빠른 요약/전체분석 공통 정본 | [company_analysis.py](../../trade/shared/contracts/company_analysis.py) |
| **analyze_symbol view** | 저장된 분석 1건 → Quick/Full 화면 투영(계산 0). `section_health`는 구획 **등급**만 주므로 "이 표가 왜 비었나"를 말할 수 없었다 → 2026-08-04 additive `section_blank_reasons`(구획, 사유) 추가 — producer가 `SourceEvidence.blank_reason`에 이미 적어 둔 문자열의 투영이고 새 판정은 0이다. 데스크 리포트의 신용잔고·수급·공매도 표가 rows=0일 때 사유 없이 사라지던 경로(KP-4.5① 변종)를 이 축이 닫는다. 옛 저장본은 빈 튜플 | KP-4.5① 변종 | [analyze_symbol.py](../../trade/application/analyze_symbol.py) |
| **market_brief** | KR 장전·장중·장마감 kind, session/sequence/cutoff, source snapshot·previous/supersedes identity와 섹션별 health를 고정하는 immutable briefing 계약 | Phase 2 증거 기반 Research 브리핑 | [market_brief.py](../../trade/shared/contracts/market_brief.py) |
| **candidate_schema** | candidate.v1 계약(SSOT) — observe가 쓰고 dashboard/discord가 읽는 "감시 계약서"(매수 신호 아님). FORBIDDEN 필드(action/buy/sell/order_side/trade_eligible) 화이트리스트 강제 + CANDIDATE_TYPE_ORDER 결정론 우선순위 | security.md candidate 계약(허용/금지 필드) | [candidate_schema.py:6](../../trade/shared/contracts/candidate_schema.py)·[candidate_schema.py:340](../../trade/shared/contracts/candidate_schema.py) |
| **feed_models** | PriceSnapshot(가격·VWAP·고저·누적거래량·VI상태) + DataFeedProtocol — watcher가 소비하는 라이브 시세 스냅샷 계약. 필드 대부분 Optional(KR/US 어댑터가 가진 것만 채움) | S0D X-3 VI(변동성완화장치) 게이트 | [feed_models.py:18](../../trade/shared/contracts/feed_models.py) |
| **dashboard_state** | dashboard_state.v1 — 대시보드는 순수 소비자, loop가 매 틱 조립해 atomic write. 시크릿 0(표시 데이터만) | Phase 4 dashboard 계약(producer=loop·consumer=dashboard) | [dashboard_state.py:1](../../trade/shared/contracts/dashboard_state.py)·[dashboard_state.py:25](../../trade/shared/contracts/dashboard_state.py) |
| **entry_decision_schema** | entry_decision.v1 — EntryDecider의 최종 판정(ENTER_*/QUEUE_PULLBACK/WATCH_TRIGGER/REJECT/BLOCK). action×qty×stop×limit×hard_block 불변식 표를 `__post_init__`이 강제(원칙 H 분기표) | run_id+decided_at_utc provenance([[feedback-traceability]]) | [entry_decision_schema.py:18-28](../../trade/shared/contracts/entry_decision_schema.py)·[entry_decision_schema.py:67](../../trade/shared/contracts/entry_decision_schema.py) |
| **market_context** | MarketContext — scan-level 시장 환경(board별 KOSPI/KOSDAQ sub-state + composite LABEL). 투자자 수급은 실제 board provider와 winning series 마지막 완료 거래일을 `flow_source/flow_asof_session`으로 함께 보존한다. hard_block은 거래소 객관 거래불가 4종만(하락장/패닉 비차단 — owner Q3 결정) | flow/03 layer_design·owner Q3("하락장=우량주 담을 기회") | [market_context.py](../../trade/shared/contracts/market_context.py) |
| **scanner_models** | BarData — 스캔 펀넬 DTO(원본 OHLCV+지표: ATR14·RVOL·avg_volume_20 등). board 필드로 KOSPI/KOSDAQ 소속 스탬프(소프트 사이징 축) | 안 B board별 시장 레짐 라우팅 | [scanner_models.py:14](../../trade/shared/contracts/scanner_models.py) |
| **trade_journal** | 청산-거래 원장 스키마 — EntrySnapshot(진입 시점 동결) vs ClosedOutcome(청산 후 산출) 분리로 look-ahead 구조 원천 차단. ClosedTrade가 둘+PnlAttribution/Excursions를 결합. U7-i부터 ClosedOutcome이 실제/계획 주당 R과 `RMultipleBasis`를 가산 보존해 KR/US·부분체결 코호트의 분모 의미를 각인한다(구 원장은 None 호환) | research/exit_attribution.md·trade_journal_standard.md | [trade_journal.py:8-14](../../trade/shared/contracts/trade_journal.py)·[trade_journal.py:211](../../trade/shared/contracts/trade_journal.py)·[trade_journal.py:288](../../trade/shared/contracts/trade_journal.py)·[trade_journal.py:345](../../trade/shared/contracts/trade_journal.py) |
| **grant_reconstruction** | 트레이더가 candidate의 engine_votes로부터 playbook grant를 **독립 재도출**해 scanner 판정과 비교(측정 전용 — 소비 미배선). tag∈engine_votes = byte-faithful proxy(재구현 아님) | 배선 ②-s2(2026-07-08 — 판정권 이관 전 단계) | [grant_reconstruction.py:1-9](../../trade/shared/contracts/grant_reconstruction.py)·[grant_reconstruction.py:52](../../trade/shared/contracts/grant_reconstruction.py) |
| **strategy_catalog** | 전략 정체성(playbook 어휘 + producer 파티션)의 **단일 선언 소스** — candidate_schema의 PLAYBOOK_ORDER·candidate_ranker의 grant 화이트리스트가 여기서 파생(수기 병렬 화이트리스트 드리프트 제거). DATA-ONLY(policy 0 — 정책은 strategy_spec) | 배선 ① 화이트리스트 파생 붕괴 | [strategy_catalog.py:1-18](../../trade/shared/contracts/strategy_catalog.py) *(2026-07-12 trade/strategy→shared/contracts 역의존 해소 이동)* |
| **daily_bar** | 일봉 OHLCV 정본 타입(DailyBar) — 스캔 펀넬·specialist·feed가 한 타입 공유(S1 이중정의 통일). ⚠️ parse는 당일 partial 봉을 최신 원소로 포함할 수 있음(KIS probe·소비자가 완료봉만) | S1 이중정의 통일 | [daily_bar.py:22](../../trade/shared/contracts/daily_bar.py) *(2026-07-12 trade/observe/market_data→shared/contracts 역의존 해소 이동)* |

*(+ contracts/__init__ — 완전 공백, 패키지 마커)*

---

## 2. kis — read-only KIS 1차요소 스택 (8파일, `__init__` 제외 7종) — [../../trade/shared/kis/](../../trade/shared/kis/)

> `v3_discord`(구)가 `v3_trader`(구)를 import 못 하던 프로세스 경계 때문에 양쪽이 공유하는 read-only KIS
> 1차요소(config·auth·transport·client)를 여기로 승격했다. **주문 제출 경로는 여기 없다**(`trade.execute`로
> 분리) — 상태 변경 코드 0. httpx 의존은 third-party 허용 예외([architecture.md](../../.claude/rules/architecture.md) 참조).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **config** | KIS 연결 불변사실(base URL·계정) + TR_ID 맵 해석. **2 트레이딩 모드**(paper=read-only shadow, order client 불가 / prod=live-order-capable, ENABLE_TRADING∧CONFIRM_LIVE_TRADING 이중 게이트 전엔 잠김). `KisQuoteOnlyConfig`는 계좌 필드 자체가 없어 주문 구조적 불가(P2-6 quote-split) | [[feedback-two-trading-modes-20260708]]·security.md P2-6 예외 | [config.py:8-14](../../trade/shared/kis/config.py)·[config.py:98](../../trade/shared/kis/config.py)·[config.py:191](../../trade/shared/kis/config.py) |
| **auth** | KIS OAuth 토큰 매니저 — 캐시·만료마진·재발급 쿨다운. httpx/httpcore 로거 음소거(비밀 URL 누출 차단)·토큰 절대 미로깅 | [[feedback-http-client-secret-leak]] | [auth.py:8-13](../../trade/shared/kis/auth.py) |
| **transport** | 인증 요청 공용 코어(read-only client·order client 공유) — Bearer 부착·rt_cd 정규화(KisApiError는 진단코드만 포함·시크릿 0)·rate-limit/token-expiry 유계 재시도. method-agnostic(GET/POST만, read/order 게이팅은 상위 소관) | project-order-path-hardening-20260612(memory: KisAuthError≠KisApiError escape 차단) | [transport.py:3-13](../../trade/shared/kis/transport.py)·[transport.py:27-40](../../trade/shared/kis/transport.py) |
| **client** | KIS read-only REST 클라이언트(query only — 주문경로 구조적 부재). balance inquiry + 라이브 필드명 실측(pdno/hldg_qty/pchs_avg_pric/prpr) | Phase 5D-1·"필드명은 라이브 paper API로 검증(원칙 A)" | [client.py:1-14](../../trade/shared/kis/client.py) |
| **order_records** | KIS raw-response 순수 파서(파산/현금/체결요약). paper 모의투자는 inquire-daily-ccld output1이 항상 빈값 → **잔고(balance holding)가 유일한 신뢰 가능 체결 신호**(daily-ccld output2 집계와 결합) | 2026-05-29 controlled paper probe(fixtures/kis) | [order_records.py:1-19](../../trade/shared/kis/order_records.py)·[order_records.py:65](../../trade/shared/kis/order_records.py) |
| **rate_limiter** | 프로세스당 1개 인스턴스로 공유되는 콜 스로틀 — REACTIVE 쿨다운(rate-limit 코드 수신 시 발동, 기본 ON) + PROACTIVE cap(옵션, 기본 OFF). 롤링 카운터(calls_in_window)가 P2-7 측정 분모 | P2-4/P2-7(EGW00201 process-wide brake) | [rate_limiter.py:1-33](../../trade/shared/kis/rate_limiter.py)·[rate_limiter.py:96](../../trade/shared/kis/rate_limiter.py) |
| **holiday_calendar** | KR 거래일 캘린더(KIS 국내휴장일조회 CTCA0903R) — 개장 여부의 권위 필드=`opnd_yn`(`tr_day_yn`은 주말도 Y라 부적합, 실측 함정). paper 키는 EGW02006 미지원 → honest-None(모름) fallback, 절대 날조 안 함 | 2026-06-13 probe(`scripts/probe_kis_holiday.py`) | [holiday_calendar.py:7-15](../../trade/shared/kis/holiday_calendar.py)·[holiday_calendar.py:58](../../trade/shared/kis/holiday_calendar.py) |

*(+ kis/__init__ — read-only 승격 배경 docstring: "소비자는 `trade.shared.kis.*` 직접 import, 구 재export shim은 S7-W1 청산" [kis/__init__.py:7-8](../../trade/shared/kis/__init__.py))*

---

## 3. paths.py — data/ 4계층 경로 SSOT (루트 1파일) — [../../trade/shared/paths.py](../../trade/shared/paths.py)

> D5(S7-W2) — 구 `shared/` 13개(+improvement 14번째) 산재 디렉토리를 `data/` 4계층으로 일원화한 **유일한
> 정의처**. 리터럴 경로를 여기 밖에서 재선언 금지 — 산재 재발 방지(research §1-4 "6개 진입점에 산재" 통점).

| 계층 | 경로 상수 | 용도 |
|---|---|---|
| **state** | `DATA_STATE_DIR = "data/state"` | 시나리오 큐·워치리스트·북(재기동 복구용 내부 영속) — `SCENARIO_QUEUE_FILENAME` 포함 |
| **ledger** | `DATA_LEDGER_DIR = "data/ledger"` | 체결·포지션·realized 원장 |
| **learning** | `DATA_LEARNING_DIR = "data/learning"` | thesis·측정·forward 학습 저널 |
| **observe** | `DATA_OBSERVE_DIR = "data/observe"` | 스캔 산출·reject·factor 관측 + Surface snapshot, redacted external broker snapshot/sync receipt, local external-position annotation |

- env 오버라이드 관례: 이 모듈은 **기본 상대경로 상수 + 조립 함수**만 제공, env 오버라이드는 호출자가
  계층 루트만 적용(`DATA_STATE_DIR` 등 4종) — 개별 아티팩트 env 키 신설 금지(산재 재발 방지)
  [paths.py:8-12](../../trade/shared/paths.py).
- **구 `SHARED_*` env 키는 부팅 fail-loud** — `utils/env_loader.reject_legacy_shared_dirs`가 4개 진입점
  (러너·runtime main·scan CLI·discord 표면)에서 검사
  [env_loader.py:86](../../trade/shared/utils/env_loader.py)).
- 모든 리졸버와 상수의 현재 공개 목록은 `__all__`([paths.py](../../trade/shared/paths.py))가 권위다. 외부 broker
  snapshot·event/attempt receipt·annotation도 observe 루트 아래 이 경로 SSOT로만 조립한다.

### 3-b. market_session — KRX+NXT 세션 캘린더 (루트 1파일) — [../../trade/shared/market_session.py](../../trade/shared/market_session.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **market_session** | tz-aware instant → SessionPhase/ScanProfile 분류 + 호출자 공급 거래일集합에서 최근 완료 세션 판정(외부 캘린더 미fetch·PURE). NXT(넥스트레이드) 12시간 스케줄 + KRX 세션 상수(KR_CONTINUOUS_OPEN/CLOSE·KST) 어휘 SSOT — time_utils·log_partition·scan_profile이 소비 | SCAN-1·NXT 2025-03-04 출범 | [market_session.py:116](../../trade/shared/market_session.py) *(2026-07-12 trade/observe/market_data→shared 루트 역의존 해소 이동 — paths.py 선례대로 도메인 어휘는 shared 루트)* |

### 3-c. watchlist — 시장 공용 관심종목 원장 (루트 1파일) — [../../trade/shared/watchlist.py](../../trade/shared/watchlist.py)

| 파일 | 뭘 하나 (원리) | 경계 | file:line |
|---|---|---|---|
| **watchlist** | KR/US 공용 `watchlist.json` 레코드 검증·원자 저장과 등록/재활성/제거/분류/prune 전이를 소유한다. 활성 레코드의 운영자 분류와 최초 provenance는 자동 갱신이 덮지 않으며, `core_admission_candidate`를 자동 수명 만료에서 보호하는 시장 공용 판정을 제공한다. | 시장별 선별 기준·전략 태그 해석은 상위 전략/실행 계층 소유이며 이 모듈은 주문·랭킹을 import하지 않는다. 코어도 명시적 기업가설 붕괴·운영자 제거는 허용한다. | [watchlist.py](../../trade/shared/watchlist.py) |

---

## 4. utils — 순수 유틸 (8파일, `__init__` 제외 7종) — [../../trade/shared/utils/](../../trade/shared/utils/)

> env 로딩·부트가드·crash-only I/O·로깅·시간·provenance — 상위 레이어 지식이 없는 저수준 primitive.
> (⚠️ `time_utils`·`log_partition` 2종은 §0 위반 표에 등재 — `trade.observe.market_data`를 import한다.)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **atomic_json** | atomic write(.tmp+os.replace, POSIX 원자적) + append-only JSONL. `JSON_STATE_READ_ERRORS`(OSError/ValueError/TypeError/RecursionError) 단일 정의로 kill_switch·trading_arm의 fail-safe 읽기가 서로 벌어지지 않게 고정 | project-killswitch-failsafe-read-20260613(구 좁은 catch가 예외 이스케이프시킨 사고) | [atomic_json.py:1-6](../../trade/shared/utils/atomic_json.py)·[atomic_json.py:23-32](../../trade/shared/utils/atomic_json.py) |
| **env_loader** | `load_env(explicit_path)` 명시경로 전용(자동탐색 금지) + 3 부트가드: `SurfaceEnvGuard`(KIS_ 전 prefix + ENABLE_TRADING 거부 — 표면 완전 무키) · `TraderEnvGuard`(KIS_ENV paper/prod 정합·prod+ENABLE_TRADING엔 CONFIRM_LIVE_TRADING 필수) · `reject_legacy_shared_dirs`(구 SHARED_* env 거부) | security.md 표면/트레이더 부트가드 | [env_loader.py:8-12](../../trade/shared/utils/env_loader.py)·[env_loader.py:227](../../trade/shared/utils/env_loader.py)·[env_loader.py:256](../../trade/shared/utils/env_loader.py)·[env_loader.py:86](../../trade/shared/utils/env_loader.py) |
| **logging** | JSON 라인 구조화 로깅(`JsonFormatter`) — 표준 LogRecord 인스턴스 속성만 제외하고 `extra` 키만 부착(구 버그: CLASS dict 빼서 인스턴스 속성이 전부 새던 것 수정) | V3 로깅 통일 규칙(원칙 D `print()` 금지) | [logging.py:16-21](../../trade/shared/utils/logging.py) |
| **time_utils** | UTC 시간 유틸 + 시장별 타임존 맵(KR=Asia/Seoul). `trade.shared.market_session`에서 KR 세션 상수(KR_CONTINUOUS_OPEN/CLOSE)·TradingDayCalendar를 import(shared 내부 — 경계 정상) | KST 세션 vs UTC "오늘" 불일치 차단(premarket 후보 파일 same-day 판정) | [time_utils.py:7-13](../../trade/shared/utils/time_utils.py)·[time_utils.py:15-17](../../trade/shared/utils/time_utils.py) |
| **provenance** | run_id/git sha 등 추적성 primitive만(계약 타입 없음 — "utils → contracts 없음" 단방향 명시) | [[feedback-traceability]](V2 파일 추적불가 사고) | [provenance.py:1-13](../../trade/shared/utils/provenance.py) |
| **kr_tick** | KRX 호가가격단위(tick size) 7밴드 — 2023-01-25 개편 후 코스피/코스닥/코넥스/NXT 동일 격자. 최종 권위=KIS API 수용 여부(probe로 확정 필요) | Samsung POP+Hanwha 공지 교차검증(2026-06-13) | [kr_tick.py:1-23](../../trade/shared/utils/kr_tick.py) |
| **log_partition** | append-only jsonl 날짜파티션 파일명(`<stem>-YYYY-MM-DD.jsonl`) + span-glob 1소스(trade_events·risk_score·rvol_band·alerts·reconciliation 공용). `trade.shared.market_session.KST` import(shared 내부 — 경계 정상) | flow D4 retention(닫힌 날짜=immutable 압축 전제) | [log_partition.py:1-11](../../trade/shared/utils/log_partition.py)·[log_partition.py:19](../../trade/shared/utils/log_partition.py) |

*(+ utils/__init__ — 완전 공백, 패키지 마커)*

---

## 5. indicators — 순수 지표 수식 (2파일, `__init__` 제외 1종) — [../../trade/shared/indicators/](../../trade/shared/indicators/)

> ⚠️ 원 작업지시서 목록 외 추가 발견 그룹(전수 매핑 — 원칙 A/E). ATR/RVOL 등 라이브 루프가 요구하는 두
> 지표 게이트의 **단일 구현**(discord scanner·trader feed·backtest·report 전부 동일 값 사용).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **daily_indicators** | Wilder ATR(14)(RMA·TR=max(H-L,\|H-PC\|,\|L-PC\|)) + avg_volume(RVOL 베이스라인) + Wilder RSI. Honest-None 계약 — 입력 불충분/비유한이면 값 날조 대신 None(no-entry 경로로 전파, V2 vwap 사고 재발 방지) | V2 구현 검증(Wilder 1978 RMA 공식) | [daily_indicators.py:1-16](../../trade/shared/indicators/daily_indicators.py) |

*(+ indicators/__init__ — "engine/shared/로 승격, 단일 ATR" 배경 docstring [indicators/__init__.py:1-6](../../trade/shared/indicators/__init__.py))*

---

## 6. quant — 순수 측정 프리미티브 (23파일, `__init__` 제외 22종) — [../../trade/shared/quant/](../../trade/shared/quant/)

> ⚠️ 원 작업지시서 목록 외 추가 발견 그룹(전수 매핑). "측정(measurement)이지 게이트 아님"(원칙 G) — 봇
> 파라미터를 자동으로 뒤집지 않는 순수 수식뿐. stdlib 전용(외부 API 0) + 상위 레이어 비의존이 설계 의도
> (`market_regime.py`는 `trade.shared.contracts.daily_bar`를 import — shared 내부 경계 정상, 2026-07-12 이동 후).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **_numeric** | `_finite`(bool 오인 차단) 등 quant 전역에서 5곳 중복되던 수치 primitive 통합(과거 byte-identical 사본 드리프트 위험 제거) | dedup 감사(중복 verbatim 확인) | [_numeric.py:1-13](../../trade/shared/quant/_numeric.py) |
| **backtest** | signal-labeling + net-of-cost 집계 코어 — triple_barrier(어느 배리어 먼저 닿았나) + cost_model(왕복비용 차감)을 결합. "win" = **NET 양수**(gross 상단터치 ≠ 승리) | T3/AB-0001 백테스트 substrate | [backtest.py:1-11](../../trade/shared/quant/backtest.py) |
| **chandelier** | Chandelier ATR 트레일링 스톱(Chuck LeBeau) — look-ahead-safe forward labeler(bar t 스톱은 0..t 봉만 사용). tier별 atr_mult(micro 1.7~mega 3.0, V2 TIER_ATR_MULT verbatim) | V2 `engine/chandelier_exit.py` 이관 | [chandelier.py:1-20](../../trade/shared/quant/chandelier.py) |
| **swings** | 완료 일봉 causal ATR-normalized zigzag — reversal 확정 전 active leg 미방출, KR/US 공용 swing SSOT | 구 `trade/levels/producers/_swings.py` 순수 구현을 base kernel로 승격; 구 경로는 호환 재수출 | [swings.py](../../trade/shared/quant/swings.py) |
| **cost_model** | KR 현물 왕복비용 모델(수수료 양측+증권거래세 매도측+슬리피지) — PaperBroker와 scanner측 forward verdict가 **동일 소스** 공유(구: scanner가 비용모델 접근 불가해 GROSS로 낙관측정하던 결함 해소) | Codex parity review 2026-06-08(PaperBrokerParams↔DEFAULT_KR_COST 필드일치) | [cost_model.py:1-16](../../trade/shared/quant/cost_model.py) |
| **cross_validation** | walk-forward + purged/embargoed CPCV(López de Prado) — forward-looking 라벨의 train/test 경계 누수(purge)·시리얼 상관 누수(embargo) 차단 인덱스 math | Advances in Financial ML Ch.7 | [cross_validation.py:1-20](../../trade/shared/quant/cross_validation.py) |
| **information_coefficient** | Rank-IC(Spearman, tie-averaging 정확 구현) + ICIR — 연속 점수가 forward return과 순위상관하는지(Grinold-Kahn). V2 stdlib ordinal-rank 편향 수정 | Grinold-Kahn Active Portfolio Management | [information_coefficient.py:1-19](../../trade/shared/quant/information_coefficient.py) |
| **market_regime** | index(KOSPI/KOSDAQ) OHLCV → trend/volatility 분류(SMA·Wilder ADX·Donchian). 완료봉만(look-ahead-safe, 호출자 보장). `trade.shared.contracts.daily_bar` import(shared 내부 — 경계 정상) | flow/03 market_regime_substate.md | [market_regime.py:1-9](../../trade/shared/quant/market_regime.py)·[market_regime.py:17](../../trade/shared/quant/market_regime.py) |
| **multi_horizon** | 동일 forward path를 다중 호라이즌{1,3,5,10}으로 재라벨(재fetch 0, truncation만 — 호라이즌 짧을수록 미래데이터 strictly less) | V3-EXCELLENCE(edge가 사는 최적 보유기간 탐색) | [multi_horizon.py:1-16](../../trade/shared/quant/multi_horizon.py) |
| **multiple_testing** | Binomial exact tail p-value + BH/BHY FDR q-value — 다중 태그 검정 시 우연한 lift를 가짜 edge로 승격 차단(BHY=상관 태그에 안전한 기본값) | V2 버그 재발 방지(BHY dict 0-인덱싱 KeyError) | [multiple_testing.py:1-19](../../trade/shared/quant/multiple_testing.py) |
| **overfitting** | Deflated Sharpe Ratio(Bailey & López de Prado 2014) + PBO(CSCV, 2017) — N개 설정 중 최선 선택 시 인플레이트되는 Sharpe를 보정 | Bailey/LdP 논문 2종 | [overfitting.py:1-16](../../trade/shared/quant/overfitting.py) |
| **risk_metrics** | VaR/CVaR(historical+parametric)·max-drawdown·drawdown_throttle(Bridgewater 1/3 rule) — 왼쪽 꼬리·peak-to-trough 측정(Sharpe가 못 보는 부분) | Rockafellar-Uryasev 2000·V2 utils/cvar·drawdown_state 이관 | [risk_metrics.py:1-20](../../trade/shared/quant/risk_metrics.py) |
| **slippage** | 사이즈/유동성 인지 슬리피지 — half-spread + Almgren-Chriss taker impact + Bouchaud sqrt-law(참여율 제곱근). cost_model의 flat 슬리피지를 대체하지 않고 가산(size-aware 옵션) | Almgren-Chriss 2000·Bouchaud sqrt law | [slippage.py:1-20](../../trade/shared/quant/slippage.py) |
| **stratified_test** | day-clustering 보정 exact stratified 2x2(Cochran-Mantel-Haenszel 아날로그) — 같은 forward_date 후보들의 상관 outcome을 pooled binomial이 과소평가하는 문제(regime-timing을 개별종목 edge로 착각) 교정 | owner 2026-06-14 지시 + sector-edge-measurement 워크플로우 | [stratified_test.py:1-19](../../trade/shared/quant/stratified_test.py) |
| **trade_attribution** | per-trade MFE/MAE(Sweeney 1996) + entry feature snapshot — R-정규화(초기 리스크 대비). V2 stateful 트래커에서 순수 수식만 추출(JSONL I/O는 제외) | Sweeney 1996·V2 `utils/trade_attribution.py` | [trade_attribution.py:1-19](../../trade/shared/quant/trade_attribution.py) |
| **trade_journal_cohort** | ClosedTrade[] → setup_archetype별 expectancy_R/SQN/profit_factor/payoff/win_rate/net_R 집계. 소표본 shrinkage(전체평균으로 수축) — family_scores 가중은 forward 유의성 검정 통과 후(원칙 G measure-then-weight) | flow/10 ④ 학습루프 스키마 | [trade_journal_cohort.py:1-11](../../trade/shared/quant/trade_journal_cohort.py) |
| **triple_barrier** | 세 배리어(익절%/손절%/시간만료) 중 first-touch 라벨링 — window-max(낙관편향) 대체. 같은 봉 양쪽 관통 시 보수적으로 하단(adverse) 우선 | López de Prado triple-barrier method | [triple_barrier.py:1-13](../../trade/shared/quant/triple_barrier.py) |

*(+ quant/__init__ — 완전 공백, 패키지 마커)*

---

## 7. 의존방향 역의존 6건 — 해소됨 (2026-07-12)

> **뿌리 = 순수 어휘 모듈 3개가 코어 층에 잘못 거주.** import 0(dataclasses/stdlib만)인데 코어 폴더에
> 있어, shared/contracts가 그것들을 가져오려면 상위 레이어를 import해야 했다. 세 모듈을 shared로 이동해
> 화살표를 정상화했다(`git mv`·이력 보존). 이제 아래 6개 import는 전부 shared 내부 참조다.

| # | shared 파일 | import 대상(이동 후) | 상태 |
|---|---|---|---|
| 1 | [candidate_schema.py:17](../../trade/shared/contracts/candidate_schema.py) | `trade.shared.contracts.strategy_catalog.derive_playbook_order` | ✅ shared 내부 |
| 2 | [grant_reconstruction.py:33-36](../../trade/shared/contracts/grant_reconstruction.py) | `trade.shared.contracts.strategy_catalog.{derive_grant_trigger_map,derive_unreconstructable_playbooks}` | ✅ shared 내부 |
| 3 | [scanner_models.py:10](../../trade/shared/contracts/scanner_models.py) | `trade.shared.contracts.daily_bar.DailyBar` | ✅ shared 내부 |
| 4 | [quant/market_regime.py:17](../../trade/shared/quant/market_regime.py) | `trade.shared.contracts.daily_bar.DailyBar` | ✅ shared 내부 |
| 5 | [utils/time_utils.py:7-13](../../trade/shared/utils/time_utils.py) | `trade.shared.market_session.{KR_CONTINUOUS_CLOSE,KR_CONTINUOUS_OPEN,TradingDayCalendar}` | ✅ shared 내부 |
| 6 | [utils/log_partition.py:19](../../trade/shared/utils/log_partition.py) | `trade.shared.market_session.KST` | ✅ shared 내부 |

- 해소 메커니즘: `strategy_catalog`·`daily_bar` → `trade/shared/contracts/`, `market_session` → `trade/shared/` 루트 이동.
- 재발 방지 가드: [tests/unit/test_layer_boundary.py](../../tests/unit/test_layer_boundary.py)`::test_shared_never_imports_core`
  — `trade/shared/**` 전 .py의 AST import를 스캔해 코어 prefix(observe·levels·strategy·entry·risk·execute·manage·learn·infra) 0을 기계 강제.

---

## 부록 — 코드 SSOT 지도

| 그룹 | 파일 | 역할 |
|---|---|---|
| 계층 간 계약 | [contracts/](../../trade/shared/contracts/) | candidate·instrument evidence(member report revisions 포함)·CompanyAnalysis·ScenarioMatchSet·feed·dashboard·entry_decision·market_context·scanner·trade_journal·grant_reconstruction |
| 순수 지표 | [indicators/daily_indicators.py](../../trade/shared/indicators/daily_indicators.py) | Wilder ATR/RVOL/RSI 단일 구현 |
| read-only KIS 스택 | [kis/](../../trade/shared/kis/) | config·auth·transport·client·order_records·rate_limiter·holiday_calendar |
| 영속 경로 SSOT | [paths.py](../../trade/shared/paths.py) | data/ 4계층, observe/company_analysis per-symbol, analysis/evaluation job 안전 경로 리졸버 |
| 순수 측정 프리미티브 | [quant/](../../trade/shared/quant/) | backtest·chandelier·swings·cost_model·risk_metrics·slippage·overfitting 등 22종 |
| 유틸(env·I/O·로깅·시간) | [utils/](../../trade/shared/utils/) | atomic_json·env_loader(부트가드 3종)·logging·time_utils·provenance·kr_tick·log_partition |
