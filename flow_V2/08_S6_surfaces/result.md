# S6 결과 — 운영표면 분리 (D4 완결)

> A(export 생산자·러너 스레드) = 4d2698b 기커밋. 이 결과 = B1(dashboard 재소싱)+B2(discord·telegram 분리) 완결.
> 검수 = code-reviewer 1기(find→lead ground-truth 대조) + lead AST probe. `self-reviewed, no cross-model`
> (표면·비 order-path — Grok 예약 조건 미해당. order-path 인접분은 lead AST 증명으로 커버).

## 산출

1. **surface/ 트리 확정** — `out_discord/`→`surface/discord/`·`out_telegram/`→`surface/telegram/`·
   `v3_discord/` 소멸. 봇 진입점 = `surface/discord/main.py`(`python -m surface.discord.main`).
   스캔 실행기 = **코어 귀속** `trade/infra/scan_runner.py`(import 성분 100% trade/* — 코어가
   v3_discord 를 import 하던 역전 해소. runner lazy-import 2곳 재배선).
2. **표면→코어 요청 마커 경계** — `trade/infra/surface_requests.py`(write/consume 단일 계약·
   best-effort-once·poison-drop) + `trade/infra/surface_intake.py`(수동 워치 등록/제거 집행) +
   러너 drain 스레드. discord `/watch_add`·`/watch_remove`·`/scan refresh` = 마커 write 만.
3. **keyless 강제 배선** — `SurfaceEnvGuard`(KIS_* 전 네임스페이스 거부)를 `surface/discord/main.py`
   부트에 실배선(prior 세션이 가드 신설 후 미배선이던 dangling 해소). security.md §Boot Guard·
   discord.env.example 헤더 현행화(구 Phase 1-B "읽기전용 앱키 허용" 폐기).
4. **알림 sink 분리** — `trade/infra/notify.py`(채널중립 코어·durable-before-notify) +
   `surface/telegram/notifier.py`(전송). order/observe 루프 diff = import 재배선 + docstring 1줄
   (lead AST probe: 로직 dump 동일·이설 3종[make_alert_sink/TelegramNotifier/BackgroundNotifier]
   AST-identical).
5. **dashboard 재소싱** — `dashboard/surface_reader.py`(export JSON 직독·offline/broken/live 3분기
   honest-blank)·scan_reader/state_reader 삭제.
6. **경계 테스트 승격** — `test_process_boundary.py`: ①trade 코어 ↛ surface.discord ②surface.discord ↛
   order-path(execute·risk·**infra.runtime·runner·scan_runner** — 검수 F5로 prefix 확대) ③vacuous 가드.

## 검수 적발 → 근본수정 (6/6 채택)

| # | 결함 | 수정 |
|---|---|---|
| F1 S2 | 워치리스트 lost-update 레이스(스캔 스레드↔intake 스레드 무락 RMW) | `CURATION_WRITE_LOCK` 신설(watchlist.py)·양 writer 사이클 직렬화 + 블록킹 회귀 테스트 |
| F2 S2 | save 실패 시 drain 된 요청 영구 유실 + 테스트 docstring 거짓("without draining") | save 실패 → drained payload **재큐잉**(다음 tick 재시도·멱등) + 테스트 정직화·roundtrip 단언 |
| F3 S3 | never-raise 계약 미달(RecursionError/TypeError 급 손상 → 스레드 사망·poison-loop) | `read_json_state`(fail-safe SSOT) 교체 + watchlist.load catch 전군 확대 + poison 마커 테스트 |
| F4 S3 | DATA_STATE_DIR 상대경로 — 표면/러너 CWD 다르면 마커 조용한 no-op | 부팅 시 resolve 절대경로 log + env.example 등재(절대경로 pin 안내) |
| F5 S3 | 경계 가드가 execute/risk 2 prefix 만 — runtime/runner/scan_runner 우회 여지(§3-J) | prefix 5종으로 확대 |
| F6 NIT | 사멸 프로세스명 노출(embed footer "v3_discord") | "STOCKBOT V3" + 페어 테스트·logging 예시 갱신 |

## 검증 (커밋 전 실행·인용)

- `.venv/bin/pytest tests/` → **9872 수집·0 failed·2 skipped(선재 pyarrow)·exit 0**
- `.venv/bin/ruff check trade/ surface/ v3_trader/ dashboard/ tests/ scripts/` → All checks passed!
- import smoke: surface.discord.main·trade.infra.scan_runner·ops/scan/intake/requests OK
- 구경로 실행 참조 0(`v3_discord|out_discord|out_telegram` — 잔존 = 역사 주석·provenance 리터럴만)

## 잔여 → 귀속 (공지-only 금지)

1. **scan_runner CLI env 귀속** — 수동 스캔 CLI 가 여전히 discord.env(DiscordEnvGuard·읽기전용 앱키)
   의존. keyless discord.env 로 정리하면 CLI 는 fail-loud(대체 경로 = `/scan refresh` 마커→러너
   in-process). 닫힘 = **S7 청산**에서 CLI env 를 trade.env 계열로 재귀속 or CLI 폐기 판정.
2. **cross-process 큐레이션 레이스** — CURATION_WRITE_LOCK 은 in-process. 러너 가동 중 별도 프로세스
   수동 scan_runner CLI 실행 시 레이스 잔존(운영 절차상 비권장 조합). 닫힘 = **S7**(CLI 거취 판정에
   흡수 — CLI 폐기 시 자동 소멸).
3. **실 discord.env KIS 키 잔존 가능** — SurfaceEnvGuard 로 봇 재기동 시 fail-loud → owner env 정리
   1회 필요(비밀값이라 세션이 확인 불가). 닫힘 = **봇 재기동 절차**(restart_bot 이 즉시 표면화).
4. **provenance 리터럴 `v3_discord.scanner`**(candidate_writer._GENERATOR) — 데이터 연속성상 유지.
   닫힘 = **S7** 리네임 여부 별도 판정(측정 파티션 join 영향 검토 동반).
5. **launchd scan plist 3종** — 모듈 경로는 현행화했으나 dormant(provider-gated) 상태 그대로.
   닫힘 = 기존 게이트(러너 in-process 스캔이 대체 — plist 활성화 여부는 S7 운영 정리에서 판정).
