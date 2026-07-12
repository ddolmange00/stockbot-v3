# surface 계층 — 운영표면 사전 (discord·telegram, 무키·표시 전용)

> **이 파일 = "운영표면의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> surface 는 트레이드 코어(`trade/`)가 아니라 프로젝트 최상위 별도 트리(`surface/`)다 — **①커맨드 표시(discord)
> ②알림 전송(telegram)** 만 담당하고, 스캔·주문·큐레이션 실행 능력은 **구조적으로 0**이다(SurfaceEnvGuard 무키
> 강제 + 경계 AST 테스트). 코어에서 나온 산출물(candidate.v1·dashboard.json·thesis store·shadow trade_events)을
> **읽기만** 하고, 사용자 조작(재스캔·워치 등록/제거)은 **요청 마커 파일**로만 코어(트레이드 러너)에 되돌린다.
> 코드에 흩어진 docstring을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../08_S6_surfaces/result.md · 도메인 red line = [../../.claude/rules/security.md](../../.claude/rules/security.md) §Discord 표면 Boot Guard · [../../.claude/rules/architecture.md](../../.claude/rules/architecture.md) §프로세스 토폴로지.

**규모(실측 2026-07-12): `surface/` 하위 Python 파일 총 18개** — discord 15(실 모듈 9·`__init__` 마커 6) ·
telegram 2(실 모듈 1·마커 1). `dashboard/`(웹 표시, 별도 top-level)는 §4에서 간단히 언급만 — 여기 카운트에는
불포함.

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
| **notifier — BackgroundNotifier** | 논블로킹 fan-out(daemon thread + bounded queue) — `send()`는 큐 put만 하고 즉시 반환, order_tick 안에서 호출되는 CRITICAL 알림(예: DATA_STALE)이 보호 SELL 전에 텔레그램 POST로 블로킹되는 것을 원천 차단 · durable `alerts.jsonl` 기록이 항상 notify **이전**(make_alert_sink 순서)이라 큐 드롭·전송실패는 phone push만 잃고 기록은 보존 | P1-1 Codex CRITICAL 지적 대응 | [notifier.py:120](../../surface/telegram/notifier.py) |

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

## 5. 잔여 (실 env KIS 키 정리 · 평일 게이트 귀속 — 08_S6_surfaces/result.md §잔여 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **실 `discord.env` KIS 키 잔존 가능성** — 재설계 전 discord.env가 구 Phase 1-B 읽기전용 앱키를 담고 있었을 수 있음(비밀값이라 세션이 직접 확인 불가) | 봇 재기동 시 `SurfaceEnvGuard`가 즉시 fail-loud로 표면화 → owner 1회 정리 | 봇 재기동 절차(평일) |
| 2 | **provenance 리터럴 `v3_discord.scanner`** — candidate_writer 생성자 문자열이 소멸한 구 네임스페이스를 그대로 유지(데이터 연속성상 의도적 보존) | 리네임 여부는 측정 파티션 join 영향 검토 동반 별도 판정 | S7 후속(별도 owner 판정 대기) |
| 3 | **cross-process 큐레이션 레이스** — `CURATION_WRITE_LOCK`은 in-process 락이라, 러너 가동 중 별도 프로세스로 수동 `scan_runner` CLI를 실행하는 비권장 조합에서는 레이스가 잔존 | CLI 거취(폐기 여부) 판정에 흡수 — CLI 폐기 시 조합 자체가 소멸 | S7 CLI 거취 판정 |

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
