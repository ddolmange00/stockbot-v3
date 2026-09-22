# stockbot/shared — 기저 계층(계약·경로·유틸·순수 커널·KIS 읽기 스택)

트리의 **바닥**이다. 여기서 정의한 타입·경로·수학을 나머지 15개 패키지가 공유하며,
`shared` 는 상위 레이어를 **절대 import 하지 않는다**.

- 입력: 없음(기저) — 호출자가 값·경로·설정을 주입한다
- 출력: 검증된 값객체 · 경로 · 원자 파일 IO · 리스크·비용 수학 · KIS 조회 응답
- 소비자: `stockbot` 전 패키지 + `scripts` + `desktop` + `tests`

## contracts/ — 데이터 계약 (30)

프로세스를 넘나드는 데이터는 여기 스키마를 통과한다. 파싱 실패는 `*Error` 로 fail-loud.

- **스캔·후보**: `candidate_schema.py`(candidate.v1 SSOT — `CandidateItem`·`CandidateGrade`) · `scanner_models.py`(`BarData`→`ScoutResult`→`ClassifiedCandidate`→`ScoredCandidate`→`RankedCandidate`) · `instrument_evidence.py` · `strategy_catalog.py`(전략 정체성 선언 1곳) · `strategy_proposal.py`
- **시세·무결성**: `daily_bar.py` · `chart_series.py` · `feed_models.py`(`PriceSnapshot`·`DataFeedProtocol`) · `bar_integrity.py`(값객체 — 판정은 `../market_data/bar_integrity.py`) · `market_context.py`
- **시나리오·진입**: `scenario_match.py` · `entry_decision_schema.py`(`EntryAction`·`EntryDecision`) · `watchlist.py`
- **원장·포트폴리오**: `trade_journal.py`(청산·이벤트) · `event_reasons.py`(STR-19 포지션 이벤트 사유 어휘 — `EventReason` 코드·한국어 템플릿·차트 마커 + 순수 `render_reason()`; 원장엔 코드·숫자만 각인하고 문장은 소비 시 생성) · `core_book.py`·`us_core_book.py`(적립 체결 원장) · `portfolio_ledger.py`(목표·편입) · `core_screen.py`·`core_screen_deep.py`(스크린 스냅샷) · `shadow_comparison.py`(비교 arm)
- **분석·리서치**: `company_analysis.py` · `market_brief.py` · `us_research.py` · `broker_report.py` · `knowledge_item.py` · `experiment.py` · `grant_reconstruction.py`
- **표면·외부계좌**: `dashboard_state.py` · `external_broker_snapshot.py`(토스 관측 — 비실행 계약)

## quant/ — 순수 수학 커널 (8)

무IO·무네트워크·KR/US 공용. 같은 규칙의 다중 구현을 막으려 승격한 자리다.

| 파일 | 진입 | 소비자(실측) |
|---|---|---|
| `risk_sizer.py` | `RiskSizer` · `SizingParams` · `classify_market_cap_tier` · `final_size_multiplier` · `SizeMultInputs` · `SizeMultParams` · `plan_rr_ratio` | `app`, `entry`, `position`, `markets`, `learning` |
| `risk_metrics.py` | `value_at_risk` · `conditional_value_at_risk` · `max_drawdown` | `risk`, `learning`, `surface` |
| `slippage.py` | `size_aware_slippage_bps` · `compute_liquidity_cap` | `app`, `entry`, `execution`, `risk`, `scenario` |
| `trade_attribution.py` | `compute_mfe_mae` · `compute_trade_efficiency` | `app`, `execution`, `learning` |
| `limit_reaper.py` | `decide_stale_timeout` · `decide_plan_invalidation` · `decide_support_lost` | `app`, `entry`, `position` |
| `setup_geometry.py` | `apply_stop_atr_floor` · `plan_coordinate_fingerprint` | `scenario` |
| `candidate_grade.py` | `compute_candidate_grade`(4축 confluence A/B/C) | `strategies` |
| `_numeric.py` | 유한성 가드 · 역정규 CDF | `market_data`, `markets`, `position` |

## kis/ — 읽기 전용 KIS 스택 (7)

`auth.py`(`KisTokenManager`) · `transport.py`(`KisTransport`) · `client.py`(`KisReadOnlyClient` — **주문 미제출**) · `config.py`(`KisConfig`·`KisQuoteOnlyConfig` — 시세 전용 키에는 계좌 필드가 없다) · `rate_limiter.py`(`shared_limiter` 프로세스 공용 스로틀) · `order_records.py`(잔고·체결·예수금 파서) · `holiday_calendar.py`(KR 거래일 캘린더)

## utils/ — 프로세스 규율 (10)

`atomic_json.py`(`write_json`·`read_json_state`·`append_jsonl` — tmp→`os.replace`) · `file_lock.py`(단일 writer 락) · `env_loader.py`(`load_env`·`TraderEnvGuard`·`SurfaceEnvGuard`) · `time_utils.py`(`market_trading_date`·`is_kr_continuous_session`·`is_expired`) · `logging.py`(`get_logger`·JSON 포매터) · `log_partition.py`(날짜 파티션 jsonl) · `provenance.py`(`new_run_id`·`current_git_sha`) · `policy_lineage.py`(튜닝 코호트 분리) · `process_probe.py`(프로세스 식별) · `text_hygiene.py`(외부 텍스트 주입·비밀 오염 검출)

## 루트 모듈 (5)

`paths.py`(**경로 SSOT** — 상수 117개 + `resolve_*`/`*_path`/`*_dir` 리졸버) · `us_paths.py`(`data/us/` 4계층 상수) · `watchlist.py`(`WatchlistCurationStore` — 시장 공용 관심종목 원장) · `market_freshness.py`(관측 신선도 임계) · `local_llm.py`(로컬 LLM 엔드포인트 상수)

## 계약·불변식

- `legacy_retirement.py`: `STOCKBOT_TRADING_AUTHORITY=rust` 또는 **권위 루트 한 곳**의
  `rust-authority.v1`/`runtime.sqlite`/`execution.sqlite`가 구 Python 실행을 차단한다.
  권위 루트 = `authority_root()` = `paths.DATA_STATE_DIR`(env `DATA_STATE_DIR`, 상대값은
  저장소 루트 기준) **하나뿐**이다 — env 목록·cwd 폴백 없음. Rust host 의 state-directory 가
  다른 곳이면 `stock-runtime.exe --authority-root <그 루트>` 로 같은 곳에 마커를 쓴다.
  선택은 프로세스에서 되돌릴 수 없고, 마커 판독은 1초 TTL(래치 전에만) 이다.
  `RETIRED_MODULES`는 실행 import 목록이고 runner/tick/broker/position/kill 쓰기는 cached
  객체에서도 재검사한다 — 주문·결정 경계는 `require_legacy_authority`, 보호 청산·durable
  persist 경계는 `require_legacy_authority_for_protective_write`(판독 1회 재시도 뒤 거부).
  루트를 읽을 수 없으면 `AuthorityProbeError`(= 컷오버 주장 아님, 그래도 거부)다.
  `read_legacy_kill` 결과는 `legacy_only=true`, `runtime_authority=false`인 호환 표시뿐이다.
  검증: `tests/unit/test_legacy_retirement.py`(별도 인터프리터·임시 루트, 실제 비밀/주문 없음).

- `utils/redaction.py`: 로그·스냅샷 직렬화에서 **값**만 지운다(키는 보존 — 키를 지우면 서로
  다른 항목이 한 칸으로 합쳐져 진단이 사라진다). 자격 어휘는 **정규화 키 전체 일치**라
  `account_equity_krw`·`claim_token`·`decision_token`·`canonical_path` 같은 운영값은 남는다.
  `SecretValue`는 진단 payload 안에 이미 불투명 비밀을 들고 있는 호출자용 **opt-in 래퍼**이며
  현재 KIS 자격 보유자는 이것을 생산하지 않는다 — `kis/config.py`의 `KisConfig`/
  `KisQuoteOnlyConfig`가 `repr=False` + 자체 `redacted()`로 같은 결과를 내고 `Settings`는
  `_values`를 렌더링하지 않는다. 라벨 없는 임의 문자열은 휴리스틱으로 식별할 수 없으므로
  그런 비밀을 쥔 새 코드는 여기서 감싼다. `logging.RedactionFilter`가 루트 핸들러 전체에
  붙어 JSON·평문 두 경로와 traceback(`exc_text`)까지 검열한다.
  검증: `tests/unit/test_redaction.py`.

- **상위 의존 0** — 프로젝트 내 상위 레이어를 import 하지 않는다(third-party 는 허용).
- 새 영속 경로는 `paths.py` 에서만 정의한다(개별 아티팩트용 env 키 신설 금지).
- env 는 `load_env(명시 경로)` 만 쓴다. 자동 탐색 금지, 한 프로세스에 거래 가능 키 1종.
- 원장 쓰기는 `atomic_json` 의 tmp→`os.replace` 만 쓴다(crash-only 복구 전제).
- `kis/client.py` 는 조회 전용이다. 발주는 `../execution` 단일 지점.
- candidate.v1 은 `action`·`buy`·`sell`·`order_side`·`trade_eligible` 필드를 **금지**한다.

## 상태 파일

자기 상태를 쓰지 않는다(예외 = KIS 토큰 캐시 `kis/auth.py::token_cache_path`). 전 계층 경로 정의 = `paths.py` → `data/{state,ledger,learning,observe,inbox}`.

## 테스트

`tests/unit/` — `test_candidate_schema.py`, `test_atomic_json.py`, `test_env_loader.py`, `test_paths.py`, `test_risk_sizer.py`, `test_quant_risk_metrics.py`, `test_quant_slippage.py`, `test_quant_trade_attribution.py`, `test_limit_reaper.py`, `test_trade_journal.py`, `test_event_reasons.py`, `test_core_book.py`, `test_portfolio_ledger.py`, `test_time_utils.py`, `test_kis_{auth,client,config,rate_limiter,order_records}.py`

## 알려진 한계

- `contracts/grant_reconstruction.py` 의 확인된 소비자는 테스트뿐이다(measurement-only).
- `paths.py` 는 1,800줄대 단일 모듈이다 — 분할 계획 여부는 `미확인`.
- `quant/setup_geometry.py` 전용 테스트 파일은 확인한 범위에서 미발견(간접 커버 = `test_w2_plan_stability.py`).

## 관련 문서

`../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`
