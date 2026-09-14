# surface — 운영 표면 (discord · telegram)

봇이 만든 산출물을 사람에게 보여주고, 사람의 요청을 **파일 마커**로 코어에 넘긴다. 주문 능력은 구조적으로 0이다.

```
discord (별도 프로세스, 무키)
  읽기: candidate 파일 · thesis 스토어 · shadow 성과 집계
  쓰기: 요청 마커(scan_requests / watchlist_requests)만
telegram (별도 프로세스 아님 — 코어가 주입받는 in-process 알림 sink)
  코어 루프 → notify.make_alert_sink → TelegramNotifier
```

## 모듈

| 파일 | 역할 | 주요 진입점 | 소비자 |
|---|---|---|---|
| `discord/main.py` | keyless discord 봇 진입점 + 부팅 가드 | `main` | CLI (`python -m surface.discord.main --env-file env/discord.env`) |
| `discord/bot/commands/scan.py` | `/scan` — 최신 candidate 파일 읽기 + refresh 요청 마커 | `ScanCommands`, `setup` | discord/main |
| `discord/bot/commands/ops.py` | `/watchlist` `/journal` `/health` `/pnl` `/brief` + `/watch_add` `/watch_remove` | `OpsCommands`, `setup` | discord/main |
| `discord/formatters/discord_scan_formatter.py` | CandidateFile → embed dict | `format_scan_embed` | commands/scan |
| `discord/formatters/ops_formatter.py` | 워치리스트·저널·헬스·엔진·PnL embed dict | `format_health_embed`, `format_pnl_embed` 등 | commands/ops |
| `discord/formatters/brief_formatter.py` | CandidateBrief → embed / 평문 | `format_brief_embed`, `format_brief_text` | commands/ops |
| `discord/contracts/candidate_brief.py` | `candidate_brief.v1` — 7절 후보 설명 계약 | `CandidateBrief`, `BriefFile` | brief_writer, brief_formatter |
| `discord/brief_writer.py` | 결정론 7절 브리핑 조립(선택적 LLM 보강) | `build_candidate_brief`, `build_brief_file` | (테스트만 — 확인 범위) |
| `discord/llm/ollama_advisor.py` | fail-soft LLM 설명문 생성기 | `OllamaAdvisor` | discord/llm 패키지 |
| `telegram/notifier.py` | 큐 intake 요약·운영자 알림 전송 | `TelegramNotifier`, `BackgroundNotifier`, `DeliveryOutcome` | runner, observe/order_loop, runtime_watchdog, heartbeat_check, 워커, run_daily_digest |

## 계약·불변식

- **discord 표면 = 완전 무키**. `SurfaceEnvGuard`가 `KIS_` 접두 env 전체(`KIS_APP_KEY`·`KIS_ACCOUNT_NO`·`KIS_QUOTE_*`·`KIS_ENV`·`KIS_BASE_URL`)와 `ENABLE_TRADING=true` 를 부팅 시 hard-block 한다.
- **표면 ↛ order-path**: `surface.discord`는 `trade.execute`·`trade.risk`(kill_switch 포함)·`trade.infra.runner`/`runtime`/`scan_runner`를 import 할 수 없다 — `tests/unit/test_process_boundary.py`가 정적 AST로 강제한다.
- **코어 ↛ discord**: 트레이드 러너는 discord 표면을 import 하지 않는다(headless 가동 보장).
- **telegram은 예외**: 별도 프로세스가 아니라 코어가 쓰는 in-process sink라 코어→telegram 방향은 허용된다. 역방향(sink → order-path 런타임 import)은 금지된다.
- **env 로딩은 명시 경로만**: `load_env(--env-file)` — `load_dotenv()` 자동 탐색 금지.
- LLM은 Advisor다. 설명문만 만들고 매수/매도 결정권이 없다.
- 표면이 코어에 요청하는 유일한 수단은 `trade.infra.surface_requests.write_request` 가 남기는 마커 파일이다.

## 상태 파일 (`trade/shared/paths.py`)

| 함수 | 방향 |
|---|---|
| `candidates_dir` | 읽기 — `/scan` |
| `watchlist_thesis_dir` | 읽기 — `/watchlist` |
| `scan_requests_dir` | 쓰기 — `/scan refresh` 마커 |
| `watchlist_requests_dir` | 쓰기 — `/watch_add`·`/watch_remove` 마커 |
| `resolve_state_dir` | state 루트 해석 |

telegram은 파일을 쓰지 않는다. 전달 증거는 코어의 `trade/infra/delivery_receipt.py`가 남긴다.

## 테스트

- `tests/unit/` 중 `surface.discord` 를 import 하는 파일 6개, `surface.telegram` 4개.
- 경계 강제: `tests/unit/test_process_boundary.py`
- 부팅 가드: `tests/unit/test_env_loader.py::TestSurfaceEnvGuard`

## 알려진 한계

- `discord/brief_writer.py`는 확인 범위에서 런타임 소비자가 없다(테스트만). `/brief`는 저장된 종목분석을 `format_analysis_brief_embed`로 바로 투영한다.
- discord 표면은 스캔을 직접 돌리지 못한다. `/scan refresh`는 마커만 남기고 실제 스캔은 트레이드 러너가 in-process로 수행한다.
