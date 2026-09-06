# Surface — Phase 1 최소 계획

> **소유 SH:** SH-3.4, SH-6.4의 최소 관측·알림. Dashboard 전체는 Phase 2, Telegram 조회는 Phase 3,
> Discord 확장은 Phase 5이며 [../../PHASES.md](../../PHASES.md)를 따른다.

## 목표와 경계

Phase 1에서는 Shadow가 이미 만든 사실과 위험 사건을 손실 없이 내보내는 최소 read-only 표면만 유지한다.
표면이 새로운 분석·매매 판단·브로커 제어를 만들면 안 된다.

## ✅ 검증된 기준선

- `trade/infra/surface_export.py`, `dashboard/`, `surface/telegram/`, `surface/discord/`의 부분 구현이 있다.
- Dashboard read-only 화면과 비동기 Telegram critical fan-out 일부가 존재한다.
- `BackgroundNotifier`가 stable message ID·status·attempt·failure detail을 구조화해 runner/observe/order
  partition receipt로 남긴다. 일일 digest는 실패 attempt별 영속+동기 retry·성공 ID dedup, watchdog은
  장애 episode dedup과 terminal receipt를 남긴다.
- 운영 배선과 조회형 기능은 각 후속 Phase 완료 상태가 아니다.

## Phase 1 허용 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-3.4 | 진입·대기·거절·만료·강등 이유의 무손실 export | ledger↔snapshot 대조 |
| SH-6.4 | [~] durable 기록 선행, bounded queue, terminal receipt, digest retry·성공-ID dedup | 단위 테스트 통과·실전송 probe 미수행 |
| SH-6.5 | 계좌·토큰·내부 경로 redaction | payload 회귀 테스트 |

## 후속 Phase로 넘기는 작업

- Phase 2: 거래 재생, 종목분석, deny/decision timeline, 브라우저 QA, dashboard 운영 배선
- P3-C: `[7] 내 계좌`가 토스 holdings+주문내역+로컬 성장곡선을 읽는다. 키는 데스크에 넣지 않고
  isolated sync 산출만 직독한다. 계약은 [`../infra/plan.md`](../infra/plan.md) P3-C.
- Phase 3: Telegram `/status`·`/positions`·`/today` 등 조회형 봇과 외부 watchdog
- Phase 5: Discord 종목분석·브리핑·스캔·외부 사용자 권한

## 완료 조건

표면 값이 ledger/snapshot과 자동 대조되고 stale·broken·offline을 구분하며, 알림 실패가 보호 SELL이나
핵심 런타임을 블로킹하지 않아야 한다.

## W13 — 데스크 재정립 개발명세서 (lead 작성 2026-09-06 · owner 지시 06:2x · 인벤토리 = `C:/tmp/desk_inventory/INVENTORY.md`)

> owner 발화(원문): "국장탭이랑 미장탭 나뉘어져있는데 … 한 페이지 안에서 탭구분 … 자동매매 페이지에 어울리는 화면 … 각 페이지 화면안에
> 어떤 탭이 들어가야할지, 그 탭에는 어떤 정보가 들어갈지 … 어떤식으로 보여줘야할지 … 모바일에서 사이드바를 아래로 가로로 …
> 빈공간 많은 박스 배치 … ai티나지않게, 30년차 전문 트레이더의 관점에서".
> lead 해석: 데스크는 **"오늘 무엇을 살지·왜 못 샀는지·들고 있는 것이 계획대로인지·시스템이 살아 있는지"** 를 30초 안에 읽게 하는
> 도구다. 화면은 트레이더의 하루 순서(개장 전 → 장중 → 장후 복기)를 따르고, 국장/미장은 **같은 화면의 시장 탭**으로만 갈린다.
> 설계 레지스터 = product(도구가 과업 뒤로 사라져야 함) · 색 전략 = Restrained(강조색은 상태·선택·1차 액션에만) · 장면 문장 =
> "한밤(미장)과 아침(국장), 스마트폰과 데스크 모니터를 오가며 커피 한 잔 시간에 판단하는 개인 트레이더" → 다크 유지·밀도 높게·동작은 상태 전달만.

### 0. 인벤토리가 확정한 문제(수리 대상 — 추측 0)

| # | 문제 | 근거 |
|---|---|---|
| P1 | 미장이 `us` 전용 화면 + `auto` US 탭 + `scan` US 탭에 **같은 카드 3벌**(스캔·관심·목표·성과) | INVENTORY §2 |
| P2 | `auto`(자동매매) KR 탭 카드 3장뿐 — **체결/주문 원장 0·관리(사다리·스톱·TP) 0·성과 0·kill/pause 사유 0**, `SNAP.auto` 174KB(64건·lane 7종)는 **소비 0** | INVENTORY §3 |
| P3 | `portfolio` 20장 중 13장 빈 상태, `.pf-row` 8칸 중 6칸이 `min-height:320px` 빈 박스 | §1-2 |
| P4 | 모바일: `.rail` 58px 상시 좌측 컬럼(드로어/햄버거 0) → 390px 에서 콘텐츠 300px, 레일 484px 세로 스택이 본문과 경합 · `@media 1100px` 상충 · `.theme-btn{display:none}` 이 `/atlas` 링크까지 숨김 | §4 |
| P5 | `/api/desk/surface` **13.7MB 를 15초마다** 전송 · `/api/ops` 0.9~2.1s 를 전 화면 15초 폴링 | §6 |
| P6 | 빈 상태가 **사유 없이 소멸**(관찰 시나리오 0 → 카드 제거) · `us_shadow_perf` available:false + blank_reason null · 운영 명령(`.venv/bin/python …`)이 사용자 화면에 노출 | §7 |
| P7 | 명칭 중복(레일 "지도" vs 타이틀바 "시스템 지도") · `search` 화면 본문 1줄 | §1-3·§1-9 |
| P8 | owner 요청 채널 부재(알림은 system 우측 pane 뿐·owner_asks 는 미렌더) — **W12-A 가 신설 중** | §5 |

### 1. 정보 구조(IA) — 11화면 → 8화면, 시장은 탭

| 순서 | 화면(레일) | 단축키 | 시장 탭 | 목적(트레이더 문장) | 흡수·폐기 |
|---|---|---|---|---|---|
| 1 | **브리핑** | 1 | KR · US · 매크로 | "오늘 장 들어가기 전 5분 — 국면·섹터·일정·후보 요약" | `us` 화면의 시장 맥락 4장(지수·VIX 기간구조·breadth·섹터 ETF)을 **US 탭**으로 흡수 |
| 2 | **자동매매** | 2 | KR · US | "봇이 지금 무엇을 보고·무엇을 샀고·왜 안 샀고·어떻게 관리 중인가" | `SNAP.auto` lane 소비 신설 · US 관찰 이력/시나리오 배선 · `us` 화면 폐기 |
| 3 | **시장 후보** | 3 | KR · US | "스캔 결과·관심종목·검색식 — 후보 파이프라인 한눈에" | 현 `scan`+`watch` 통합(서브탭: 후보 / 관심종목 / 검색식·태그) |
| 4 | **포트폴리오** | 4 | KR · US · 합산 | "슬리브(DAY/SWING/CORE) 배분·목표·드리프트·성과·복기" | 현 `portfolio` 재배치(빈 카드 = 사유 1줄로 접힘, 320px 박스 폐기) + `us` 의 목표/스크린 카드 흡수 |
| 5 | **종목분석** | 5 | (종목 단위 — KR/US 배지) | "한 종목을 국장급으로 뜯어보기 → 편입/관심 등록" | 현 `search` — 본문에 최근 분석·관심종목 바로가기·검색식 결과 진입로 채움 |
| 6 | **계좌** | 6 | KR · US · 합산 | "실제 돈 — 현금·보유·주문·성장곡선" | 현 `account` 표를 시장 탭으로 분리(혼재 표 폐기) |
| 7 | **시스템** | 7 | — | "살아 있나·데이터 신선한가·무엇을 해달라는가" | 현 `system` + **owner 요청**(W12-A) + 알림을 상단으로 |
| 8 | **지도·자료실** | 8 | — | "봇의 두뇌 구조·학습 곡선·측정 판정·자료" | 현 `brain`+`library` 통합, 타이틀바 `/atlas` 는 "구조도" 로 개명(명칭 중복 해소) |

- 폐기 화면: `us`(1·2·3·4 로 흡수), `watch`(3 으로), `library`(8 로). NAV 는 `NAV_LABEL` SSOT 갱신·단축키 재배정·`test_desk_atlas_layout` 갱신.
- **시장 탭 규약(전 화면 공통)**: 탭 = `KR | US`(+ 화면별 `합산`/`매크로`), URL 해시 `#auto/us` 로 상태 보존, 마지막 선택 localStorage, 데이터 없는 탭은 사라지지 않고 **사유 1줄**로 남는다. KR 개장 중엔 KR 탭, US 정규장 중엔 US 탭이 기본(시계 기반 — `us_phase`/`is_kr_manage_session`).

### 2. 화면별 명세 — 탭 → 블록 → 정보 → 표현

#### 2-1. 브리핑 (렌즈 8~9개 → 시장 탭 3개 + 렌즈 칩)
| 탭 | 블록 | 정보(데이터원) | 표현 |
|---|---|---|---|
| KR | 오늘의 국면 | `market_context`(breadth_state·A/D·%>MA200·HHI·index_up_breadth_down), `kr_index_live` | 좌 2/3: 지수 2행 + breadth 3축 수치 스트립. 우 1/3: 국면 라벨 1개 + 사유 1줄(캡션) |
| KR | 섹터·자금 | `sector_rs`(신선도 배지 STALE 시 날짜 붉게), `sector_flow`, `market_flows` | 수평 막대 정렬(상위 8) — 표 아님 |
| KR | 오늘 일정 | `kr_macro_calendar`(출처표시)·`kr_earnings`·`watchlist_disclosures` | 타임라인 1열(시각·항목·출처) |
| KR | 후보 요약 | `candidates` 상위 5 + 검색식 영수증 | 행 5개 · 클릭 = 시장 후보 화면 |
| US | 야간 맥락 | `usMarketCard`·`usContextCard`·`usVixTermCard`(CONTANGO/BACKWARDATION 라벨+비율)·`usBreadthCard`(분모 병기) | KR 탭과 **같은 격자** |
| US | 섹터 ETF | `usSectorEtfCard`(NASDAQ 라벨 SSOT · SPDR 불일치 건수) | 수평 막대 |
| US | 일정 | `official_macro`(BEA 시각 포함)·`foreign_upcoming`(통화 배지)·8-K 최근 | 타임라인 |
| 매크로 | 발표 해석 | `macro_release_analysis`(예상·실제·서프라이즈)·AAII·put/call | 표(발표·예상·실제·반응) |
| 공통 | 브리핑 본문 | `interpretation`(로컬 LLM 해석·표시 전용) | 산문 65ch, `briefFactLeaf` |
- 빈 상태: 각 블록 자체 `blank_reason`(예: `sector_rs` STALE → "8/28 기준 · 다음 EOD 배치 후 갱신").

#### 2-2. 자동매매 (KR · US 탭 — 두 탭 **동일 블록 순서**)
| 블록 | 정보(데이터원) | 표현 |
|---|---|---|
| 상태줄 | `/api/control`(runner_alive·entry_paused **+reason**·kill **+reason**)·order_capability·워치독 verdict | 1행 배지 4개 + 사유 1줄. ON/OFF 토글은 KR 만(US 는 러너 권한 NONE 사유 표기) |
| 오늘 한 일(타임라인) | `band_transitions-<date>`(밴드 전이)·체결(`trade_events` FILL/EXIT)·거부(`entry_deny` stage=entry_gate)·rescue | 시각순 1열 타임라인, 사건 유형 아이콘·심볼·1줄 사유. 0건 = "오늘 사건 0 — 마지막 사건 <시각>" |
| 시나리오 파이프라인 | `SNAP.auto` lanes REQUESTED→WATCHING→READY→ENTERED / REJECTED·EXPIRED·INVALIDATED | **lane 스트립**(가로 7칸, 각 칸 건수·클릭 시 아래 표 필터) — 새로 소비 |
| 관찰 시나리오 | `scenarios.watching` + `SNAP.auto` 항목(playbook·entry_band·distance_to_entry_pct·price_health·valid_until·supported/rejected_scenario_count) | 표: 종목·셋업·진입1/2·스톱(ATR 배수)·목표·밴드·거리%·유효기한·상태. 0건이면 **카드 유지 + 사유** |
| 보유·관리 | `positions` + 관리 축(stop state INITIAL_RISK/TP1_LOCKED/RUNNER·본전 arm·트레일 소스 structure_lo·daily_atr·MFE R) | 표: 종목·평단·현재가·수량·평가 R·스톱(상태)·TP1·다음 관리 조건. 행 확장 = 시나리오 원문 |
| 왜 못 샀나 | `/api/observation_history`(KR) · US 동형(신규 배선 — `entry_deny` US reader) | 표: 시각·종목·단계·사유(한글 통역)·would_trigger |
| 슬리브 성과 | `sleevePerfTable`(DAY/SWING/CORE — US 는 CORE 실집계) | 기존 표 재사용 |
| 슬리브 배분·CORE 레인 | KR core_book/rebalance status · US `us_core_status`(alert 블록 포함) | 2열: 목표 vs 실보유 막대 + 마지막 리밸런스 사유 |
- US 탭 신규 배선(생산자 실존·소비자 0): 관찰 이력·시나리오·거부 사유(US `entry_deny.v1`·`us_shadow_book` pending/report) — reader 신설 diff.

#### 2-3. 시장 후보 (KR · US 탭 / 서브탭 후보·관심종목·검색식)
| 서브탭 | 정보 | 표현 |
|---|---|---|
| 후보 | 현 `scan` 표(KR 13열·US 12열) + 퍼널 스트립 + 8-K 열(US) + 등급 A/B/C·역행 강도(KR) | dense 표 유지, 모바일은 카드화(`data-label`) · `observed_trading_date`/대상 세션 라벨 |
| 관심종목 | 현 `watch` 마스터 표 + 미리보기 pane(모바일은 하단 시트) | 시장 칩 폐기(탭이 대신) |
| 검색식·태그 | 검색식 15종 영수증·tag_edge 리포트·태그 registry 가중 0 표기 | 표 + 발화 건수 막대 |

#### 2-4. 포트폴리오 (KR · US · 합산)
- 상단 고정: 슬리브 배분(DAY/SWING/CORE 목표 vs 실) 1행 스트립 + 드리프트 경고.
- 블록: 목표/편입 제안 · 성과(sleevePerf·shadow perf) · CORE 스크린(KR `csCard`, US `usScreenCard` — 운영 명령 문구 삭제, "다음 EOD 배치 16:25 후" 로) · 복기(eod_review·improvement·cohort·tag_edge — **오프라인이면 카드 1장에 사유 4줄로 접기**) · 학습(방향 등급 카드 W6-d).
- `.pf-row min-height:320px` 폐기 → `auto-fit minmax(320px,1fr)` + 빈 카드는 `details` 접힘(사유 1줄).

#### 2-5. 종목분석
- 본문: 검색 입력(상단 고정) · 최근 분석 6건(revision·시장 배지) · 관심종목 바로가기 · 검색식 통과 종목 진입로(KR/US) · 분석 실행 대기열(`analysis_jobs` PENDING).
- 분석 결과 6탭(기존 `Enter/D/S/P/C`) 유지, 봉 무결성 배지(W10-A) 유지.

#### 2-6. 계좌 (KR · US · 합산)
- 현금 7칸 → 시장별 3칸(가용·예약·평가) + 합산 1행. 보유 표는 시장별(혼재 표 폐기). 주문이력·성장곡선·계획복기 유지. 토스 수동 포지션은 `MANUAL_EXTERNAL` 배지.

#### 2-7. 시스템
- 순서: ①**요청사항**(W12-A `owner_requests` — URGENT/ACTION 상단, 절차 문장) ②알림(`/api/alerts`) ③프로세스 stat·워치독 ④소스헬스(신선도 4단) ⑤접힘 45개(그대로). 헤더 배지 `요청 N` 은 이 화면으로 링크.

#### 2-8. 지도·자료실
- 서브탭: 구조도(현 brain 6카드) · 학습(성장곡선·최근 학습·방향 등급·스코어카드 기준선) · 자료실(현 library). 타이틀바 `/atlas` = "구조도".

### 3. 셸·레이아웃·모바일
- **레일**: ≥1100px 좌측 세로 레일(현행) · **<820px = 하단 고정 가로 탭바**(5칸: 브리핑·자동매매·후보·포트폴리오·더보기 — "더보기" 시트에 종목분석·계좌·시스템·지도) · 820~1100px = 좌측 아이콘 레일(라벨 숨김). 터치 타깃 44px, `env(safe-area-inset-bottom)`, 현재 화면 표시.
- 타이틀바: 모바일에서 검색·상태줄 1행 + `/atlas`(구조도) 링크 유지(`.theme-btn` 숨김 규칙에서 분리).
- 격자: 카드 고정 높이 금지 → `repeat(auto-fit, minmax(300px, 1fr))`, 빈 카드 = `details` 접힘 + 사유. 중첩 카드 금지. 좌측 컬러 스트라이프 금지(현행 `.card` 검사).
- 표: 모바일 `data-label` 카드화, 가로 스크롤은 표 컨테이너 안에서만(`.tbl-wrap`).
- 폴링: `/api/desk/surface` 를 **화면별 섹션 요청**(`?sections=` 화이트리스트)으로 분할, 비활성 화면은 폴링 정지, `/api/ops` 는 30s + 서버 5s 캐시.
- 동작: 150~250ms 상태 전이만, `prefers-reduced-motion` 대안, 페이지 로드 연출 0.
- 색: 토큰 SSOT(W5 `:root`) 유지 — 상태색(ok/warn/err)만 의미색, 장식 그라데이션·글래스 0.

### 4. 빈 상태·정직성 규약(전 화면)
- 카드는 데이터 0 이어도 **사라지지 않는다**: 제목 + 사유 1줄(무엇이 없고, 언제 생기며, 누가 만드는지) — 사유가 없는 빈칸은 결함.
- 신선도: 각 카드 우상단 as-of + 4단 배지(LIVE/FALLBACK/DEGRADED/STALE). STALE 이면 값은 회색·날짜 강조.
- 운영 명령·파일 경로는 사용자 화면에 노출하지 않는다(시스템 화면 접힘 절만 예외).
- 이미지·위젯 안에는 데이터·이름·단위만(§7-6-b).

### 5. 구현 순서(코더 편성 — desk.html 단일 파일이라 **직렬**, 서버는 병렬)
1. **C1 셸·모바일·격자**(desk.html CSS/레일 마크업/NAV 재편·`us`/`watch`/`library` 폐기 리다이렉트) — impeccable `adapt`·`layout`.
2. **S1 서버 병렬**(app.py·readers): 섹션별 surface 엔드포인트·ops 캐시·US 관찰이력/시나리오 reader·auto lane reader·계좌 시장 분리 payload.
3. **C2 자동매매·시장 후보·브리핑 탭 통합**(렌더 함수 재배치·`SNAP.auto` 소비·빈 상태 규약).
4. **C3 포트폴리오·계좌·시스템·지도 재배치** + 명칭·문구 정리(`clarify`).
5. **검증**: node vm 렌더 락 갱신 + 실브라우저 390/768/1440 스크린샷(lead) + `test_desk_*` 전건 + `/api/*` 200.

### 6. 판정한 기본값(owner 가 뒤집을 수 있음)
- 미장 시총 하한 $300M(측정 계약 `usdg.r2`) · 섹터 SSOT NASDAQ(SPDR 교차검증) · 다크 테마 유지 · 하단 탭바 5칸 구성 · `us` 전용 화면 폐기(탭으로 흡수).
