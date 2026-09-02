# surface 계층 — 운영표면 사전 (discord·telegram, 무키·표시 전용)

> **이 파일 = "운영표면의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> surface 는 트레이드 코어(`trade/`)가 아니라 프로젝트 최상위 별도 트리(`surface/`)다 — **①커맨드 표시(discord)
> ②알림 전송(telegram)** 만 담당하고, 스캔·주문·큐레이션 실행 능력은 **구조적으로 0**이다(SurfaceEnvGuard 무키
> 강제 + 경계 AST 테스트). 코어에서 나온 산출물(candidate.v1·dashboard.json·thesis store·shadow trade_events)을
> **읽기만** 하고, 사용자 조작(재스캔·워치 등록/제거)은 **요청 마커 파일**로만 코어(트레이드 러너)에 되돌린다.
> 코드에 흩어진 docstring을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 현행 계획과 완료 조건 = [plan.md](plan.md). 도메인 red line은
> [security.md](../../.claude/rules/security.md)와 [architecture.md](../../.claude/rules/architecture.md)를 따른다.

파일 수·줄 수 스냅샷은 유지하지 않는다. 현재 구성은 아래 코드 지도와
`find surface -type f -name '*.py'` 결과로 확인한다. dashboard는 별도 최상위 모듈이다.
데스크 정본은 `GET /desk`, 브리핑·분석·포폴·섀도우·저장·LLM의 코드 경로 미러는 `GET /atlas`.

## 0. 표면 경계 다이어그램 (무키 · 무주문 · 편도)

```
┌────────────────────── trade 러너 (KIS 키 보유·유일 실행 프로세스) ──────────────────────┐
│  observe/candidate_writer → candidate.v1 JSON (data/observe)                          │
│  runtime/loop → dashboard.json (data/state) · counterfactual trade_events (data/ledger) │
│  learn/thesis_store → WatchlistStore (data/learning)                                   │
│  infra.surface_requests.consume_requests() ◀── 요청 마커 drain(주기적)                  │
└───────────────────────────────────┬─────────────────────────────────────────────────────┘
                    │ export 파일(read-only 직독)              ▲ 요청 마커(write-only)
                    ▼                                          │
┌────────────────────────── surface/discord (SurfaceEnvGuard 무키 부트) ──────────────────┐
│  /scan            candidate.v1 READ                                                     │
│  /scan refresh    surface_requests.write_request() → scan-request 마커                  │
│  /watch_add·remove surface_requests.write_request() → watchlist-request 마커             │
│  /watchlist·/journal·/health·/pnl·/engines·/brief  READ-ONLY (thesis·dashboard.json·     │
│                    shadow trade_events·candidate.v1 + engine 레지스트리)                  │
└───────────────────────────────────────────────────────────────────────────────────────┘
┌────────────────────────── surface/telegram (in-process 알림 sink) ──────────────────────┐
│  trade.infra.notify.make_alert_sink() 이 주입받는 send 구현체(별도 프로세스 아님)          │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

- **경계 불변식 2종**(AST 정적 스캔, [test_process_boundary.py](../../tests/unit/test_process_boundary.py)):
  ① 코어(`trade/`) ↛ `surface.discord`(코어는 headless 가동 가능해야 함 — discord는 별도 프로세스).
  ② `surface.discord` ↛ 주문경로(`trade.execute`·`trade.risk`·`trade.infra.{runtime,runner,scan_runner}`
  — 5 prefix, S6 검수 F5로 3→5 확대). `surface.telegram`은 이 경계 밖(별도 프로세스가 아니라 코어가
  주입받는 in-process sink)이라 의도적으로 제외.
- **무키 강제**: `SurfaceEnvGuard.check()`가 `KIS_` prefix 전체(계좌·앱키·QUOTE_*·ENV·BASE_URL) +
  `ENABLE_TRADING=true`를 부트 시 거부(fail-loud). discord 프로세스는 스캔·주문 능력이 구조적으로 없다.
- candidate.v1·dashboard.json·thesis 파일은 **매수 신호 아님**(표시·측정용). 진입 권위는 시나리오 큐(코어
  in-process, S4) — surface는 그 산출을 읽을 뿐 결정에 관여하지 않는다.

---

## 1. discord — 커맨드·브리핑·포매터·LLM advisor (15파일, 실 모듈 9 + 마커 6) — [../../surface/discord/](../../surface/discord/)

### 1-1. 부트·커맨드 (3파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **main** | keyless 부트 시퀀스(`--env-file` 명시경로 → `load_env` → `SurfaceEnvGuard.check` → `reject_legacy_shared_dirs` → discord.py 봇 기동) — DATA_STATE/OBSERVE/LEDGER/LEARNING_DIR 계층 키로 코어와 **동일한 data/ 4계층 루트**를 read-only 로 해석(D5 SSOT 공유), CWD 상이 시 마커 조용한 no-op 위험을 절대경로 로그로 표면화(S6 검수 F4) | S6-B 무키 재설계·D5 이관 | [main.py:1](../../surface/discord/main.py) |
| **bot/commands/scan** | `/scan`(READ: candidate.v1 파일을 market/mode/date로 직독 → embed) · `/scan refresh:true`(keyless라 라이브 스캔 직접 불가 → `surface_requests.write_request`로 스캔요청 마커만 write, 러너가 drain·실행) | S6-B2 요청 마커 경계 | [scan.py:1](../../surface/discord/bot/commands/scan.py) |
| **bot/commands/ops** | `/watchlist·/journal·/health·/pnl·/engines·/brief`(전부 read-only — thesis store·dashboard.json·shadow counterfactual trade_events·candidate.v1·EngineToggleConfig 직독) + `/watch_add·/watch_remove`(큐레이션 write 능력 없음 → 마커 write만, 빈 심볼 이중방어) | P8-4·R7-D2 Gen2 shadow 집계 이관 | [ops.py:1](../../surface/discord/bot/commands/ops.py) |

### 1-2. 브리핑 (2파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **brief_writer** | candidate 자체 사실만으로 7섹션(판단/근거/진입조건/무효화/리스크/데이터품질/다음관찰) 결정론 조립 — 빈 사실은 "정보 없음"(날조 금지, 원칙 A) + 옵션 LLM `llm_summary`(advisor 없거나 실패 시 None이어도 브리핑은 완결) | P8-1 | [brief_writer.py:1](../../surface/discord/brief_writer.py) |
| **contracts/candidate_brief** | `candidate_brief.v1` 계약 — candidate.v1과 동일한 금지필드 집합(`action/buy/sell/order_side/trade_eligible/entry_signal/buy_signal/order_type`)을 `from_dict`에서 강제 거부, schema_version 불일치 fail-loud | security.md "Candidate 파일 계약" 승계 | [candidate_brief.py:1](../../surface/discord/contracts/candidate_brief.py) |

### 1-3. 포매터 — 순수 dict 변환(discord 미의존·유닛테스트 가능) (3파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **formatters/discord_scan_formatter** | CandidateFile → embed dict — Discord 하드리밋(field value 1024·name 256·최대 25) 강제, key_levels/playbook/risk_flags 비-None만 렌더 | Discord API embed 리밋 | [discord_scan_formatter.py:1](../../surface/discord/formatters/discord_scan_formatter.py) |
| **formatters/brief_formatter** | CandidateBrief → embed dict(7필드) / plain-text(telegram·대시보드·로그 공용) | P8-1 | [brief_formatter.py:1](../../surface/discord/formatters/brief_formatter.py) |
| **formatters/ops_formatter** | watchlist/journal/health/pnl/engines 각 embed — R7-D3 tri-state 정직 표시(`_pct`/`_armed`가 생산자 미배선 값을 조작된 0/false 아닌 `"—"`로 표시), pnl은 gross 전용(net=None 정직, 비용 미배선) | P8-4·R7-D2·R7-D3 | [ops_formatter.py:1](../../surface/discord/formatters/ops_formatter.py) |

### 1-4. LLM advisor (1파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **llm/ollama_advisor** | 브리핑 사실만 입력받아 2~3문장 한국어 설명 생성(fail-soft — daemon 다운/timeout/모델 미설치 전부 None) — 시스템 프롬프트가 매매지시·확신·목표가 단정을 명시적으로 금지(architecture.md "Ollama=Advisor, 최종 주문권자 아님"), 출력 길이 하드캡(num_predict+chars_cap) | P8-1·아키텍처 Ollama 역할 | [ollama_advisor.py:1](../../surface/discord/llm/ollama_advisor.py) |

*(+ `__init__.py` 마커 6개: `discord/__init__`[패키지명 `surface.discord`인 이유=설치 discord.py shadow 회피 —
[discord/__init__.py:1](../../surface/discord/__init__.py)] · `bot/__init__` · `bot/commands/__init__`[동작 없음] ·
`contracts/__init__`[[contracts/__init__.py:1](../../surface/discord/contracts/__init__.py)] · `formatters/__init__`[동작 없음] ·
`llm/__init__`[재export — [llm/__init__.py:1](../../surface/discord/llm/__init__.py)])*

---

## 2. telegram — 알림 전송 (2파일, 실 모듈 1 + 마커 1) — [../../surface/telegram/](../../surface/telegram/)

> **별도 프로세스가 아니라 in-process sink**: 코어의 채널중립 `trade.infra.notify.make_alert_sink()`가
> 주입받는 `notify: Callable[[str], bool]` 구현체 중 하나가 이 모듈의 `TelegramNotifier.send`다(§0
> 경계 다이어그램에서 discord와 달리 AST 경계 테스트 대상 밖인 이유).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **notifier — TelegramNotifier** | 토큰/chat_id 플레이스홀더 감지 시 disabled(무-크래시 no-op) · httpx 로거를 WARNING 이상으로 올려 URL(토큰 내장)이 INFO 로그로 새는 것 차단 · 전송 실패는 절대 raise 안 함(에러 문자열만, url/token 제외) | P1-1 안전계약(secret 미로깅·never-raise) | [notifier.py:60](../../surface/telegram/notifier.py) |
| **notifier — BackgroundNotifier** | 논블로킹 bounded queue. stable ID·status·attempt·detail 구조 outcome을 runner/observe/order partition receipt에 영속하고 queue full/disabled/exception도 원인별 FAILED로 표면화. `flush()`는 timeout 성공 여부를 반환하며 alert 본문은 `alerts.jsonl`에 먼저 기록됨 | P1-1·SH-6.4 | [notifier.py](../../surface/telegram/notifier.py) |

일일 digest는 날짜·mode 기반 안정 message ID를 사용해 최대 3회 동기 재시도하고 실패 attempt도 각각 영속하며, SENT receipt가 이미 있으면
재발송하지 않는다. Telegram 설정 상태에서 terminal 실패면 프로세스 exit 1이며 stdout-only 실행은 exit 0이다.

*(+ `telegram/__init__` 재export 마커 — [telegram/__init__.py:1](../../surface/telegram/__init__.py))*

---

## 3. 무키 가드 · 요청 마커 · 경계 테스트 (코어측 계약 — surface가 준수하는 대상)

> surface 자체는 이 계약의 **소비자**다(가드는 코어 유틸에 정의, 마커 프로토콜은 코어 모듈에 정의) — 표시를
> 위해 함께 실어 무키·편도 주장을 file:line으로 뒷받침한다.

| 계약 | 뭘 하나 (원리) | file:line |
|---|---|---|
| **SurfaceEnvGuard** | `settings`의 모든 키를 스캔해 `KIS_` prefix 하나라도 있으면(계좌·앱키·QUOTE_* 포함 전 네임스페이스) `BootGuardError` — `ENABLE_TRADING=true`도 별도 거부. 트레이드 러너(`TraderEnvGuard`)는 KIS 키를 **요구**하는 반면 이 가드는 **정확히 반대**(0건 강제) | [env_loader.py:227](../../trade/shared/utils/env_loader.py) (check: [:243](../../trade/shared/utils/env_loader.py)) |
| **reject_legacy_shared_dirs** | 구 `SHARED_*` env 키가 하나라도 있으면 부팅 거부 — D5 이관(`shared/`→`data/` 4계층) 후 코드가 신 키만 읽어 조용한 이원화(구 경로를 운영자가 보는데 실제 쓰기는 신 경로)로 새지 않게 fail-loud | [env_loader.py:86](../../trade/shared/utils/env_loader.py) |
| **surface_requests.write_request** | `<UTC초정밀타임스탬프>-<uuid8>.json` 사전순=시각순 정렬 원자적 write — discord `/scan refresh`·`/watch_add`·`/watch_remove`가 쓰는 유일한 진입점 | [surface_requests.py:25](../../trade/infra/surface_requests.py) |
| **surface_requests.consume_requests** | 트레이드 러너가 요청 디렉토리를 시각순 drain — 손상/핸들러실패 마커도 **삭제**(best-effort-once, poison-loop 방지 — side-channel 유실이 매매 tick을 절대 막지 않는다는 원칙) | [surface_requests.py:37](../../trade/infra/surface_requests.py) |
| **make_alert_sink** | 코어의 채널중립 CRITICAL 알림 조립 — `log.critical` → durable JSONL append → `notify`(telegram 등) fan-out 순서 고정(durable-before-notify, 느린/실패한 notify가 기록을 못 잃게) · 절대 raise 안 함 | [notify.py:21](../../trade/infra/notify.py) |
| **test_trade_core_never_imports_discord_surface** | AST로 `trade/**/*.py`가 `surface.discord`(하위 포함) import하지 않음을 정적 증명 | [test_process_boundary.py:57](../../tests/unit/test_process_boundary.py) |
| **test_discord_surface_holds_no_order_capability** | AST로 `surface/discord/**/*.py`가 `trade.execute`·`trade.risk`·`trade.infra.{runtime,runner,scan_runner}` 5 prefix를 import하지 않음을 정적 증명(S6 검수 F5: 3→5 prefix 확대) | [test_process_boundary.py:67](../../tests/unit/test_process_boundary.py) |
| **test_boundary_scans_are_not_vacuous** | 위 두 정적 스캔이 빈 rglob(잘못된 root)로 트리비얼 통과하지 않도록 두 root 모두 `*.py`를 실제로 보유함을 pin | [test_process_boundary.py:78](../../tests/unit/test_process_boundary.py) |

---

## 4. dashboard/ — 웹 표시 (별도 top-level, surface 카운트 밖 — 간단 언급)

`dashboard/`는 `surface/`와 물리적으로 분리된 최상위 트리이며(architecture.md 의존성 방향 다이어그램의
`surface/{discord,telegram}·dashboard/` 병렬 표면 층), discord처럼 코어 산출을 **직독**한다.
`dashboard/surface_reader.py`가 트레이드 러너가 주기적으로 조립해 쓰는 단일 export
`surface_snapshot.v1`(생산자=`trade.infra.surface_export`)을 읽어 offline/broken/live 3분기로
honest-blank 렌더한다(부재=봇 export 전, 손상=구스키마/깨짐 — 둘 다 날조 없이 사유 표시) —
[surface_reader.py:1](../../dashboard/surface_reader.py). 코드 수정 0 원칙상 이 문서에서는 포인터만 남기고
파일별 표는 만들지 않는다(요청 범위 = surface/).

---

### RD-8.18 LLM 귀인 표면 (2026-08-09)

`dashboard/cohort_reader.py`는 EOD 리포트의 `llm_arm_cohorts`, `llm_lineage_cohorts`,
`llm_comparison`을 재계산 없이 직독한다. 측정 탭과 Desk 포트폴리오 카드가 selected/baseline/non-selected
표본수, model·prompt·facts 계보, multiple-trial/비교불가 경고를 표시한다. 미실행 arm은 빈 셀과
`비교 불가·판정 금지`로 보이며 가짜 0수익 행을 만들지 않는다.

### RD-8.19 최신 차트 표시 경계 (2026-08-09)

`/api/stock/chart`는 기존처럼 판단·감사용 exact `bar_set_id`만 반환한다. 분석 화면은 별도
`/api/stock/chart/latest`에서 같은 market/symbol/interval의 atomic latest pointer를 읽고, 응답에
`decision_bar_set_id`와 `DISPLAY_LATEST`를 함께 남겨 최신 표시봉이 과거 판단 근거로 역주입되지 않게 한다.
장중에는 worker의 정규장 1분 WS를 일봉 부분봉으로 합성해 일/주/월에도 붙이되 이미 durable 완료된 일봉은
부분 WS OHLCV로 덮지 않는다. Lightweight Charts crosshair tooltip은 거래소 현지 timezone의 봉 날짜·시간,
시가·고가·저가·종가·거래량을 표시한다.

### RD-8.20 AUTO OFF 종목 리서치 표면 (2026-08-12)

데스크 종목 선택은 자동매매 상태와 무관하게 exact KR/US `ANALYZE_SYMBOL` job을 제출한다. 완료 job의
`analysis_id`가 surface의 최신 `CompanyAnalysis`와 일치한 뒤 `/api/stock/research`를 자동 호출하므로,
과거 revision을 새 분석으로 오인하지 않는다. API는 보유·후보·Shadow를 요구하지 않고 durable
CompanyAnalysis를 직접 읽으며, 결과 fact sheet는 감사 캐시에만 보존하고 브라우저에는 고정 브리핑만
보낸다. 화면에는 deterministic WATCH_ONLY sleeve와 LLM 6축 연구점수를 함께 표시하되 둘 다
`RESEARCH_ONLY`이며 매매점수나 주문 권한으로 표기하지 않는다. 분석 worker/로컬 LLM 실패는 성공처럼
대체하지 않고 job 사유 또는 `RESEARCH_ADVISOR_UNAVAILABLE`로 드러낸다.

### RD-8.21 보유 액션 조언 표면 (2026-08-12)

`내 평단 대응` 폼은 평단·수량에 더해 시장 통화(KR=KRW, US=USD)의 총 운용시드와 추가투자 가능
현금을 필수로 받는다. `저장하고 AI 액션 분석`은 네 값을 먼저 원자 저장하고 최신 수동 review를 다시
읽은 뒤 `/api/position/manual/advice`를 호출한다. API는 자본 맥락·full CompanyAnalysis·현재가가 없으면
각각 409 사유로 멈추며 과거 조언을 새 판단처럼 표시하지 않는다.
총 운용시드는 현재 보유 평가액과 현금을 합친 값이므로 `현재가×수량+가용현금` 이상이어야 한다. 화면과
API가 같은 불변식을 검사해 부족하면 저장·LLM 호출 전에 필요한 최소 총액을 보여준다.

결과 카드는 LLM의 상·중립·하·혼조 방향, 주행동 근거, 선택된 자본제약 case의 가격·수량·거래금액·
새 평단·비중·남은 현금, 조건부 대응과 무효화 조건을 표시한다. 국장/미장 market을 하드코딩하지 않고
실제 분석 market을 저장하며 금액은 KRW/USD로 분기한다. 기계 판정 카드는 레벨 상태로만 라벨하고 LLM
액션처럼 보이지 않게 분리한다. 화면·API 모두 `ADVISORY_ONLY`이며 자동 주문 버튼이나 배선은 없다.

### RD-8.22 분석 완료 폐회로·공통 패킷 표면 (2026-08-13)

기업 브리핑과 포지션 AI 조언은 브라우저가 보유한 요청의 exact `analysis_id`를 API에 제출한다. 분석 job이
`PENDING/RUNNING`이면 API는 retryable 425, 성공 직후 durable 파일 전파 중이면 retryable 상태를 반환하며,
화면은 `awaiting_analysis`를 표시하고 같은 요청을 자동 재시도한다. job의 market/symbol 또는 완료
analysis identity가 다르면 과거 분석으로 진행하지 않는다.

두 API는 exact 분석에서 같은 `company_decision_packet.v1`을 조립·영속한다. 회사 리서치 카드는 LLM의
질적 프로필과 단타/스윙/중장기·가치 결정점수를 분리해 표시하고, 각 기간의 coverage·gate·cap을 함께
보인다. 포지션 조언은 공통 패킷의 bounded view와 입력한 평단·수량·총자본·가용현금·결정적 액션 case를
사용한다. LLM 호출 중에는 단계와 경과시간이 보이고, 예산 초과·분석 실패는 이전 하드코딩 조언으로
대체하지 않는다. 프롬프트 예산은 사실 시트 bytes가 아니라 메시지·출력 schema·응답 reserve를 합친
토큰으로 판정한다. 일반 호출은 실측 20,480 fast path를 쓰고, lossless-packed 기업 리서치만 22,528까지
확장한다. 그 상한도 넘으면 원장 데이터가 아니라 선택적 LLM projection만 receipt와 함께 줄인 뒤 다시
사전검사하며, 보호된 핵심 근거까지 맞지 않으면 호출 전에 실패시킨다.

### RD-8.23 Atlas 위젯 상태·탭 계약 (2026-08-27)

Desk의 브리핑 렌즈·브리핑 세션·KR/US 스캔·자동매매·분석 탭은 공통 `tabAttrs/tabPanel` 계약을
사용한다. 선택된 탭 하나만 `tabindex=0`이며 ArrowLeft/Right·Home/End가 포커스와 클릭을 함께 옮기고,
`aria-selected`, `aria-controls`, panel `aria-labelledby`가 같은 상태를 가리킨다. 시각은 Atlas 정보면의
hairline과 하단 인디케이터를 사용하며, 모바일 탭·레일 버튼의 최소 높이는 44px다.

소스 헬스 위젯은 서버가 생산한 `source_count/ok_count/blank_count/problem_count`를 전체·정상·결손·
이상 고정 셸로 표시한다. 정상 비율 progressbar는 수치 관계만 시각화하고 상태를 재판정하지 않는다.
경고·시나리오·레이더·조언의 장식성 왼쪽 색선은 전면 경계와 명시적 상태 텍스트로 교체했다. 데이터
생산자, 주문 권한, 색의 가격 방향 문법은 변경하지 않았다.

### RD-8.24 인물 원문 신원·로컬 LLM 단일 슬롯 (2026-08-27)

인물·기관 레이더 원문 페이지에 본문 링크가 여러 개 있으면 링크 순서를 신뢰하지 않는다. post의
제목·발췌가 선언한 문서 종류(FOMC minutes/press conference/implementation note)와 영문 날짜를
`fomcminutes|fomcpresconf|monetary` URL 신원에 대조해 유일한 same-host HTTPS 후보만 한 단계 따라간다.
복수 후보가 끝내 모호하면 안내 페이지를 본문처럼 요약하지 않고 `AMBIGUOUS_IDENTITY`로 기각하며
후보 수와 해소 결과를 원문 캐시에 남긴다. `public_figure_doc.v2` 이전 캐시는 이 규칙으로 다시 판정한다.

분석 워커 안의 interpretation, filing digest, public-figure digest, external judgment, broker-report
처리는 process-local Ollama 슬롯 하나를 공유한다. 데몬은 순서를 기다리되 메인 폴링 루프의 리포트
처리는 슬롯이 사용 중이면 다음 틱으로 미뤄 quote poll을 막지 않는다. 워커 단일-writer 락 때문에
동일 작업공간에서 이 process-local 슬롯을 우회하는 두 번째 정상 워커는 함께 뜰 수 없다. 이 직렬화는
표시·연구 산출만 다루며 주문 경로를 추가하지 않는다. 최종 unit 15,958건 전체와 producer 전수 라우팅
AST 가드, 경쟁·예외 회귀를 통과했다.

### RD-8.25 DK-13 NXT 종가·실적 비교 폐쇄 (2026-08-27)

KR CLOSED 시세는 저녁 영수증 승계뿐 아니라 00~08시에도 요청 거래일의 KRX raw daily 정규장 종가와
NX date-specific 일분봉 마지막 체결을 같은 날짜로 대조해 `NXT_CLOSE`를 복구한다. 거래일·체결 검증이
안 되면 통합보드 현재가를 종가로 가장하지 않고 결손으로 남긴다. 066570 read-only probe는 정규장
189,300원, NXT 199,100원, 정규장 대비 +5.18%로 관통했다.

US 실적은 캘린더의 year/quarter와 Finnhub earnings 과거 actual을 exact 결합해 전년 동기 EPS,
증감값·증감률·비교 상태를 surface에 투영한다. BRZE read-only probe는 FY2027 Q2 예상 −0.03과 전년
동기 actual 0.15를 분리했다. 화면은 비교 근거가 있을 때만 방향을 말하며, 예상 EPS 부호나 0 폴백으로
좋고 나쁨을 합성하지 않는다. 실적 2열·거시 지표 패널은 모바일 문서 순서를 유지하고 CSS로만
데스크톱 병렬 배치한다.

### RD-8.26 권한 게이트형 예측시장 거시 확률 (2026-08-27)

Polymarket 확률은 `macro_predictions` 독립 소스가 공식 거시 일정의 향후 45일 event_id와 로컬
`polymarket_macro_markets.v2` 레지스트리를 exact 결합해 수집한다. 기본값은 OFF이며,
`POLYMARKET_MACRO_ENABLED=true`와 정확한 Polymarket·ICE 서면 권한 확인값이 모두 있어야만 네트워크
경로가 열린다. 레지스트리는 macro event id·condition id·공식 CTF/NegRisk exchange·outcome token id·
slug·question·outcome을 모두 고정하며 중복·과대 필드를 거부한다. Gamma/CLOB을 호출하지 않고 Polygon
PoS의 공식 `ctf-exchange-v2` `OrdersMatched` 로그를 `finalized` 블록까지만 증분 수집한다. 대상 로그는
블록 hash와 거래 hash를 다시 조회하고 `matchOrders` calldata의 condition id까지 레지스트리와 일치해야
채택한다. RPC는 단일 HTTPS host allowlist·redirect 금지·30초 이하 timeout·20MB streaming hard cap·
블록 범위/로그 수 상한을 적용한다.

2026-04-28 V2 계약 전환 이후 구 공개 subgraph는 공식 Goldsky 문서가 불완전·부정확하다고 경고한다.
권장 V2 dataset도 체결과 outcome token은 제공하지만 사람용 question·slug 결합은 제공하지 않으므로,
구 subgraph나 제3자 metadata mirror를 운영 레지스트리 정본으로 자동 채택하지 않는다.

현재 배포 레지스트리는 의도적으로 빈 목록이다. 한국 서버에서 CPI·NFP·FOMC 현행 이벤트 페이지가 모두
HTTP 451이므로 검색 인덱스의 사람용 질문을 익명 온체인 토큰과 추측 결합하지 않았다. persistence-off
read-only probe에서는 Polygon finalized block 92,751,619의 최근 체결 251건 중 exact condition/token
1건이 확률 0.58, 오류 0으로 관통했다. 운영 등록에는 서버 IP 차단 해제 또는 공급자가 확인한 exact
market identity 명세가 추가로 필요하다.

채택된 값은 MacroReleaseStore의 additive `PREDICTION_MARKET` PIT 스냅샷과 surface의
`prediction_markets` 배열로만 흐른다. 데스크는 다음 발표의 설문/모델 수치와 결과조건별 내재확률을
서로 다른 섹션에 표시하고 `CONTEXT_ONLY`를 각인한다. 표시는 현재 호가가 아니라
`LAST_CONFIRMED_ONCHAIN_FILL`임을 명시한다. probability-only 데이터는 차트 forecast나
actual, 신호·주문 evidence로 승격되지 않는다. Kalshi는 공식 Data Terms의 사전 서면동의 조건 때문에
이 구현과 레지스트리에서 제외했다.

### RD-8.27 US 횡단면 스크린 소비 계약 완결 (2026-08-27)

US 스크린 생산자가 이미 저장하던 `realized_axis_exposure`·`family_row_counts`와 행별
`total_equity_asof`·`shares_asof`를 `/api/us/screen` reader가 그대로 투영한다. 데스크 헤드라인은
설계상 유효 노출을 실제 노출로 오인하지 않고 **실현 노출**을 정본으로 표시하며, 설계상 유효 노출과
family별 등재 표본 수는 보조 사실로 분리한다. 행은 `SECTOR_WITH_MARKET_FALLBACK`을
`섹터+전시장`으로 명시하고 자본·주식수 기준일을 함께 보여준다. 화면은 점수·모집단·기준일을 새로
계산하지 않는다.

## 5. 잔여 — 제품 단계 귀속

현재 열린 계약은 [plan.md](plan.md)와 제품 순서를 정한 [PHASES.md](../../PHASES.md)가 기준이다.

- Phase 1에는 shadow 운영에 필요한 최소 health/감사 표면만 유지한다.
- 증권사 패널 수준 대시보드는 Phase 2, Telegram 이동 알림은 Phase 3에서 완성한다.
- Discord 종목 분석·브리핑·포지션·스캔 알림은 외부 사용자용 Phase 5 전까지 확장하지 않는다.

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 부트·커맨드 | [surface/discord/main.py](../../surface/discord/main.py) · [bot/commands/scan.py](../../surface/discord/bot/commands/scan.py) · [bot/commands/ops.py](../../surface/discord/bot/commands/ops.py) | 무키 부트 + `/scan`·`/watchlist`·`/journal`·`/health`·`/pnl`·`/engines`·`/brief`·`/watch_add`·`/watch_remove` |
| 브리핑 계약 | [surface/discord/contracts/candidate_brief.py](../../surface/discord/contracts/candidate_brief.py) · [surface/discord/brief_writer.py](../../surface/discord/brief_writer.py) | candidate_brief.v1(7섹션 결정론 + 옵션 LLM) |
| 포매터 | [surface/discord/formatters/](../../surface/discord/formatters/) | CandidateFile/CandidateBrief/thesis/health/pnl/engines → embed dict |
| LLM advisor | [surface/discord/llm/ollama_advisor.py](../../surface/discord/llm/ollama_advisor.py) | fail-soft 설명 생성(주문권 0) |
| telegram 전송 | [surface/telegram/notifier.py](../../surface/telegram/notifier.py) | TelegramNotifier(전송) · BackgroundNotifier(논블로킹 fan-out) |
| 요청 마커 프로토콜 | [trade/infra/surface_requests.py](../../trade/infra/surface_requests.py) | write_request/consume_requests(표면→코어 유일 채널) |
| 알림 sink(코어측) | [trade/infra/notify.py](../../trade/infra/notify.py) | make_alert_sink(채널중립·durable-before-notify) |
| 무키 가드 | [trade/shared/utils/env_loader.py](../../trade/shared/utils/env_loader.py) (SurfaceEnvGuard·reject_legacy_shared_dirs) | 부트 fail-loud |
| 경계 테스트 | [tests/unit/test_process_boundary.py](../../tests/unit/test_process_boundary.py) | AST 정적 경계 증명 2종 + vacuous 가드 |
| dashboard(별도 표면) | [dashboard/surface_reader.py](../../dashboard/surface_reader.py) | surface_snapshot.v1 직독(offline/broken/live) |
| 독립 종목 리서치 API/UI | [dashboard/app.py](../../dashboard/app.py) · [dashboard/templates/desk.html](../../dashboard/templates/desk.html) | exact 분석 완료 후 자동 브리핑, Shadow·보유 비의존, RESEARCH_ONLY |
| 수동 보유 액션 API/UI | [dashboard/app.py](../../dashboard/app.py) · [dashboard/templates/desk.html](../../dashboard/templates/desk.html) | 자본·분석·현재가 필수, KR/US 동적 LLM 액션과 결정적 case 표시, ADVISORY_ONLY |
| 공통 판단 패킷·기간별 점수 | [company_decision_packet.py](../../trade/application/company_decision_packet.py) · [horizon_scoring.py](../../trade/application/horizon_scoring.py) | 두 LLM의 동일 사실 기반과 단타/스윙/중장기 독립 score receipt |
