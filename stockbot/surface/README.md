# stockbot/surface — 데스크 수집기·owner 요청·알림 sink (무키)

데스크 화면은 Rust `stock-surface`(127.0.0.1:9120, `ui/desk/`)가 그린다. 이 패키지는 그 화면이 읽는
원천 중 **Python 프로세스만 관측할 수 있는 것**을 모으는 data job 쪽과, 사람에게 보내는 알림 sink 만 남는다.
화면을 만들지 않고, 매매·주문 능력도 없다.

구 Python 대시보드(9101, `dashboard/` — FastAPI·`desk.html`·`/v2`)와 그 스냅샷 producer
`surface_export.py`, 표면→코어 요청 마커(`surface_requests`·`surface_intake`·`operator_commands`·
`surface_command_receipts`)는 2026-09-28 운영 퇴역 뒤 STR-25 에서 삭제됐다. 기능별 대체는 Rust 데스크다
(조회 = `/api/v1/*`, 운영 명령 = `/api/v1/commands`). 되살아나면 `tests/unit/test_process_boundary.py` 가 실패한다.

## 1. `desk_sections/` — 데스크 data job 의 수집 단계 (`scripts/ops/data_jobs/desk_sections.py`)

| 파일 | 역할 |
|---|---|
| `build.py` | 한 번의 수집 — 기한이 된 네트워크 축을 TTL·세션 규칙대로 받고 관측 행으로 게시(`run_desk_collect`) |
| `live_axes.py` | 네트워크 축(미 지수선물·국장 실시간 지수·미장 실시간 지수/섹터·야간 시장·토큰화 상품·종목 연동 perp) |
| `store.py` | `desk_sections.v2` SQLite — 동결 `section`(LEGACY_FROZEN) + `observation` 행. Rust 데스크가 읽는다 |
| `seed.py` | 생산자가 퇴역한 섹션을 마지막 legacy export 에서 한 번 옮겨 심기(`desk_sections_seed.py`) |
| `common.py` | 공용 도우미(봉투·시각) |

화면 섹션 투영은 Rust `stock-host` `legacy_import::desk_projection` 이 한다(Python 투영 참조는 골든
`rust/stock-host/tests/fixtures/desk_projection/expected.json` 으로 동결).

## 2. 패키지 루트

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `owner_requests.py` | `record_owner_requests()`·`load_owner_requests()`·`project_owner_requests()` — 사람만 할 수 있는 일의 원장 | `scripts/ops/data_jobs/owner_requests.py`(5분) · Rust `/api/v1/safety` |

## 3. `telegram/`

`notifier.py` — `TelegramNotifier`·`BackgroundNotifier`·`DeliveryOutcome`. 별도 프로세스가 아니라 owner 요청
작업이 주입받는 알림 sink 다(durable-before-notify, 토큰은 로그·예외에 남지 않는다).

## 4. 계약·불변식

- **무키**: 수집 작업은 거래 이름(계좌 KIS·TOSS·거래 플래그)을 뺀 producer 설정만 받는다(`_common.producer_settings`).
- **무주문 능력**: `desk_sections`·`owner_requests`·`telegram` 은 주문 경로(`stockbot.execution`·`stockbot.risk`·
  `stockbot.app.runtime`(세션 시계 `idle_policy` 제외)·삭제된 러너/스캔)와 스캔·시나리오·포지션·포트폴리오
  그래프를 직접·전이적으로 import 하지 않는다(`test_process_boundary.py`).
- **offline-honest**: 원천이 없거나 낡으면 사유를 남긴다(빈칸·0 강등 금지).

## 5. 테스트

`tests/unit/` — 경계 `test_process_boundary.py`·`test_legacy_retirement.py`·`test_env_loader.py` · 수집기 `test_desk_sections.py` · owner 요청 `test_owner_requests.py` · telegram `test_telegram_alerts.py`.

관련 문서: `../../ARCHITECTURE.md` §2·§3 · `../../plan/UI.md` §14~.
