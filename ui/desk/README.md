# ui/desk — DDOL-X 데스크 화면 (Svelte 5 + TypeScript + Vite)

명세 정본 = `plan/UI.md`(페이지 7 · 서브탭 31 · 팝업 14). 데이터 계약 = §14 셸 · §15 브리핑 조회 모델 v1(Rust `stock-surface` 가 생산,
이 앱은 그리기만). 전역 셸(스플래시 · 상단 바 · 주의 띠 · 레일 · 오버레이 · 명령 팔레트)은 §14, 브리핑 4 서브탭과 P-06·P-07 은 §15 로
그린다. 나머지 27개 서브탭은 자리표시(서브탭 질문 · §5 영역 배치 · §13 연결 단계)만 있다.

## 실행

빌드·테스트는 맥 전용 작업 트리에서 한다(Windows 에서는 편집만).

```bash
npx --yes pnpm@11.20.0 install --frozen-lockfile
npx --yes pnpm@11.20.0 run check    # svelte-check (경고도 실패로 침)
npx --yes pnpm@11.20.0 run test     # vitest — §14 가드 · WS 재조회 계획 · 주소 규칙 · RewampUI 이식 계산 · 입자 스프링 · 주의 목록 · 브리핑 보드 배치·화면 계산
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
- `/ws/v1`: `hello` 뒤 전 주제 재검증, `invalidate` 는 그 주제만(topic `safety`·`index_strip`·`symbols` = 사전, §15 주제는 아래 브리핑),
  `seq` 건너뜀 = 전 주제 재조회(요구 중인 브리핑 주제 포함).
- 주기 조회: health 15초마다(조건부 GET). 스트림이 5초 넘게 붙어 있지 않으면 주의 띠 "변경 스트림 끊김 — 값이 멈춰 있을 수 있음"
  한 건과 함께 safety·index_strip(과 요구 중인 브리핑 주제)도 다시 붙을 때까지 15초마다. 신선도 표시는 연결 중·끊김을 "최신"으로 치지 않는다.
- 모든 GET 은 제한 시간 10초(`REQUEST_TIMEOUT_MS` — 본문 읽기까지). 넘으면 `TIMEOUT` 오류 + 재시도(주제는 백오프 자동, 리포트 본문·
  facts·검색은 [다시 시도]) — 화면이 멈춘 채 기다리지 않는다. 리포트 본문·facts 의 503 + `Retry-After`(파일 경합)는 그 시간만큼
  기다려 두 번까지 다시 묻는다.
- 네트워크 오류·제한 시간 초과·5xx·408·429 = 지수 백오프(1s→30s) 자동 재시도. 404·그 밖의 4xx·계약 불일치 = 재시도 안 함(화면에
  [다시 시도]). 재시도 중에도 직전 실패 문구를 유지한다(`TopicState.loading.lastError` — 칸은 "다시 받는 중"으로, 깜빡임 없음).
- Worker → 메인 주제 상태는 `TopicWire`: 봉투는 새 값(`ready`)일 때만 싣고, 받는 중·실패·304(`fresh`)는 상태만 보낸다 — 메인이
  마지막 봉투와 합친다(`mergeTopic`).
- 종목 사전(`ui.symbol_dictionary.v1`)은 부팅 4초 뒤 또는 팔레트를 처음 열 때 받아 Worker 에만 캐시한다.
- 값을 모르면 `null` + `blank_reason` 그대로 — 화면은 §4.6 상태(골격 · 비어 있음 · STALE · 오류 · 계약 공백 · 미지원)로 그린다.

## 성능 게이트 훅 (§14)

- `document.documentElement.dataset.deskReady = "1"` — 셸이 실데이터(FIXTURE 모드면 예제)로
  `ui.safety.v1`·`ui.index_strip.v1` 을 그리고 스플래시가 걷힌 뒤 한 번. 서버에 닿지 못하면 설정하지 않는다.
- `data-desk-boot` = `loading` | `ready` | `error`(진단용), `data-splash` = `on` | `off`.
- 페이지 루트 = `data-page="brief|auto|discover|analysis|account|system|atlas"` · `data-subtab="<서브탭 id>"`.
- 숫자키 `1`–`7` = 레일 순서 페이지(그 페이지에서 마지막으로 본 서브탭).

## 브리핑 (§5.1 · §15 조회 모델 배선)

- 주제(§15): `ui.briefing.v1` · `ui.sector_flow.v1` · `ui.calendar.v1` · `ui.event_radar.v1` · `ui.automation.v1`(요약) ·
  `ui.candidate_row.v1`(`view=top5`) — WS topic `briefing`·`sector_flow`·`calendar`·`event_radar`·
  `automation`·`candidates_top5`(top5·full 은 topic 이 나뉨). 브리핑 페이지가 열려 있는 동안만 Worker 에 요구한다(`demandTopics` — P-06·P-07 이
  브리핑 밖에서 열려도 자기 주제를 요구). 요구가 끝나면 invalidate 는 건너뛰고, 다시 요구되면 조건부 GET 으로 재검증.
  지난 세션 리포트(색인 `/api/v1/briefing/reports` · 본문 `…/report` · 목록 값 `…/report/facts`)는 2026-10-21 정민님 지시로 화면에서 뺐다 —
  요청하지 않고, 서버가 보내는 `session_reports` invalidate 는 받지 않는 주제로 넘긴다(`IGNORED_WS_TOPICS`).
- 가드(`data/briefing.ts`, 공통 부품 `data/guard.ts`): §15 필드 + 생산자(`rust/stock-host/src/surface_http/briefing.rs`)가 싣는 모양.
  구획 상태 `state{status, health, error_code, as_of, as_of_date, as_of_basis, blank_reason}` 는 칸 머리 한 줄로(`EXPORT_CUTOFF` =
  "export 시각 기준", 나이는 `as_of` 로 화면이 계산, 날짜뿐이면 "기준일 …"). 원천이 여럿인 칸(E 캘린더 `sources` · F 이벤트
  `sources` · J 외부 네 구획)은 "원천 LIVE n/m"(색 = 가장 나쁜 원천, 툴팁 = 원천마다 상태 원문). 구획이 없어 null 인 목록은
  null 로 두고(빈 목록으로 바꾸지 않음) 사유를 보인다. §15 가 하위 필드를 정하지 않은 값(외부·야간 행, 섹터 수급 43행, 분석 행,
  캘린더 해석·반응, 후보 등급, 사건 해석 칸, 리포트 사실 값)은 형식 미정 — 원문 키·값(JSON)으로만.
  생산자 행을 그대로 넘기는 목록은 행마다 검사해, 계약에 맞지 않는 행만 빼고 "형식 결함 행 〈n〉건 제외"와 사유 원문을 보인다
  (`guard.ts lenientList` · `RowDefects.svelte` — 행 결함이 모델 전체 거부가 되지 않게). 목록 자체가 배열이 아니면 모델 오류.
  서버가 응답 1MB 상한으로 자른 목록(`<키>_truncated` · `<키>_total_count`)은 "전체 〈n〉 중 〈m〉 — 응답 상한으로 잘림"(`listCut`).
- 머리줄: [통합 · 국장 · 미장] = 주소 `?m=kr|us`(없으면 통합, 모르는 값은 주소에서 걷음) — 한 응답에 두 시장, 화면이 행의
  `market` 으로 거르고 요청은 다시 보내지 않는다. 시장 귀속이 없는 행(인물 원문 `market: null`)은 국장·미장에서 빠지는 대신
  "시장 미상 〈n〉건 — 통합에서 보임"을 칸 머리(F)·이벤트 막대에 적는다. 세션 =
  `ui.safety.v1.market_session`(복제 안 함), 기준일·기준·as-of = `briefing.header`, 기준일보다 이전인 원천(`stale_sources`)은
  호박 칩 — 표지 칸은 늘 자리를 잡아 두어 값이 온 뒤 칩이 생겨도 아래가 밀리지 않는다.
- 오늘 보드(`pages/brief/TodayBoard.svelte` · 구획 정의 `board.ts` · `zones/*`): 편집형 고정 배치(§5.1 — 이름 붙은 12열 격자 영역).
  세션 요약 8 · 봇 4 → 시장 12(한 줄 호가판) → 섹터 강도 7 · 오늘 일정 5 → 핵심 이벤트 7 · 후보 5 → 시가 갭 예보 5(국장 탭은 그
  옆에 야간·외부 7 — 국장 종목만 다루는 구획이라 국장 탭에만). 1100px 이하 한 열(같은 순서). 박스로 가두지 않는다 — 구획마다 위
  가는 선 + 영문 표지(고정폭 · 넓은 자간) + 한글 제목(`Zone.svelte`). 세션(`ui.safety.v1.market_session`, §15 매핑 표 — 시간표로 추정
  없음)은 야간·외부를 접을지만 정한다(국장 정규·장후 = 접음 + [펼치기], 장전·NXT·야간(미장)·기본 = 펼침).
  보드가 그리는 주제 9개(`briefing` · `sector_flow` · `calendar` · `event_radar` · `automation` · `candidates_top5` · `index_strip` ·
  `safety` · `market_context`)가 모두 값이나 오류로 확정되면 골격 보드를 통째로 바꾼다 — 새로 들어온 요소는 레이아웃 이동으로 세지 않으므로(CLS 0)
  요약을 자르지 않고 전문을 보인다. 들어올 때 구획이 45ms 간격으로 떠오른다(420ms, transform·opacity 만 — 움직임 줄이기 설정이면 없음).
- 핵심 값은 1440·390 모두 말줄임(…) 없이 보인다(줄바꿈 허용 — 툴팁만으로 값을 전달하지 않는다).
- 생산자 코드는 화면 말로(`glossary.ts` — `say` · `term` · `codeTip` · `codeText`): 아는 코드 = 한국어(원 코드는 툴팁), 모르는 코드 =
  원문 그대로 + "번역 없음" 툴팁(숨기지 않음). 세션 리포트 본문 키 이름표(`REPORT_KEY_LABELS`)도 같은 사전.
- 시장 수준 lake 값(`ui.market_context.v1`, lake `features` 시장 범위, `plan/DAT.md` DAT-22)은 따로 구획 없이 A 시장판에 싣는다
  (`data/market_context.ts` 가드 + `fearGreedOf` · `lakeIndexOf` · `krBreadth` · `krPreopen` — 값·나이·장 마감 판정·대비율·
  백분위는 서버 값 그대로, 낡은 값은 흐리게 + 지연, 장이 닫혀 마지막 장의 값이면 "마감"). 게이지를 누르면 누른 마우스 옆 공포·탐욕
  팝오버(`shell/overlays/FearGreedPopover.svelte` — 국장 KOSPI: 점수 · 기준 시각 · 일별 추이 `widgets/Sparkline.svelte` +
  직전 대비 · 백분위 · 구성 7지표 — 값이 없는 지표는 "—"(사유를 화면이 짓지 않는다), 키보드로 열면 게이지 옆), VKOSPI 칸을 누르면 `shell/overlays/LakeIndexPopover.svelte`(지금 값 ·
  전일 대비율 · 일별 추이 · 백분위).
- 구획: A 시장(`zones/TempZone.svelte`, 누르면 P-08) — `ui.index_strip.v1` 을 한 줄 호가판으로: 국장 묶음 | 미장 묶음(묶음 폭 = 칸 수
  비례, 칸이 모자라면 줄 안에서만 가로로 밀고 세로로 쌓지 않는다). 현물 아래 파생 — KOSPI ← 야간선물 · perp, S&P 500 ← ES,
  NASDAQ 100 ← NQ. 국장 KOSPI·KOSDAQ 칸 아래 = 시장 폭(막대 + 상승·하락 수, 나머지 수는 툴팁)과 장전 예상 등락률(서버가 낡았다고 보기
  전만), 게이지 앞 = VKOSPI 칸(장중 실시간 또는 거래일 종가 + KIS 전일 대비율). 시장 줄 끝 = 반원 게이지(`widgets/FearGreedGauge.svelte` — 국장 = KOSPI 공포·탐욕(서버 산출 — 장중 실시간
  `kr_mkt_fear_greed_kospi`, 없거나 멈춘 뒤면 더 늦은 거래일 종가 `…_daily`, `data/market_context.ts` `fearGreedOf`) + 그 아래 한 줄
  "야간 심리"(생산자 `KR_FEAR_GREED` 야간 합성, 누르면 P-08); 미장 줄에는 게이지가 없다 — CNN 공포·탐욕(`us_mkt_fear_greed_cnn`)은 2026-10-18 에 수집을 뺐다(CNN 약관이 자동 이용을 허락하지 않음, 약관 부록 C5 · lake 에 남은 행은 그대로, owner 결정), 원천이 없는 항목은 화면에서 내린다). 국장 묶음 아래 수급 표(`zones/FlowZone.svelte` `embedded` — 미장은 원천이 없어 칸을 두지 않는다 — 3행 × 5열: 보드 · 외국인 강도(20일 z) ·
  기관 강도(20일 z) · 외국인 누적 5일 · 20일. 누적은 보드의 서버 `unit` · `unit_verified` 로만 표기(§15 flows) — 검증된 KRW = 억 ·
  검증된 SHARES = 주(정확한 값·근거 `unit_basis` 는 툴팁) · 검증 전 = 숫자 + "단위 미확인"(사유 `unit_verified_reason` 은 툴팁 —
  키보드 포커스로도) · unit null = 숫자 + "단위 미상"과 사유 원문. 필드 이름의 `_krw` 로 환산하지 않는다) ·
  B 시가 갭 예보(맨 아래 — 모델 미승인이면 "예보 없음" + 사유 원문 + 상태 · 권한 "매매 판단에 쓰지 않음") · C 섹터 강도(통합 =
  시장마다 상위 10, 국장·미장 탭 = 전체 · 미장은 등락률 순 · 막대 → P-07) · E 오늘 일정(다음 발표 한 줄 = 남은 시간 · 시각 · 시장 ·
  제목, 아래 오늘 행 전부 · 중요도 = 계약 공백) · F 핵심 5(서버 `top5` 순서, 4단 한 줄, "핵심 n/5" · 시장 미상 건수) · G 봇(운용 ·
  러너 · 진입 · 보유 · 진입 대기 · 오늘 체결 · 시장별 시나리오 · 기준 시각 — 진입 = KILL 반영, 개수를 모르는 레인은 0 이 아니라 생산자
  선언 `lane_status` 와 빠진 능력, 좁은 칸에서는 이름 아래 전폭 값 줄) · H 후보 상위 5(깔때기 · 서버 판정 칩 한 줄 · 행 = 종목명 ·
  유력 진입 전략(스캔 전략은 툴팁) · 순위 출처 display_rank/rank · 등급 근거) · I 세션 요약(맨 위 — 시장 논지 · 미장 영향 · 수급 ·
  유의점 문단, 원문 전문 + AI 보조 해설 · 모델 · 생성 시각, 서버 STALE 판정 그대로) · J 야간·외부(국장 탭 전용 · 연구 전용).
- 캘린더(월 달력 = 일요일 시작 · 날짜마다 건수 · 오늘 = 서버 `today_kst` · 달 넘기기 · 날짜 누르면 그 날 목록 · 이 달 밖 〈n〉건 +
  [전체 목록](지난 발표의 결과·해석까지) · 실적만) ·
  이벤트(유형·중요도 칩 — 시장을 바꾸면 중요도 선택을 비움 · 지분 "오늘 n건 · 마지막 제출 〈날짜〉(〈n〉건)" · AI 메모는 4단 밖, 미장 뉴스는 국장 영향
  `kr_impact` 도) · 세션 리포트(`pages/brief/reports.ts`: 색인 → 날짜·종류·차수 → 본문, 목록 50행 + "전체 n 중 50" + [더보기] =
  facts 페이지 50행씩, 본문이 바뀌면 옛 facts 응답을 버림(요청 토큰 + 구간 확인), 전체 수를 몰라도 `truncated` 면 [더보기]).
  사실 값은 구조 렌더러(`pages/brief/ValueView.svelte` · 순수 부분 `value.ts`)로 그린다 — 값은 바꾸지 않고 JSON 문법으로 찍지 않는다:
  객체 = 키/값 행(키 = 생산자 키 원문, 고정폭 · 흐린 색), 중첩 객체 = 들여쓰기 묶음, 깊이 3부터 "{n개 키}" · "[n개]" 펼침 단추
  (aria-expanded) · 객체 배열 = 표(열 = 키 합집합, 처음 나온 순서 · 칸 안 중첩값은 "[n]" · "{n}" → 그 행 아래 전폭으로 펼침 · 넓은 표는
  표 틀 안에서만 가로 스크롤) · 스칼라 배열 = " · " · 숫자 = 자릿수 구분 · 소수 최대 4자리(반올림했으면 원값 툴팁) · null = "—"(원문
  null 툴팁) · 문자열 원문(줄바꿈 허용). [더보기]로 받은 행은 표에 이어 붙는다. 같은 렌더러를 P-07 행 · P-06 반응 원문 칸에도 쓴다.
  리포트 기본값 = 날짜: 브리핑 기준일(색인에 없으면 가장 늦은 날) · 종류: 그 날 데이터 컷오프가 가장 늦은 리포트의 종류 · 차수: 마지막.
  읽는 중에 새 리포트가 와도 읽던 날짜·종류·차수를 유지하고 "새 차수 〈n〉 도착 — 최신 보기"로만 알린다. 그 종류가 색인에 없으면
  생산자 상태(`briefing.reports.kinds[kind]` — status · 마지막 성공). 색인이 읽지 못한 파일(`errors`)·형식 결함·잘림은 막대의
  [색인 알림 〈n〉건] 단추로 펼쳐 본다(누를 때만 — 값 도착으로 아래가 밀리지 않게).
  본문·facts 를 거부한 응답(`data: null`)은 봉투 파일 목록의 사유 원문. AI 해설을 그 리포트 옆에 붙일지는 서버 판정(본문
  `ai{available, kst_date, blank_reason}`) — 화면은 날짜를 비교하지 않는다(필드가 없는 서버면 "서버 판정 없음").
- 4단 해석(`pages/brief/event.ts`)은 원천 문장만 옮긴다 — 핵심 변화 = 공시 `findings[].text` · 인물 `key_points` `{point, topic}` →
  "topic — point" · 지분 사실(값이 null 인 항목은 뺌), 의미 = `meaning.text`, 방향·리스크 = `stance`·`stance_evidence`·`confirmation`
  코드 + 사건 반응 축 "label_ko · +5분 p5% · +30분 p30%"(§15 — 발표 직전 완결 5분봉 대비 변화율, 값이 없는 사유 `gap` 이 있으면
  "· 갭 사유") · 관측 불가 사유(`reaction.blank_reason`). P-06 은 축 근거(`basis`) 원문을 한 줄로 함께 보인다(US2Y = 수익률 방향
  대리값, bp 아님). 인물 요지와 반응 축은 가드가 항목마다 모양을 검사한다(모르는 추가 키는 허용, 틀린 항목만 행 결함). 규칙이
  조립한 문장(인물 `confirmation_ko`, 캘린더 `summary`·`counter_case`, 섹터
  분석 `headline`·`highlights`)은 서버가 어떤 응답에도 싣지 않는다 — 캘린더 해석 칸 = `what_changed` · 서프라이즈 · 확인 코드,
  P-07 분석 = 상태 · 기준일 · 생산자 사유 · 그 섹터 행의 `signal` · `direction`.
- 팝업(처음 열 때 받는 지연 로드 — 셸 첫 청크에 브리핑 코드가 섞이지 않게): P-06 이벤트 모달(`shell/overlays/EventModal.svelte` —
  사건·일정 id 로 찾음, 종목 칩 → 모달 닫고 P-01) · P-07 섹터 퀵 모달(§6 가운데 720px, `shell/overlays/SectorModal.svelte` — 모달이라
  주소에 남기지 않음). P-07 은 구획마다 상태 칩 + 기준일 + 낡으면 흐리게(강도 `kr_rs` · 수급 `sector_flows`(행 = 구조 렌더러 + 키
  이름표 사전 — foreign_net 외국인 순매수 · institution_net 기관 순매수 · total_net 외국인+기관 합계 · symbol_count 업종 종목 수 ·
  covered_count 수급 확보 종목 수 · coverage 커버리지(백분율), 원 키·원값은 툴팁. 금액 단위는 서버 `source_unit` 원문 그대로 —
  생산자가 공식 문서 미확인이라 적어 "백만원"을 붙이지 않는다) · 분석 `analysis` 의
  생산자 결합 거부 사유 원문 · 그 섹터 행의 signal·direction), 부제는 시장·섹터만, 선도·부진은 생산자 표지만(둘 다 아니면 "—"), 구성 종목·관련 이벤트 =
  계약 공백. 개발 빌드 전용 `window.__deskDev.overlays` 로 모달을 id 로 바로 열 수 있다(확인 스크립트용).
- 접근성: 툴팁에만 있는 사유·출처도 키보드로 닿는다(`tip` 이 포커스를 못 받는 요소에 tabindex 를 붙임 — 문구가 있는 동안만).
  모달 포커스 가둠은 `summary` 를 포함한다. 눌림·선택은 색만이 아니라 체크(필터 칩) · 밑줄(세그먼트 · 달력의 고른 날)로도 보인다.
- FIXTURE 모드: 브리핑 주제 = 생산자 골든 now_a(`briefing`·`sector_flow`·`calendar`·`event_radar`·`automation`·
  `candidates_top5`·`market_context`). now_b 골든은 후보 전체 목록뿐이라 `?fixtures=b` 의 브리핑 주제는
  "FIXTURE 골든 없음 — …" 오류로 그린다(예제를 지어내지 않음). 생산자 골든 테스트가 기계마다 달라 고정하지 않은 자리표시
  (`<book mtime>` · `<file size>`)는 null(값 미상)로 싼다. vitest(`data/briefing.test.ts`)도 같은 골든으로 가드를 돌린다.
  `&fixtureDelay=<ms>`(FIXTURE 모드에서만, 최대 10초)는 브리핑 주제 예제를 그만큼 늦게 준다 — 골격(400ms 뒤 보임) → 값 전환의
  레이아웃 이동을 확인 스크립트가 재현하는 용도. 값 칸은 골격과 같은 최소 높이(생산 모양 행 수)라 받은 행이 적거나 공백 사유여도
  칸이 줄지 않는다.


### 2026-10-25 재구성 — 현재 구획 → 새 위치(UI-2, 정민님 10-25 · 승인 시안 BriefPC · Main)

규칙: 보유를 뺀 모든 구획이 남는다(정민님 "뭐가 사라진게 너무많은데"). 같은 정보는 정본 한 곳, 다른 곳은 한 줄 + 이동.
"합침" = 그 값이 표의 다른 칸 안에 그대로 선다(값은 사라지지 않음).

**브리핑 › 오늘**(PC 띠 위→아래 · 폰 = 한 열, 접힘 "자세히")

| 현재 구획 | 새 위치 |
|---|---|
| 머리 시장 선택(BriefHeader 국장·미장) | 머리 탭 두 개 = 시장 · 세션 단계("국장 · 장마감 10-23", "미장 · 장전 10-26") — 단계는 시장마다 백엔드 세션(phase.ts) |
| 단계 선택(장전·장중·장마감 수동, 10-21 정민님) | 남김 — 탭 아래 조용한 한 줄(자동/수동 · 사유) |
| 첫 줄 BriefLead(세션 · 지수 3) | 합침 → 탭 이름(세션) + 지수 띠(A) |
| A 시장 TempZone(지수 · 파생 · 시장 폭 · 장전 예상 · K200 · VKOSPI · 공탐 게이지 · 야간 심리) | 띠 0 전체 폭 지수 띠 — 두 시장 항목 모두(고른 시장 먼저), 칸 내용 그대로 |
| I 세션 요약 SummaryZone | 띠 1 왼쪽 위 |
| K 시장 방향 · 근거 DirectionZone | 띠 1 왼쪽 아래 |
| B 시가 갭 GapZone(국장) | 띠 1 오른쪽 위 |
| J 야간·외부 ExternalZone(국장) | 띠 1 오른쪽 가운데 |
| P 자동매매 AutoZone | 띠 1 오른쪽 아래 |
| L K200 옵션 OptionsZone + K200OptionsBlock(사실 줄 · 미결제 막대 · 기간구조 · 스마일 · 월물 표 · 풋/콜 20점) | 띠 2 전체 폭(국장): 미결제 막대 · IV 그림 · 월물 표 + 해석 칸(서버 해석 없음 = 원인 한 줄) — 모든 단계에서 전체(장중 막대만 보기 폐지) |
| D 수급 FlowZone | 띠 3 왼쪽 — 표 + 투자자별 순매수 막대 + 해석 칸(서버 해석 없음 = 원인 한 줄) |
| O 집중 종목 · 진입선 근처 FocusZone(장중만) | 띠 3 오른쪽 "러너 후보 · 진입선 가까운 순" — 모든 단계 |
| H 후보 상위 5 CandidateZone | 합침 → O 머리 "열린 후보 n"(러너 레인 합) · 최근 발굴 순 목록은 R 과 셋업 화면(같은 후보가 두 구획에 서지 않게, 10-21 규칙) |
| R 새로 올라온 후보 FreshZone(장중만) | 띠 3 오른쪽 O 아래 — 모든 단계 |
| M 관심종목 현황 InterestZone | 띠 3 오른쪽 맨 아래 |
| C 시장 지도 MapZone(섹터 막대 + 펼침) | 띠 4 왼쪽 — 섹터 › 분야 squarified 트리맵(절대 좌표, 칸 넓이 = 분야 종목 수, 작은 칸은 글자 없이 이름 툴팁 · 누름), 누른 칸 = 아래 한 줄(분야 등락 · 상승/하락 수 · 오른/내린 종목), 섹터 꼬리선 · 상승/하락 수 = 섹터 이름 툴팁 |
| Q 장중 급변 · 상위 MoversZone(장중만) | 띠 4 오른쪽 — 모든 단계 |
| N 섹터 강도 SectorZone(장중만) | 띠 4 오른쪽 Q 아래 — 모든 단계(폰 = "업종" 접힘) |
| F 핵심 이벤트 EventsTopZone(다음 발표 · 오늘 일정 · 핵심 5) | 띠 5 셋째 열 위 |
| (새) 공시 · 중요 | 띠 5 첫째 열 — ui.event_radar.v1 공시·지분 행(시장 거름, 서버 중요도) |
| (새) 뉴스 · 연준·인물 발표 | 띠 5 둘째 열 — 같은 원천 뉴스 행 · 인물 원문 행 |
| E 일정 달력 MonthZone | 띠 5 셋째 열 아래 + 다가오는 일정 줄(서버 행 · 중요도) |
| G 보유 HoldingsZone | **제거** — 정민님 10-25 "브리핑에 보유 넣지 마"(보유 = 자동매매 › 보유 · 계좌) |

**브리핑 서브탭**: 시장 지도(MapTab — 이미 squarified 트리맵, 그대로) · 관계망 · 매크로 · 캘린더 · 이벤트 = 그대로(이번 재구성 범위 밖, 공유 부품만 같이 씀).

**종목분석**(UI-1 소유 = 차트 탭 차트 부품 · 탭/세그먼트 표시 · 팝오버·시트 · 페이지 전환 — 손대지 않음)

| 현재 구획 | 새 위치 |
|---|---|
| 위 탭 차트 · 호가·체결 · 종목정보 | 그대로(차트 탭 = UI-1, 호가·체결 = 긴 목록 접기만) |
| 머리(이름 · 가격 · 등락 · 코드 · 종류 · 섹터 칩) | 그대로 |
| InfoGlance 6칸(밸류 · 실적 추세 · 재무 체력 / 수급 요약 · 주주·배당 · 다음 일정) | 남김 — 열린 하위 탭이 같은 표를 전부 그리는 칸은 한 줄 요약 + 이동(실적·밸류 탭 = 밸류·실적 추세·재무 체력, 수급·주주 탭 = 수급 요약·주주·배당, 공시·뉴스·일정 탭 = 다음 일정) |
| SectionIndex 하위 탭 | 그대로 |
| 분석 리포트: EntryOpinion · ReportStatus · ReportCover · 지표 판정 JudgeGrid | 그대로(글자 · 간격만) |
| 실적·밸류: FinancialsPanel(실적 추이 · 피오트로스키 · 재무제표) · 밸류에이션 · 컨센서스 · 컨센서스 표 · 리포트 줄 3 | 그대로(글자 · 간격만) |
| ETF 구성 FundComposition | 그대로 |
| 사업: BusinessFacts · 섹터 줄 · UsResearchBlock · 리포트 줄 | 그대로 |
| 수급·주주: FlowIntradayPanel(대량체결 목록) · SummaryPanel · FlowDays · MarketFlowBlock · 리포트 줄 · OwnershipBlock · 절 값 · FundHoldersBlock · ReportLine · DilutionBlock · 리포트 줄 | 그대로 — 대량체결 목록은 처음 20행 + "더 보기"(전부 펼침) |
| 섹터: SectorPlace · 피어 표 | 그대로 |
| 공시·뉴스·일정: NewsBlock · 이벤트 달력 EarningsDateBlock · 리포트 줄 2 · 리스크 | 그대로 |
| 근거(접힘): EvidenceBlock · 원천 값 · ResearchFold | 그대로 |

## 자동매매 국장·미장 · 계좌 · 시스템 (§5.2 · §5.5 · §5.6 · §16 러너 원천 배선)

- 원천 = Rust Shadow 러너(`stock-surface serve --runtime-state <dir> --shadow-config <path>`, 읽기 전용). 봉투 `source.kind` 는
  `RUNTIME`, 모든 모델의 첫 키 `runtime_source`(상태 READY·NOT_READY·NOT_CONFIGURED · as-of = 러너 틱 기록 · 읽은 세대) — 화면 맨 위
  한 줄로. 주제(요구되는 동안만): `runtimeAutoKr`·`runtimeAutoUs`(Z1–Z8) · `runtimeAccountKr`·`runtimeAccountUs`(계좌 Shadow 장부) ·
  `runtimeSystem`(시스템 · P-10). WS topic = `runtime_auto_kr` … `runtime_system`.
- 요청 때 읽는 넷(주제 아님, `requestRuntime`): P-02 후보·시나리오 · P-03 포지션 · P-04 레인(50건씩) · P-05 미진입(날짜·사유, 50건씩)
  — `shell/overlays/RuntimeDrawer.svelte`(처음 열 때 받음), 주소 `?d=rc:<id>`·`rp:<id>`·`rl:<시장>:<레인>`·`rn:<시장>:<사유|ALL>`.
- 가드(`data/runtime.ts`): 금액·가격·수량은 서버 10진 문자열 그대로(숫자로 바꾸지 않음 — 표기는 `pages/auto/view.ts decimalText`),
  NOT_READY 의 구획 = null(빈 목록 아님) + 형제 키 `*_blank_reason`, 러너 문서 원문(관리 메모·사다리·경보 증거)은 구조 렌더러.
- 러너가 게시하지 않는 값(현재가 · 진입 밴드 · 진입까지 % · 평가 손익 · R · 리스크 예산 · 슬리브 성과 · Toss 실계좌)은 서버가 싣는
  `gaps[]` 를 계약 공백 줄로만 그린다. 화면 계산은 셋뿐 — 자릿수 표기 · 만료까지 남은 시간 · 가격 사다리 눈금 위치(배치).
- FIXTURE 모드와 vitest 는 `rust/stock-host/tests/fixtures/runtime/golden/*.json`(실제 쓰기 경로로 채운 상태 폴더를 어댑터로 읽은
  값)을 쓴다. 요청 때 읽는 넷의 골든은 한 건씩(국장 종결 레인 · 국장 대기 후보 · 국장 포지션 · 미장 미진입).

## 종목분석 실시간 · 차트 (§19, 2026-09-28)

- **실시간 보기**: 종목분석 페이지(와 P-01 퀵 드로어)가 열려 있는 동안 `watchLive(market, symbol)` → Worker 가 `/ws/v1` 로
  `{"type":"watch"}` 를 보낸다(재연결마다 다시). 서버(`stock-surface serve`)가 수집기에 임대를 쓰고, 수집기 캐시가 바뀌면
  `{"type":"live"}`(현재가·등락·호가·진행 중 일봉·새 분봉)를 이 연결에만 민다(`src/lib/data/live.ts` 계약). 한 연결 = 한 종목:
  나중에 연 부품의 종목, 닫으면 그 전 것으로(`client.svelte.ts` 요청 더미).
- **차트 = TradingView Lightweight Charts**(`lightweight-charts` 5.x, Apache-2.0 — 라이브러리 로고 표시 유지). `CandleChart.svelte` 가
  서버 봉·겹침 값을 그대로 그리고, 같은 종목·시간틀(`resetKey`)에서는 마지막 봉만 `series.update`(확대 범위 유지). 장외 세션 구간은
  배경 음영(`chartPrimitives.ts` — 서버 `sessions[]`), 형성 중인 봉은 속 빈 캔들. 1분봉 = 서버 봉 + 받은 분봉(`liveChart.ts`),
  일봉 = 정규장 진행 중 봉(공급자 당일 값), 5분봉 = 서버 재조회(분 묶기는 서버). "장외 포함" 토글 = 서버 `ext=1`.
- **미장 보조 탭**: "TradingView" = 무료 위젯 iframe(`TradingViewChart.svelte`, 교차 출처 — 우리 페이지에 제3자 스크립트 없음, 데스크에
  CSP 없음 → 조정 불필요). 값은 TradingView 자체 데이터(출처 줄 명시), 우리 차트가 기본.
- **측정(2026-09-28, 헤드리스 Chrome, 격리 수집기·9131 데스크)**: 페이지 열고 첫 현재가 0.7 s(새 종목, 미장 정규장) · 수집기 수신 →
  브라우저 프레임 중앙값 82–141 ms(최대 265 ms). 번들: `CandleChart` 17.9 → 193.7 kB(gzip 7.2 → 64.0, 차트를 여는 화면에서만 지연
  로드), `AnalysisPage` 108.3 → 117.4 kB, Worker 216.4 → 220.8 kB. 렌더(1100 px, 따뜻한 상태): 마운트 동기 일봉 731봉 1.5–2.7 → 6.8–7.9 ms
  + 첫 그리기 0.2 → 3.5–8.9 ms, 마지막 봉 갱신 한 번 동기+그리기 일봉 ≈ 2.6 → 3.1 ms · 1분봉 2,000봉 ≈ 6 → 7.5 ms(라이브러리가 조금
  무겁다 — 이득은 축·십자선·확대/이동·증분 갱신을 유지보수되는 라이브러리가 맡는 것).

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
| `ui.safety.v1.market_session` | T4 세션 칩(국장·미장 phase 원문의 짧은 이름표). STALE·null = "세션 미상" + 사유 툴팁, 시간표 추정 없음(브리핑 머리줄은 라벨 "세션" + 값 "미상") |
| `ui.index_strip.v1` 테이프 7항목 | T3 테이프(`TAPE_KEYS` 순서). 일봉 종가 = 상태 칩에 거래일, 야간선물·perp 는 `change_basis` 없으면 "등락 —" + 사유 |
| `ui.health.v1` | 15초마다 조회. 조회 실패 · `importer.alive=false`("데이터 임포터 정지") · 임포터 모름 = 주의 한 건 + [다시 시도]. 스플래시 표면 스냅샷 줄에도 표시 |
| `surface_snapshot.status` | `LIVE` 만 정상, 나머지(FALLBACK·DEGRADED·STALE·OFFLINE·BROKEN) = 주의 한 건(사유 포함). 레일 신선도도 같은 기준 |
| null 인 `kill.active`·`entry.paused`·`mode`·`env`·`order_capability`·`pending_control_requests` · 최상위 `blank_reason` | 주의 "〈값〉 미상 — 사유"(경로 불일치 때 "정상"으로 보이지 않게) |
| `runner.pid`·`last_check_at` · 경보 `id`·`onset`·`onset_basis`(§15 D12)·`as_of` | 운용 상태 드로어 · 주의 목록 드로어(발생 시각, 처음 본 시각이면 그 표기) · 주의 띠. 경보 [확인] 은 발생 단위 — `id`, 없으면 code@as_of |
| 사전 `name_en`·`name_ko` | 종목분석 머리의 다른 이름(한글명, 없으면 이름과 다른 영문명). 사전을 못 받으면 "사전 조회 실패 — …" |

## 알려진 공백 (§14 에 없는 것)

- 스플래시 "계좌 동기화" 점검 줄: 셸 조회 모델에 필드가 없어 "계약 공백".
- `ui.health.v1` 의 `build`·`assets`·`read_models`·`sources[]`·`ws` 는 하위 필드 이름이 정해지지 않아 키만 확인하고 그리지 않는다.
- `market_session.status` 어휘는 닫혀 있지 않다(`STALE` 만 이름이 있음 — 그 밖은 원문 표시).
- 경보 발생 id(§15 D12)가 없는 경보(id 이전 생산자)는 [확인] 키가 code@as_of 라 export 가 새로 나올 때마다 같은 경보가
  다시 점멸한다(현재 생산자 골든은 모든 경보에 id). `FIRST_SEEN` 발생(구획 손상·폴백·export 없음·계층 이상)은 서버 재기동 때
  한 번 다시 점멸한다(서버 한계, D12).
