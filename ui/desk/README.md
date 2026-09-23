# ui/desk — DDOL-X 데스크 화면 (Svelte 5 + TypeScript + Vite)

명세 정본 = `plan/UI.md`(페이지 7 · 서브탭 31 · 팝업 14). 데이터 계약 = §14 조회 모델 v1(Rust `stock-surface` 가 생산, 이 앱은 그리기만).
현재 단계 = 0: 전역 셸(스플래시 · 상단 바 · 주의 띠 · 레일 · 오버레이 · 명령 팔레트)은 §14 데이터로 그리고,
31개 서브탭은 자리표시(서브탭 질문 · §5 영역 배치 · §13 연결 단계)만 있다.

## 실행

빌드·테스트는 맥 전용 작업 트리에서 한다(Windows 에서는 편집만).

```bash
npx --yes pnpm@11.20.0 install --frozen-lockfile
npx --yes pnpm@11.20.0 run check    # svelte-check (경고도 실패로 침)
npx --yes pnpm@11.20.0 run test     # vitest — §14 가드 · WS 재조회 계획 · 주소 규칙 · RewampUI 이식 계산 · 입자 스프링 · 주의 목록
npx --yes pnpm@11.20.0 run build    # dist/ (stock-surface 가 / 와 /assets/* 로 서빙)
npx --yes pnpm@11.20.0 run dev      # 127.0.0.1:5173, /api·/ws → 127.0.0.1:9120 프록시
npx --yes pnpm@11.20.0 run preview  # 127.0.0.1:4173, 같은 프록시
```

- 클라이언트 주소(`/brief`, `/auto/kr` …)는 History API 로 움직인다. 서버는 `/api/*`·`/ws/*`·`/assets/*` 밖의 GET 에
  `index.html` 을 돌려줘야 새로고침·공유 주소가 열린다(vite preview 는 기본 동작).
- 서체는 로컬 파일만: Pretendard 가변 동적 서브셋(`pretendard`), JetBrains Mono 400·500·600·800(`@fontsource/jetbrains-mono`).

## FIXTURE 모드 (개발 빌드 전용)

`vite dev` 에서 주소에 `?fixtures=1`(= `a`) 또는 `?fixtures=b` 가 있을 때만 예제 조회 모델을 쓰고 상단 바에 FIXTURE 배지를 띄운다.
예제는 손으로 쓰지 않는다 — `src/lib/fixtures/index.ts` 가 Rust 생산자 골든(`rust/stock-host/tests/fixtures/legacy/golden/*.json`,
now_a · now_b)을 §14 봉투에 싸서 쓴다(`source.kind = "FIXTURE"`). 운영 빌드는 이 쿼리를 무시하고 예제 코드도 번들에 없다.
서버에 닿지 못하면 오류 상태를 그리며 예제로 대체하지 않는다. vitest 도 같은 골든으로 가드와 주의 판정을 돌린다.

## 데이터 계층 (`src/lib/data/`)

- 모든 fetch·JSON 해석·계약 검증은 Web Worker(`worker.ts`)에서. 메인 스레드는 검증된 봉투만 받는다(`client.svelte.ts`).
- 조건부 GET: 받은 `ETag` 헤더(`W/"<snapshot_id>"`)를 그대로 `If-None-Match` 로 되돌려 보내 304 면 캐시 유지.
  ETag 헤더가 없던 응답은 조건부로 묻지 않는다.
- 가드(`contracts.ts`): 시각은 RFC3339 UTC 또는 null, 일봉 종가는 `trade_date`(YYYY-MM-DD), 지수 스트립은 §14 항목 12 가 모두 있어야 하고
  사전은 `columns` + `rows[[…]]` 를 열 이름으로 읽는다. 어긋나면 "계약 불일치" 오류 상태.
- `/ws/v1`: `hello` 뒤 전 주제 재검증, `invalidate` 는 그 주제만(topic `safety`·`index_strip`·`symbols` = 사전), `seq` 건너뜀 = 전 주제 재조회.
- 주기 조회: health 15초마다(조건부 GET). 스트림이 5초 넘게 붙어 있지 않으면 주의 띠 "변경 스트림 끊김 — 값이 멈춰 있을 수 있음"
  한 건과 함께 safety·index_strip 도 다시 붙을 때까지 15초마다. 신선도 표시는 연결 중·끊김을 "최신"으로 치지 않는다.
- 네트워크 오류·5xx·408·429 = 지수 백오프(1s→30s) 자동 재시도. 404·그 밖의 4xx·계약 불일치 = 재시도 안 함(화면에 [다시 시도]).
  재시도 중에도 직전 실패 문구를 유지한다(`TopicState.loading.lastError`).
- 종목 사전(`ui.symbol_dictionary.v1`)은 부팅 4초 뒤 또는 팔레트를 처음 열 때 받아 Worker 에만 캐시한다.
- 값을 모르면 `null` + `blank_reason` 그대로 — 화면은 §4.6 상태(골격 · 비어 있음 · STALE · 오류 · 계약 공백 · 미지원)로 그린다.

## 성능 게이트 훅 (§14)

- `document.documentElement.dataset.deskReady = "1"` — 셸이 실데이터(FIXTURE 모드면 예제)로
  `ui.safety.v1`·`ui.index_strip.v1` 을 그리고 스플래시가 걷힌 뒤 한 번. 서버에 닿지 못하면 설정하지 않는다.
- `data-desk-boot` = `loading` | `ready` | `error`(진단용), `data-splash` = `on` | `off`.
- 페이지 루트 = `data-page="brief|auto|discover|analysis|account|system|atlas"` · `data-subtab="<서브탭 id>"`.
- 숫자키 `1`–`7` = 레일 순서 페이지(그 페이지에서 마지막으로 본 서브탭).

## 키보드

`1`–`7` 페이지 · `[` `]` 서브탭 이전/다음 · `/` 또는 `Ctrl K` 검색 캡슐 펼침 · `Esc` 가장 위 오버레이 닫기.
어떤 단축키도 쓰기 명령을 실행하지 않는다(쓰기 경로 0).

## 셸 연출 (RewampUI 이식 — 원본 보관 aibrain `domains/create/web/material/rewamp-ui/`)

| 위치 | 파일 | 동작 |
|---|---|---|
| 스플래시 부제 | `shell/Splash.svelte` · `shell/rewamp.ts` | "STOCK TRADING DESK" 1회 해독(600–1,500ms, 글자당 50ms, 대문자·숫자만). 같은 날 재실행·모션 줄이기·건너뛰기 = 완성 문구 |
| 검색 캡슐 | `shell/SearchPanel.svelte` · `shell/CommandPalette.svelte` | 캡슐이 제자리에서 640px(폰 전폭) 패널로 펼침(clip-path 240ms), 돋보기 → 입력 커서 모핑 |
| 지수 테이프 | `shell/IndexTape.svelte` | Web Animations 정속 흐름(JS 0), 휠·드래그 최대 6배 감아 보기, 스프링 400·50 복귀 |
| 위젯 골격 | `widgets/state/Skeleton.svelte` 와 각 위젯 | 최종 배치와 같은 치수의 골격, 한 번 쓸기, 400ms 안 도착이면 보이지 않음 |

## §14 값이 화면에 닿는 곳

| 값 | 화면 |
|---|---|
| `ui.safety.v1.market_session` | T4 세션 칩(국장·미장 phase 원문의 짧은 이름표). STALE·null = "세션 미상" + 사유 툴팁, 시간표 추정 없음 |
| `ui.index_strip.v1` 테이프 7항목 | T3 테이프(`TAPE_KEYS` 순서). 일봉 종가 = 상태 칩에 거래일, 야간선물·perp 는 `change_basis` 없으면 "등락 —" + 사유 |
| `ui.health.v1` | 15초마다 조회. 조회 실패 · `importer.alive=false`("데이터 임포터 정지") · 임포터 모름 = 주의 한 건 + [다시 시도]. 스플래시 표면 스냅샷 줄에도 표시 |
| `surface_snapshot.status` | `LIVE` 만 정상, 나머지(FALLBACK·DEGRADED·STALE·OFFLINE·BROKEN) = 주의 한 건(사유 포함). 레일 신선도도 같은 기준 |
| null 인 `kill.active`·`entry.paused`·`mode`·`env`·`order_capability`·`pending_control_requests` · 최상위 `blank_reason` | 주의 "〈값〉 미상 — 사유"(경로 불일치 때 "정상"으로 보이지 않게) |
| `runner.pid`·`last_check_at` · 경보 `as_of` | 운용 상태 드로어 · 주의 목록 드로어 · 주의 띠(경보 시각). 경보 [확인] 은 발생 단위(code@as_of) |
| 사전 `name_en`·`name_ko` | 종목분석 머리의 다른 이름(한글명, 없으면 이름과 다른 영문명). 사전을 못 받으면 "사전 조회 실패 — …" |

## 알려진 공백 (§14 에 없는 것)

- 스플래시 "계좌 동기화" 점검 줄: 셸 조회 모델에 필드가 없어 "계약 공백".
- `ui.health.v1` 의 `build`·`assets`·`read_models`·`sources[]`·`ws` 는 하위 필드 이름이 정해지지 않아 키만 확인하고 그리지 않는다.
- `market_session.status` 어휘는 닫혀 있지 않다(`STALE` 만 이름이 있음 — 그 밖은 원문 표시).
- 경보의 발생 식별은 `as_of`(export 시각)뿐이라, export 가 새로 나올 때마다 같은 경보도 새 발생으로 다시 점멸한다(생산자에 발생 id 가 없음).
