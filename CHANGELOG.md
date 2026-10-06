# CHANGELOG — 완료·폐기 기록 (날짜순, 한 줄씩)

> `PLAN.md` 에서 닫힌 항목은 여기로 온다. 경위·설계 서술은 git 이력이 담당한다. 이 파일은 증가만 한다.

## 2026-10-06 — 보유 시간 없는 구조 관리(대표님 "홀딩 시간개념자체를 버려 … 장투도 하나의 포지션관리", "본절올리는 로직이랑 불타기 로직 … 트레이더 입장")

- **STR-28 닫음**: `SWING_PM_V4`(시간·고정 익절 rung 없음) + `STRUCTURE_LADDER_V1` — 손절선 사다리(장중 H1 확정 저점 → 본절만 · MFE 1.5R 폴백 본절 · 일봉 HL − 0.3 ATR 트레일, raise-only) · 구조 불타기(손절선 ≥ 평단 ∧ 새 HL ∧ 직전 스윙 고점 돌파 종가 ∧ 종가 ≤ EMA20 + 3 ATR, 직전 leg × 0.5, ≤ 3회, HL 하나에 1회) · 리듀서 "추가분 손절 < 추가분 가격" · 미장 같은 원칙(계획 target 청산 생략) · S04@1.4.0(배포 o 단계 기본값, `ACC_HIDDEN_GEM` 퇴역 3da8e6c7 · 기준지수 ACC 분리 f05b6e26 — 첫 Shadow 기동 때 실행) · 회고 `PROFIT_STOP` 귀속 · 반사실 경로 일봉 구조 공유 · 매매 회고 "다른 청산 규칙이었다면"(`review_alternative_exits.v1` — 과열·O'Neil·7/8일, 실매매엔 넣지 않음: 측정상 구조 사다리를 이긴 익절 규칙 없음) · 대조표 7.40~7.49 · 데스크 V4 관리 표시. 근거 = `docs/research/2026-10-06-acc-factor-search/`(관리 시뮬 거래당 순 R 학습/봉인 현행 +0.11/−0.06 → 구조 +0.44/+0.19).

## 2026-10-03~04 — 완전 업그레이드 1차: 오픈데이터·존·Rust 이관·이력 깊이(대표님 "완벽하게 업글", "구 파이썬 러스트로 바꾸고 제거", "마감 없이 다 끝나고 섀도우")

- **매매 판단(Rust)**: 지지저항 다중 존 + 차트 상자(STR-24) · 종목 화면 조건부 계획 `ui.symbol_plan.v1` · 공시 A11 차단·악재 청산(STR-26) · 시장구조 관측(DAT-25, 가중 0) · 존/구조 조건부 빈도(MEA-16, N·Wilson CI) · S04@1.1.0 스타터+3트랜치(미활성) · §3-3 등급 생산자 · U5 진입 방식 반사실 비교(관측) · 2-G 가격 기준(기업행위 보정) 러너 등급·차트 edge·stage-1 배선(`price-policy.2026-10-04.4`).
- **구 Python 퇴역(STR-25)**: 죽은 코드 ≈4.6만 줄 삭제 · 구 데스크(9101) 삭제 · 미장 표시 스캔 → 러너 발굴 · 판단 커널(decision bundle·WaitBetter·호가 불균형)·수집기 계산부(일봉 적재·병합·52주·공포탐욕·이벤트/feature/SEC/DART 병합) Rust 이식 후 원본 삭제(원본 출력 fixture 에 비트 고정).
- **대량 JSON → lake(CLEAN)**: 미장 일자별 원장 2,533개(1GB)·국장 669개 퇴역, yfinance 제거, 시장 폭 KR·US Rust(lake features `MKT:*`), core 스크린 → 분석 lake Parquet, desk_sections 143MB JSON → SQLite, data_completeness 재정의(KR 13축·US 12축). 구 파일은 남김(삭제는 대표님 결정).
- **데이터 원천(DAT-24, 관측 전용)**: KIS 관측 다수·DS005·예탁원·VI·US 권리·순위·추정실적 · LuxAlgo 트래커·CFTC COT·SEC FSDS/N-PORT·FINRA 공매도·Cboe·Alpha Vantage·Hoberg-Phillips·Sampoq · KOFIA·예탁원 대차(data.go.kr; NODATA 03/"3" = 빈 답, 일일 한도 429 = 그 자리에서 멈춤).
- **이력 깊이(HIST·DAT-13)**: KR 보드 2010-01-04~ 3,600일(생존편향 없음, 휴장 대조 어긋남 0) · 날짜별 KRX 가격제한폭(±15%/±30%)으로 단절 판정 · 상장폐지 종목 편입 도구 · 미장 원장 이관 829만 행 · US Tiingo 2010~(파리티 게이트) · 기업행위 원장 백필(설명 KR 55.7%·US 30.9%) · 종목 마스터 KR 2,719·US 6,178 + ETP.
- **lake 계보**: 이관 세대가 이어 온 원가 행은 원가로 읽음, gc 가 이관 세대와 직전 세대를 보존, 이관 세대가 없어지면 "모름"(원가로 둔갑 금지).
- **운영 안정**: 러너 정지 원인(15초 전체 quick_check·TRUTH 하루 100만+·receipt 무기한) → 검사 분리·부팅 1회·영수증 보존·TRUTH 갱신 묶음(runtime 14 / execution 7) · 배포 스크립트 2026-10-05(세대를 릴리스에서 읽음).
- **화면**: 차트 축·툴팁·TradingView = KST(미장 22:30~05:00).
- **결함**: env 리더 사본이 줄 끝 주석을 키에 붙임(Tiingo) · 테스트가 실 `data/state` 의 컷오버 표지를 읽어 168건 거부(세션 상태 루트 격리) · 예약작업 `$args` 미전달 9건 재등록.
- **검증**: Rust 워크스페이스 4,752 통과·clippy/fmt 0 · pytest(전수) 실패 3(기준 트리 동일) · vitest 524. 맥북 빌드·테스트 금지(대표님).
- **10-04 오전 — 러너 = STRATEGY 정본**: §7-1 ⑥ 격자(③.42 청산 예측 생산자·입력 = 진입 구조 레벨 동결·KOSPI 레짐·섹터 RS·① 연속 관측, ⑥.5 피라미딩 KR — 진입 동급 게이트·틱 단위 현금·종가 단일가 전 회수·1R 상향 stop 틱 올림, 안전 감사 BLOCKER 0) · VI 실시간 원천(`inquire-price` `vi_cls_code` 폴링, 신규 위험 주문 전부 VI 보류, 보호 청산 무관) · 조기청산 ① 선제손절·③ 종가확정 이탈 · 사이징 3축(변동성·레짐·과열) · 참여율 분모(20일 평균 거래대금) · 미장 계획 목표가 전량 청산 — 대조표 `plan/impl/strategy-conformance.md`(92행: 정본 일치 67·이번 구현 7·미정의 7·차이 유지 6).
- **10-04 오전 — 구 Python 최종 정리**: 가동 진입점 정적 import 폐포 기준 미도달 모듈 삭제(이식 끝난 것만) + 태그 edge 측정 Rust 이관(러너 후보 태그 `candidate_tag`, runtime 세대 15, 국장·미장) → 구 스캔·시나리오 그래프 34모듈·테스트 25파일 삭제(≈ −2.9만 줄) · parity 생성기 = 생성 리비전 동결.
- **10-04 오전 — 데이터**: 종목 마스터 KR gen 4(주권 2,719 클래스)·gen 5(보드 2010~ 등장 구간 → 상장폐지 920 포함 968 편입) · 미장 원장 이관 829만 행 · Tiingo 2010~(파리티 대조 = 대조 달~이번 달, 공유 세션 부족은 재시도) · core 스크린 30일 lake · KR 시장 폭 · DART 기업행위 2015~ 완료.

## 2026-09-29 오후 — 러너 판단 경로·안정성·데스크 부하(대표님 "1 진행하고 미완인거는 해결하자")

- **러너 판단**: 파생 M15/M30/H1 을 첫 정상 봉부터 제공(원천 연속 3회 조건이 파생봉에 걸려 KR H1 12:00·US 장 내내 미제공, 6a327a01) · 장중 누적 거래량이 종목별 첫 2분봉 누락(6401a861) · 일봉 재작성 부팅은 따라잡기 전 판정 금지(b088de30) · 레인 신선도를 사실 수신 시각으로(장중 12:15 이후 부팅 시 KR 일봉 종일 미제공 — 13:24~13:58 KR 판단 정지 실측, 098b722e) · 재부팅 뒤 준비 증거 100 ns 시각 역행(bc5cadc9)·거부 사유 원문(337b17af).
- **execd 안정성**: lease keeper 를 claim 즉시 시작(무결성 검사 동안 하트비트 공백) · keeper 갱신 우선권(RenewalTurn, 연속 쓰기 트랜잭션 굶김) · HOST_OPEN_STAGE 로그(e8eaff75·b179b783) — 데스크 가동 중 기동 성공 실측.
- **데스크**: 대기 CPU 21.9 → 2.5 cpu-s/분·워킹셋 1080 → 846 MB(매 틱 최고품질 압축·러너 저널 전수 스캔·설정 재파싱 제거), 5분봉 재열기 3 s → 7~23 ms, 주봉·월봉, 미장 후보 현재가, 자동매매 깔때기·종목별 최신 판정, 은퇴 원천 정리, 390 px(3b6410e7~25334bf1).
- **확인(워커 재구성)**: KR 트리거 0 = 누적 거래대금 하한 50억 미달(최대 6.5억, 규칙 유지) · US 09-28 rvol WEAK(수집 공백 영향) · ACC_HIDDEN_GEM = ACTIVE 이나 discovery 규칙·PROMOTION 생산자·W1 200주 이력 없음(대표님 결정).

## 2026-09-28~29 — 구 데스크 퇴역·구 JSON → lake·데스크 다듬기(대표님 "다 러스트로 옮기고 구 데스크 꺼", "JSON 저장 폐기", "로딩중이면 로딩중이라고")

- **구 데스크 퇴역**: Toss 계좌 reader = Rust `stock-broker-view`(stockctl 감독, 724 MB → 15~19 MB, 동기화 7.3 s → 1~2 s, 24k 영수증 해시 일치 이관) · `stock_desk.py` 는 `--stop` 만(15eed431) · 러너/감시 = 창 없는 실행(conhost --headless).
- **보는 종목 실시간·장외 세션**: UI 수요 lease → 수집기 live_view 캐시 → 실시간 가격·분봉, NXT·프리·애프터 표시(러너 판단은 정규장 유지) · Lightweight Charts · 미장 TradingView 탭 · 종합 전망(패턴·시나리오·단타/스윙/중장기·꿀종목)(eff9903a·1fba3ae8·97e4ca02·ccdcc2af·bb376d9e·e8371a0a) · US REST 호가 시각 = KST(5280eb87) · execd 테이프 방출 512봉/회(f1682b1c).
- **구 JSON → lake**: 심층 분석·점수·DART 원문/요지/응답 캐시·차트 bar set 을 분석 lake 로, 소비자 전수 전환(broker-view 포함)(0c3f5f25~92035766) · 2026-09-29 운영 변환: 7종 검증 전부 not_in_lake 0(deep KR 683·US 144, scores 827, filings 6,177+5,938, charts 21,534+1,808, cache 57,852) · stockcore 휠 교체(venv-desk·venv-dev). 구 폴더(약 6.5 GB) 삭제는 broker-view 새 exe 가동 뒤.
- **데스크 다듬기**: 진행 표시('불러오는 중 · N초'·'생성 중 · 대기 N번째')·서버 사유를 사용자 말로·수급/가격 탭 요약화·최근 값 재사용(60/30 s)·지평 점수 숨김 결함(f7b547ff~a652e79e) · health 폴더 sla.json 을 서비스로 읽던 결함(fdee1207).
- **데이터 작업**: `read_env_file` 줄 끝 주석 처리 — DART 키에 주석이 붙어 status 100, 지분 공시·꿀종목 입력 KR 이 09-27부터 전부 실패(c889424e, 재실행 KR 지분 1,977행) · core_screen KR·섹터 ETF 작업에 env 인자 누락 → 추가(섹터 ETF 11펀드) · KRX 일봉은 다음 날 아침 발행 → KR 1단 분석 07:50·core_screen 08:05 실행 추가.
- **대표님 결정 반영(2026-09-29 오전)**: execd 송신함 확인 행 7일 보존·시간당 2,000행 단위 정리(f409e6be) · 재시작 예산 = 10분 정상 가동 시 반환(b723c042, deploy.toml `restart_reset_after_ms`) + 감시기 = 한도 소진 FAILED 5분 뒤 재기동, 6시간 2회(stack-watchdog.ps1) · 미장 수집기 R(데이마켓) 구독 제외 → 호가 포함 20종목(69325717, 국장 NXT 는 이미 제외 상태) · SEC User-Agent = 사용자 환경변수 + 429/503 백오프 재시도(7ba7e920) → 미장 지분 공시 439행·꿀종목 입력 US 135종목 · KR 아침 일봉 07:30 → 08:15·09:20(KRX 발행이 07:30 이후), 1단 분석 08:30·core_screen 08:40 · 배포 b723c042 10:25 SERVING. 장외 세션 스캔 미반영·지평 임계 10점·로고 현행 유지.

## 2026-09-27 밤~28 새벽 — 컷오버 실행·데스크 1차 재구성(대표님 "정보 무지성 나열 말고 목적에 맞게", "전 종목 분석", "JSON 저장 폐기")

- **컷오버**: 첫 부팅·권한 표지·패키지 활성 → Shadow 기동 실패 3건 수정 = writer lease keeper 스레드·파이프 흐름 제어(42945ad7)·공통 진실 sweep 1회/시각(ed8239e5) · execd 정상 종료 = 가상 장부 대사·재통지 ack 대기 제외·로그 요약(1d48ba80, stop 361 s→3.7 s) · 대사 범위 = 활성 집합+요청형·반복 MATCHED 무복제(03fe3634) · 일봉 피드 유니버스 필터(1916fa9d, KR 밖 34종목 진술 578건 차단) · 예약작업 봉인 대신 `STOCK Rust runner` 관리자 실행(대표님 결정) · 데스크 킬 켜기/해제/재개 실측.
- **데스크 1차**: 종목분석 = 결론 먼저 요약·지표 판정(metric_evaluations.v1)·차트 겹침/hover/분봉·공시 묶음(6213d670) · 후보 = 6칸 목록·드롭다운 필터·정보 카드(왜 후보·시나리오·유형별 핵심 레벨)·요청형 S04 시나리오 계약(727df5e7·a6970018) · 원시값 덤프 제거·시장 폭 가공·계좌 시장별 곡선·health 구 봇 경로 분리(b1dec12b).
- **데이터**: 미장 일봉 백필 도구(a752e22a)·SEC cik 문자열 결함(b5b1dd08)·분봉 lake M1(1231132f) · 국장 기술지표 누락 배선(f5fd166d, 662건 재적용) · 요청형 종목분석(SQLite 큐·1분 작업, bcf1f159·8cc9369f).
- **원칙**: 전역 PRINCIPLES §1 성능 우선·대량 JSON 저장 금지(대표님).

## 2026-09-27 — 생산자·배선 캠페인(대표님 "생산자 싹 코드 새로 만들고 연결할거 연결하고 …")

- **데이터 생산자 분리(P1)**: 구 분석 워커·러너 안의 데스크 원천 생산자를 매매 권한 없는 독립 작업으로(`scripts/ops/data_jobs/*`, 저장소 밖 venv) — 표면 export 가 은퇴 모듈을 적재 시점에 import 해 컷오버 뒤 죽던 결함 수정, 국장 스캔 export 은퇴(러너 발굴로), 미장 스캔은 표시 전용 유지(7687ffb9).
- **브리핑(P2)**: 통합·국장·미장 × 장전·장중·장마감 각각 그 시장 사실로 쓰는 세션 브리핑(문단마다 사실 인용, LLM 불가 = 공백·템플릿 0)(39c55468).
- **러너 표시 사실(P3)**: 현재가 마크(호가 mid·S1·D1)·평가 손익·진입까지 거리·52주 위치·계좌 평가 NAV·승률/평균 R/PF/MDD·미진입 사후 결과(10거래일)·heartbeat·실행 모드 — runtime.sqlite 세대 10(2a24edc8·ddfd0925).
- **해설(P4)**: 공시(DART·SEC)·뉴스 본문·캘린더·인물 원문 다이제스트, 중요도 = 선언 규칙표, 방향 라벨 = Ollaya 분류(≥0.70) "AI 분류 — 매매 판단 아님", 생성형 = Ollama 필요 시 적재·즉시 해제·기계 단위 잠금(f14760d9·8516ce5e·4b8c3693).
- **참조 데이터(P5)**: 종목 사전(양 시장)·국장 섹터 ETF·국장 투자자 수급(미장 = 원천 없음 정직 표기, FINRA 공매도 축 별도)·지평 점수/슬리브 저장형·KR core 스크린·태그 edge·시가 갭 데이터(모델 없음)(ef30fc88·3b64fe6c).
- **연결 누락(P6)**·**화면 개편(U9: 테이프=지수만·주의 표식 압축·홍보 문구 삭제·접기 아이콘·브리핑 봇 블록→보유/손익·수급 국장 전용·일정 달력 점·팝업 한글화)**·**관계망 재설계(U10: 섹터→분야→종목·상대강도 20/60·KR↔US 대응 71쌍·클릭=선택)**·**ACC 입력·지분(P7)**·**시장 폭/주가 강도(P8: KRX 전 종목 520거래일 백필 + 52주 신고/신저·상승/하락 거래량, 공탐 3.0.0)**.
- **ACC 규칙 확정(대표님 2026-09-27)**: 차트 = legacy trend_template · 분할매수 주 1회 · 논지 무효 = 금지 목록 ∨ ①/③ 불충족 · 미진입 사후 결과 10거래일(STRATEGY 반영, 213130c5·d91991b4·48224c35). ACC 는 PROMOTION 생산자·ACC 발견/시나리오·ACCUMULATE 관리가 없어 여전히 진입 불가(정직 DATA_NOT_READY).
- **컷오버 차단 결함 2건 발견·수정**: 첫 부팅이 당일 커밋된 과거 일봉을 버리던 러너 규칙(1ec72258 — 그대로면 월요일 국장 일봉 0) · KRX 무거래·시간외 전용 행 거부(58315c17·780418d3·7b5dbc96) · CNN 공탐 결측이 0 으로(afc89dcd).
- **운영**: 예약작업 44개(일봉·데이터·브리핑·해설·참조·지분·ACC) · Ollaya 0.7.2 설치(로그온 자동) · 통합 검증(Windows 전용 target) Rust 4,144 통과·clippy 0·fmt · pytest 325 · vitest 341 · 배포 리허설(09-28 07:30 기준) KR 2,754/2,600 · US 133/120 · KOSPI·SPY 260.

## 2026-09-26 — 주말 캠페인: GPT 감사 대조·KR/US 동일 깊이·Shadow 컷오버 준비(대표님 "주말동안 코드작업·UI 배선 마무리, 월요일 국장부터 실가동")

- **GPT 감사 대조**: GPT-AUTO-CHECK 0001~0079(두 인박스 사본, 같은 번호 다른 문서 다수) + 요청서 전수를 HEAD 91bd8cd7 코드와 정적 대조 → 미해결 약 45건(실데이터 경로 21 · 릴리스 증거 9 · 전략 3 · 위생) 을 워커 7명에 배분, 아래 커밋으로 종결. 남은 것 = 아래 '잔여'.
- **실데이터 경로(W1)**: 수신 순서 재생·tail·수신 시각별 판단·세대 1개 읽기·격리/초과 세대 거부(08c94068) · D1 coverage(행/NO_TRADE/MISSING/미수집)·NO_TRADE 신선도·시장별 가격 스케일 KR 0/US 4(4d6393b4) · canonical 현지 날짜·고아 정정 거부·중복 이벤트 접기(1a2646c5) · execd 봉 스케일(6f20a668).
- **수집·감독(W2)**: stock-stream = stockctl 감독 상주, KR·US 세션 창을 boot 달력에서 자동 전환, 러너 HOT 수요(`hot_demand.v1.json`) 추종·KIS ack 뒤에만 보유·US 1호가 HDFSASP0 → `quotes.v1`(567de503) · `stockctl health` = 전 자식 serving 일 때만 green·자발 정지 자식 오탐 fault 제거(e1fa9b75).
- **US 이식(W3)**: 한 S04 엔진으로 US `SESSION.ACTIVITY`(하한 10,000,000 USD = legacy `US_SCAN_MIN_ADV_USD`)·시나리오 팩토리·한 배포 KR+US 계좌/venue/세션·US would-submit(TTTT1002U/1006U, 실전송 0)(7c8232cb).
- **일봉 수집(W4)**: 정정 = revision+1·무거래/결측 표기·US KIS 일봉(시세 전용 키)·US 유니버스 135·원시 티커 id·`scripts/ops/ingest_daily.py`(15211c0e·afdbf685) · 벤치마크 KOSPI/SPY 일봉(cea7ffec) · 벤치마크 이력 자기 복구(dc0b38d9).
- **데스크(W5)**: `plan/UI.md` §16 러너 조회 모델 계약 · `stock-surface` RUNTIME 원천(읽기 전용) · 자동매매 국장/미장 Z1–Z8·P-02~05·P-10·계좌(Shadow 장부)·시스템(517b94d9·52099ec3).
- **릴리스·lake(W6)**: lake 보존 fail-closed(cdafce3e) · PLATFORM-100 검사별 증거·요구 그래프 IN 매핑(c20c6c16) · 1st-party 해시(95dcc466) · 롤백 증거 순서/reconcile/READY(dc35ffcc) · IPC 재생 seq(91058c23) · git id·stale 검사별(e16a586c) · Python 3.12 고정(c3d64715).
- **ACC(W7)**: 정본 ACC 컴파일·`BENCHMARK.MA50_MA200` 생산자·따옴표 guard, 생산자 없는 ACCUMULATE 입력 4종은 NOT_READY(c3f7ce28 외 2).
- **배포(W8)**: `stockctl deploy init` = 운영자 파일 하나 → boot/shadow_config/host_deployment/stockctl 2종/US venue 맵 + 실 로더 재적재 + 러너 부팅 리허설(c33a1d90) · stock-migrate 장중 스냅샷 제외 + `--supersede`(592f52c4).
- **데스크 단계 3~7(U3~U7, 저녁)**: 종목분석 9탭·P-01·P-06·D1 월 인덱스 캐시(§19, df9835ad·939b3828 — release 워밍 뒤 p95 2.4 ms·최악 콜드 29.5 ms) · 시장 후보 3서브탭·P-09·가상 스크롤(§17, f3ac4887·36c824f3) · 포트폴리오·복기·검증 + Shadow 장부를 계좌에서 포트폴리오로 이동(대표님 결정, §18, 673de8d5 외) · 계좌 = Toss 실계좌·시스템 데이터/로그·`/api/v1/stack/health`(§20, a0420965·9aafb809) · 지도·자료실 4서브탭·연결 노드만 강조(#13, §21, c2e44dda). 검증 = surface 테스트 전 파일·lib 118 통과 · desk check 0/0·vitest 257·build · 실데이터 스모크(9121 임시, 경로 전부 200, 스택 health 503 = 스택 미기동). 커맨더센터 배선안(스택 켜기/끄기·9120·구 데스크 읽기 전용·Rust kill 표시) 준비 — 컷오버 8단계 뒤 적용.
- **단계 8 운영 명령 + 러너 제어 계약(09-26 밤~27, 대표님 승인)**: 데스크 P-11 = 사유 필수 2단 모달 + 밀어서 확인(끝까지 밀기·Enter 1.2 s, 서버 영수증만 따라감) · 명칭표(신규 진입 일시정지/재개 · 긴급 차단(킬) 켜기/해제 · 장부 대사 요청 · 봇 정상 종료(DRAIN) · 봇 종료(STOP)) · POST 경로 = 같은 출처·토큰·JSON·peer 프로세스 SID = 운영자 SID·사유 fsync 기록·stock-human 한 번 실행 위임(§22) · 러너 = 두 계좌 파이프·제어 기록 부재 = 킬 꺼짐(판독불가 = 켜짐)·KILL_RELEASE/RESUME_NEW_RISK 수동(현재 revision, stale 통과 없음)·stock-human 복구가 명령 하나에 막히지 않음(577ef471·5247c64e·13f70b4a 외). 독립 검수 2회(safety-auditor) — 결함 전부 수정, '같은 계정 프로세스의 해제 가능'은 대표님 수용("나만 쓸거야"). 커맨더센터 = 중요 버튼 밀기/1.2 s 누르기·`critical` 필드(control 작업트리, 재빌드·재기동은 컷오버 때). 미검증 = 실 stock-human 기동 경로(컷오버 때 킬→해제 1회 실측).
- **lead**: 지침 통합 커밋(8696bf2e) · 컷오버 뒤 데스크 부팅이 분석 워커·legacy 러너 미기동 + 바깥 인터프리터(e209f456·084b515d) · execd 신원 요구 = 자격증명 보유 시만(대표님 결정, 18229ed7) · packages 테스트 Windows 파일명(a2b1b71c).
- **운영(대표님 승인 운영 단계)**: lake D1 적재 KR 1,066종목 722,442행 · US 135종목(장중 스냅샷 49행 제외 → 2026-08·09 세대 2) · 예약작업 `\STOCK\` 일봉 수집 4개(KR 18:30·07:30, US 07:00·08:00 `--catch-up 40`) · 저장소 밖 venv `C:\stockenv-desk`.
- **검증(최종 1회)**: 맥 cargo 워크스페이스 164 바이너리 실패 0 + stock-host 비프로세스 31종 실패 0 · clippy = 맥 cfg 스텁 7건 · fmt clean · Windows stock-host lib 103·cutover 15·deploy 4·service 34·stockctl 22 통과 · pytest 영향 479 통과. 교차 모델 검수 = 미실행(대표님 09-25 지침: 중간 검수 금지).
- **잔여**: ACC 입력 4종 생산자(재무·수급·트랜치·논지 무효) · L13 repro capsule 축 정의 · PressureGate 임계(IN-0044) · R7 커널 롤백 전체 아티팩트 · IN→check 매핑 검토 · 캔들 현재가·미실현 손익 등 화면 백엔드 gap(§16) · KIS 실응답 실측(HDFSASP0 배치·AMS SPY·KRX 발행 시각).

## 2026-09-25 — KOSPI 공포·탐욕 7지표 실데이터(DAT-22, d2)

- **2.0.0(0a7d4ed2·8371deb7)**: KRX 옵션 일별 → KOSPI200 정규장 풋/콜 · KRX 유가증권 일별 → 종가 기준 KOSPI 상승·하락 종목 수(09-23 311/548 = KIS 와 같음) · 725거래일 채움(2023-10-04~) · 일별 창 규칙(창 250 을 덮는 이력 + 표본 225) · 늦는 일별 원자료 대기 · 파티션별 계보 · 표면은 같은 순간 높은 판본.
- **2.1.0(이 커밋)**: 정크본드 금리 = 한국은행 ECOS 시장금리 일별(817Y002 — KIS 금리 종합은 같은 날짜 값이 달라 제거) 800거래일 채움 · 대기 판정을 원자료로 · KRX 시작 전 거래일은 일별 행을 쓰지 않음. 09-23 일별 57.7(7지표: 모멘텀 13.8 · 주가 강도 64.5 · 시장 폭 36.2 · 풋/콜 83.4 · 변동성 91.0 · 정크본드 77.6 · 안전자산 37.4), 1년 백분위 46.2 — 데스크 게이지·팝오버 확인.
- 검증: 맥 전체 pytest 20,040 통과(8371deb7) · Rust 워크스페이스·표면 테스트·clippy·fmt(0a7d4ed2) · 영향 테스트 55 통과(이 커밋) · 성능 게이트 88/88. 잔여 = `plan/DAT.md` DAT-22(스케줄 등록 · 첫 장 실측 · 발행 시각).

## 2026-09-24~25 — Shadow 러너 3차 wave 2~3: 부품·조립·배선 완료(대표님 "권장대로 … 남은 계획 전부")

- **부품(S-6·S-7·S-8·S-9)**: stock-position 진입 lot·청산 장부(190f2d90) · runtime.sqlite 세대 9(d2f305f7) · decision tape = link log + why_not 9번째 `THESIS_INVALIDATED`(bdbe0a52, STRATEGY §11·§16) · SLA v3·알림 v2·SNTP 중앙값(1e341c3e) · 전략 문법 닫힘·정책 호환표·후보 주문 전이(f18fb8f4) · 데이터 lane·스캔 tape 링크·feed liveness(015b30e5) · 체결 모델 `realistic_fill.v2`·보호 청산 preflight 예외·`commit_tick` seam(2a60f297) · 계획 생산자 `plan.rs`(1af6614b) · 관리 tick `manage.rs`(429aefc4, lot 단위 실패 격리) · 테스트 플레이크 2(fe66a6e7).
- **S-4b 생산자**: 장중 누적·세션 시간 시계·RVOL·돌파 기하(879a5c23) · 레지스트리·팩토리 `SWING_SCENARIO_FACTORY_V1`·Family v0·`evaluate_aged`(e19d29ab) · 발견 정책 `discovery.policy_ref`(bb118b8f) · 돌파 검출기·key levels(ecfbff83) · 정본 S04 컴파일(fb53faf0; guard 실행형·target NONE·warmup/staleness = 생산자 창·정규장 시간).
- **조립·배선**: execd 드라이버·lake 시장 feed(88e1bd45) · 섀도우 계좌 장부·lot 단위 preflight check 12·세 arm 종료 시 기록(d85bab50) · 러너 `composition::runner` + 일봉 소스·파생 사실·발견 플래너(ee599045) · 호가 lake `quotes.v1`·`LakeQuotes`(d91a55da) · `--shadow-config` 로 runtime·execd 가동 배선(d85de102) · 장중 S1 tail·거래소 호가(f9f9bee2) · stockctl packages(0a998d71) · LIVE-1 KIS would-submit payload 현행화(855d302a, 실전송 0).
- **검수**: 2026-09-24 22시 전까지 슬라이스별 opus 독립 감사(S-6·S-7·seam·packages 등, 채택 결함 전부 반영) → 대표님 지침 개정(2026-09-24: DEV = 영향 테스트 + lead diff, 마일스톤 고위험 = Codex + Muse Spark xhigh 1회) 이후 DEV 확인만. 마일스톤 교차 검수 = Codex `attempted-unavailable`(로컬 릴레이 17841 거부) · Muse Spark 1분 만에 저메모리로 중단 — 미실행.
- **맥 회귀(f9f9bee2)**: cargo 워크스페이스 실패 = stock-host `cutover` 9·`process_service` 9(Windows 전용 프로세스 테스트, 맥 환경 — 손대지 않은 HEAD 동일) · 그 외 0 · clippy = 기존 cfg(not windows) 7건 · fmt clean · pytest 전수 실패 1 = `tests/unit/test_refresh_desk_market_data.py::test_blank_axis_result_does_not_look_freshly_updated`(sqlite "unable to open database file", 파일 단독 실행 37 통과, 맥 `ulimit -n` 256 — 이번 세션 Python 변경 0, 범위 밖).

## 2026-09-24 — Shadow 러너 3차 S-4a Candidate/Scenario/Entry 커널 + 스캔 조립(대표님 '권장대로 진행하고 마무리까지')

- **S-4 재브리핑(2026-09-23)**: 원설계 전제가 실물과 달랐다(정본 S04 는 컴파일 단계 결정론 거부 · lake replay 는 S1 파티션만·BarStore 는 D1/W1 거부 · 발견 술어·시나리오 팩토리·Family 분류기 Rust 부재) → S-4a(커널 + 조립, 신호·좌표·Family 는 주입) / S-4b(생산자, E 뒤) 분할 + 결정 6건 권장 → 대표님 '권장대로'.
- **S-4a(bd7a144c)**: `stock_strategy::lifecycle`(`CandidateRegistry`·`on_candidate_ready`·`step_entry`, `LifecycleError` 24 코드, 순수) + `stock_host::composition::scan`(`ScanRuntime`: 패키지 상태·`CapabilityGate` 필수 capability·Family 게이트·TTL·why_not dedupe·§15 4종 `NoTradeRecord`/`EntryIntentDraft`(DecisionStep 전치부·PositionPin)/`CandidateClosed`·read set 증거·결정 표식·seq 규칙·`on_timer`·`on_views`·snapshot/restore). 골든 26 + 24(+lib 5); 맥 stock-strategy 213·stock-host 비프로세스 대상 전부 통과·clippy 새 파일 0·fmt clean·돌연변이 8/8 검출. 검수 = code-reviewer(opus) S1 3·S2 6·S3 7 → 17 항목 처리, codex 핑 무응답(cross-model 미실행). 결정 ①~⑥·lead 채택 7·잔여(S-4b) = `plan/S8.md` S8 C.
- **맥 전체 회귀(bd7a144c)**: cargo `--workspace --exclude stock-host` 실패 = `golden_ipc_persistence` 2건(플레이크: `Scratch::new` pid+nanos 파일명, 재실행·직렬 통과) · stock-host lib 1건(`SystemRoot` 전제, 비-Windows) — 둘 다 범위 밖 기존 테스트, 미수정 · clippy ws 0 · fmt clean · pytest 전수 19,984 passed·16 skipped·실패 0(6분 22초, 실 `data/` 쓰기 0).

## 2026-09-23 — 데스크 단계 0 · 훅 인터프리터 · 테스트 맥 이전(d2)

- **데스크 단계 0(61dc833a·567e6daa)**: `plan/UI.md` §14 계약 — Rust `stock-surface serve --repo-root`(읽기 전용 legacy 임포터 → health·safety·index-strip·검색·사전 + `/ws/v1`, 127.0.0.1·GET 전용, 약한 ETag·br/gzip 사전 압축, WS 큐 64) · `ui/desk` Svelte 5 + TS 셸(스플래시·상단 바·주의 띠·레일·오버레이, 7페이지 31서브탭 자리) · RewampUI 3종(부제 해독·테이프 속도 결합·검색 캡슐) · `scripts/perf-gate.mjs`(§11 예산, `switch-background-v1`). 맥 실데이터 게이트 1440/390 88/88, Rust 대상 70·워크스페이스 2,810·UI 69·Python 472 통과, 독립 검수 opus(서버 S1 1·S2 6, 화면 S1 3·S2 11 반영; codex 중계 불통). 잔여 = `plan/UI.md` §13.
- **훅 인터프리터(2f73bb59)**: 프로젝트 훅 `python3` = Python 설치 관리자 스토어 별칭이 가끔 끝나지 않아 워커 3명이 4시간 멈췄다 → `"${STOCKBOT_HOOK_PY:-python3}"` + PC 전용 `.claude/settings.local.json`(Windows = Python 3.12). 수정 뒤 별칭 프로세스 0.
- **레거시 러너·분석 워커 정지(대표님 승인, 18:34)**: STATUS 의 "정지 유지"와 달리 09-22 20:22부터 가동 중이었다(러너 CPU 누적 14.5시간·1.1GB). 되살리는 예약 작업 없음.
- **테스트 맥 이전(대표님 지시)**: 작업별 트리 `~/orca/stockbot-v3-d2`(target APFS 복제) + `~/orca/stockbot-v3-d2-logs/{run.sh,apply_sync.sh}`, 변경 파일만 tar 동기화 · 맥 Chrome for Testing 154 설치(대표님 승인).

## 2026-09-23 — 디스크 회수 · Rust incremental off · 맥 회귀 러너(대표님 승인 A·B·근본 해결)

- **디스크 회수**: C: 여유 17.9GB → 160GB. `rust/target` 136.2GB(`incremental` 66.9·`deps` 65.8) `cargo clean` · 워크트리 `wt_fault_soak`(f2498385 = `refs/archive/wt_fault_soak` 보존)·`.claude/worktrees` 2(docs 커밋 = `refs/archive/claude-wt-docs-*`) 제거 · 고아 트리 `C:\pt\wt_lake_pins`·`wt_legacy_retire`(유일 파일 0, 코드는 루트 이력에 존재) · `C:\pt\_pt_*` 51 · GPT 트리 `target-*` 감사 사본 12 · 종료 세션 스크래치 18. GPT 트리 소스(V108 데스크 후보, 커밋 12 + 미커밋 UI 17 = 루트 미반영)와 UI 워크트리 4개는 보존. Ollama 모델 삭제 0(전부 stockbot·crypto·coupangwings 사용, `aibrain:latest` 는 `qwen3.5:9b` 와 blob 공유).
- **incremental off(aa4d84c5)**: `[profile.dev]`·`[profile.test]` `incremental = false` — 러너·감사에 `CARGO_INCREMENTAL` 환경 변수 불필요. 크기 증가 실측은 `plan/S8.md` 잔여.
- **맥 회귀 러너**: `DEVELOPMENT.md` §맥 회귀 러너(클론·env·Windows 전용 검증 목록). 기준선 결과는 STATUS 커서.
- **컷오버 런북 3단계 봉인(대표님 관리자 콘솔, 18:12)**: `stockctl legacy-attest data\state` → `data/state/legacy_attestation.v1.json`(`legacy_attestation.v1`, Task Scheduler 저장소 295 정의, 마커 0, exit 0). 이제 `stockctl start` 의 `legacy_scan_incomplete` 는 이 봉인과의 집합 대조로 판정된다(재봉인 = 정의 변경·마커 변경·다른 호스트).
- **Shadow 러너 3차 S-3 표현식 VM(7c2ca73d)**: `stock-strategy::eval` — 닫힌 최소 문법·`inputs::bind` 재판정·`Fixed` 정수 비교·Kleene 3값·`evaluate_entry` 27행·entry 단위 타입 통일·`bindings()`. 골든 26, 맥 crate 187 통과·clippy 0·fmt clean. 검수 = code-reviewer(opus) 채택 7 반영(codex 불통). 잔여·SPEC_CONFLICT = `plan/S8.md` S8 C. 후속 정리 = `uv cache clean` 16.9GB(C: 여유 165GB) · 맥 `marketdata` 복사 · momentum 회귀 락 허용오차(9713122e).
- **테스트가 실 `data/` 를 쓰던 결함 봉합(44aea104·cda8e8a8)**: 주문 런타임이 업종 마스터·밸류·OHLCV 캐시 경로에 자기 state 디렉터리를 넘기지 않아 `data/state/kis_*_master.json` 이 CWD 상대 기본값(= 실 저장소)으로 쓰였다 → `order_loop.py` 가 `build_sector_rs_lookup_for_session(state_dir=runtime.partition.state_dir)` 를 넘기고 `live_providers` 4함수가 `state_dir` 를 관통. knowledge 루트·관측 디렉터리·미장 유니버스 캐시·spawn 로그를 안 넣던 테스트 9파일 주입. `tests/conftest.py` audit hook 가드 = 실 `data/` 전체(KR·US·knowledge·inbox)의 open 쓰기·mkdir·rename·remove·rmdir·rmtree·sqlite3.connect 거부(fd 상대 호출 제외), 자체 검증 `tests/unit/test_real_data_tripwire.py`. 맥 빈 클론 전수 pytest 재실행 = 실 트리 쓰기 0.
- **플랫폼 이식(046a63d4·cda8e8a8)**: `retention.rs` 조상 판정이 심링크를 따라감(macOS `/var`; unix 골든 추가, 26/26) · aaii fixture `.gitattributes -text` 로 바이트 고정 · `stock-host` 테스트 support 의 named mutex `cfg(windows)` 게이트(맥 `--all-targets` 컴파일 OK, Windows `cargo check -p stock-host --tests` OK). 맥 기준선 2차 = cargo `--exclude stock-host` 실패 0 · pytest 실패 2(플랫폼: momentum 회귀 락 마지막 ulp · `marketdata` 저장소 부재).

## 2026-09-23 — S8 코드 보완 1차 배치(대표님 승인 "전부 승인, 권장대로") · GPT-0056 Resolution 기록(재감사 0059/0062 잔여는 진행 중, UI GO NOT READY)

- **GPT-0056 잔여 P0-6 완결(c858ee23)**: `stockctl legacy-attest`(관리자 1회) 가 Task Scheduler 저장소 전 파일을 `legacy_attestation.v1`(경로·size·mtime·sha256·마커 판정, 호스트 지문·마커 digest 결속, 자기 봉인) 로 봉인하고, 비관리자 스캔은 미판독 파일이 봉인과 동일할 때만 관측 완료로 인정(집합 증가·변경·마커·훼손 = incomplete). `Deployment::inventory` 가 같은 `observe_task_store` 를 호출해 손기동 runtime 의 `complete=true` 구멍 종결. 실측: 폴더 ACL 부여 뒤 296 중 233 판독, 63 = 시스템 작업 자체 DACL.
- **IN-0038 alert 정책(90d43741)**: `AlertPolicy{cooldown, escalation_timeout, storm_budget}` 를 원장 9축에서 유도(스키마 무변경, `admit` 왕복 정확) — 쿨다운은 전달만 억제하고 count 누적, 지속 재발은 severity 사다리로 단조 승격, storm 초과는 `alert.storm` 요약 1행(원 행 보존). 호스트 임시 쿨다운 제거. 상수 3종 `[U]` 미측정.
- **lake_pins 생산자 영속(f03532a2)**: runtime.sqlite 세대 **8** `trial_registry`/`trial_lake_pin`/`repro_capsules`(append-only, 핀은 선언 세대에서만) + `stock_domain::sqlite::research` writer/exporter + `stockcore.lake_pin_authority` → `run_partition_gc(--pin-authority-db)`; fixture 는 골든 입력으로만. 잔여 = 연구 실행의 `record_trial` 호출 지점.
- **ReleaseBundle 생산 도구(3d351242)**: `release_bundle` bin(git 신원·toolchain·lock 3종·스키마·taxonomy identity; 생산자 없는 축은 운영자 플래그, dirty 거부, 검증 통과 바이트만 기록) + verify_repo 형제 문서 `<report>.release.json`(`verify_repo_release.v1`, overall 무관) → `verify_platform_100` 최초 실행(FAIL·전 항목 NOT_RUN = 정상 baseline). 확정 사실: `uv.lock` 부재·`stock-surface` bin 부재.
- **거부 샘플 사유 표면화 + cash 재계산(5f5a59e6)**: `note_host_sample` 이 계약 사유를 `Snapshot.fault` 로 게시(다음 정상 샘플이 자기 코드만 지움, `stockctl health` fallback); `DurableExecution::open` 이 세대<7 runtime 파일을 열 때 계정별 1회 `revalue_account`(revision +1) 로 6→7 과대계상 즉시 복원.
- 회귀 수정: `tests/support/fault_soak.rs` taxonomy `Result` 호출(e7f3b2a0). 문서: OPS-17 ClockHealth 정책·Task Scheduler 관측 현행화, `plan/S8.md` IN-0038·lake_pins 잔여 문구, `rust/README.md` 세대 8·stock-ipc 드리프트 정정.
- 도구: cargo-audit 0.22.2·pip-audit 2.10.1 설치(대표님 승인). cargo audit 실측 = pyo3 0.27.2 권고 2건(RUSTSEC-2026-0176/0177, ≥0.29 수정)·`paste` unmaintained → 결정 대기.

## 2026-09-23 — S8 코드 보완 2차 배치(대표님 "나머지 전부 승인") + GPT 재감사 0058~0064 종결 + Shadow 러너 첫 부품

- **외부 시계 건강(41af5f25, GPT-0058/0059 P0-1)**: `stock-host::clock_sync` RFC 4330 SNTP 클라이언트(std UDP, 거부 코드 15종) → `ClockHealth` 외부 축 `HEALTHY|UNKNOWN|SKEWED|STALE`, 측정 전·편차·노후 = 신규 위험 차단(보호/reconcile/drain/kill 유지), 매니페스트 `clock_sync`(skew 예산 1s `[U]`). 테스트는 루프백 응답기만.
- **레거시 스캔 우회 종결(762522b1, GPT-0059 P0-2)**: `legacy_autostart_dirs` 는 Startup 폴더 위치만 바꾸고 Task 저장소는 항상 관측, `legacy-attest` 는 어떤 설정에서도 봉인.
- **롤백 7단 증거 결속(b544b469, GPT-0059 P1)**: `rollback_step_evidence.v1` 내용 주소 객체가 각 단계의 정본 durable 기록(human 영수증·호환성 재파생·아티팩트·active pointer·supervisor lock·reconcile 관측·health 발행자)을 가리키고 검증기가 재파생 digest 로 대조; 위조 영수증 거부.
- **lake-pin 권위(633e949e, GPT-0062)**: 보존 정책 = 모든 참조 trial 의 capsule 이 복원 증거를 가질 때만 해제, `stock-host::research` 생산 writer + `stockcore.record_trial/record_capsule`, GC 는 `lake_gc_from_authority` 한 트랜잭션(`BEGIN IMMEDIATE`).
- **6→7 복원 원자성(4d72a7f5, GPT-0063 P0-2)**: 마이그레이션 트랜잭션 안 repair 훅(`open_with_wal_repairing`), 크래시 시 이전 세대로 롤백·재시도. **verify_report 타입(b544b469, GPT-0063 P0-1)**: 신규 판정은 `--verify-report` 미전달, `--prior-acceptance` 로만; 실바이너리 상호운용 테스트.
- **Shadow 러너 부품**: `ShadowExecutionAdapter`(e1e605a2) = 첫 실어댑터, 3 arm 동시 체결 시뮬(헤드라인 REALISTIC), KIS order-cash 모양 payload(필드 `[U]`), 결정론 fill id; `BarStore`·`LakeReplaySource`(edfafd64) = 확정봉 이력(registry 유도 용량, PIT-4 보존, 리비전 감사)·고정 세대 replay(가용 시각 순, `IngestClock` 명시). 설계 조사 = 슬라이스 10개·결정 8곳 권장안 채택.
- **승인 결정 집행**: pyo3 0.29.2(b9788069, RUSTSEC-2026-0176/0177 종결) · `uv.lock` + `[tool.uv].environments` 생산 인터프리터 고정(8c0f8354) · stage 7 권고 존재 = FAIL(762522b1, GPT-0064 PASS) · `stock-surface.exe` + proto/package_set 트리 유도 축(39111507; `config_schema_hash` 정본 부재) · mypy 상위 5파일 0건(2c8e4c07, 1,625→1,251) · Toss 폴러 thin(폐포 375→30, import 4.7s→0.5s) + 무키 소비자 + 실프로세스 교체(03af4000) · 프로세스 골든 머신 전역 named mutex(c90681f4).
- 도구·문서: cargo-audit·pip-audit 설치, GPT 0057~0064 Resolution 기록, OPS-17 ClockHealth 정책.

## 2026-09-23 — 결정 전부 집행(대표님 "권장대로 처리 전부") + 세션 마감

- **`bars.v2`(3a5a8412)**: 행 단위 `ingested_at_ns`(파이프라인이 봉 close 를 관측한 `now_ns` = 라이브 `NormalizedFact` 와 동일 시각) — v1 파티션은 v1 로 병합 유지(값 발명 0), 새 파티션 v2, `LakeReplaySource` 는 v2 에서만 `IngestClock::Row`; `arrow.bars` 계약 판본 축, `stockcore.bars_schema_json(schema_version=)`.
- **execd 세대 5(dc7b0a9c)**: `execution_shadow_results` 3 arm append-only 영속(불변식 CHECK·payload FK·market_path digest), `drive` 가 이벤트 인테이크 앞에서 기록, 재drive 바이트 멱등, `ShadowExecutionAdapter::restore`/`HostService::shadow_results` 복원 seam(composition root 배선은 러너 슬라이스).
- **`config_schema_hash` 코드 유래 + surface 감독(0b0ecc5d)**: `stock_runtime::config::current_config_schema_identity()`(구조 투영 sha256, 드리프트 핀) 로 `release_bundle` 운영자 축 폐기; `stockctl` 이 runtime→execd→surface 순 기동·역순 정지, surface health = STARTING(READY 미선언) 정직 표시.
- **Toss 원장 actor(3bfd07ad)**: 원장 행이 실제 작성 프로세스(`toss-snapshot-consumer`)를 기록, 과거 행 읽기 호환; 가동 소비자 재기동.
- **문서 결정 집행**: STRATEGY §11 why_not = IMP-70 §15 8종(§16 감사 기록: self-reviewed, 라벨 계약) · §1 자본 예약 terminal `EXPIRED` · §14 `PENDING_CANCEL → CANCELLED|REJECTED`, `execution_semantics` 1.0.0 유지 · ARCHITECTURE §7 LLM 한 규칙(GPT-0011 ⓐ) · plan/S8 PositionPin 값 철자 `strategy_id`. `HUMAN_SCHEMA_VERSION` 은 이미 3, `stock-ipc` crate 실재 → 이월 결정 종결.

## 2026-09-22 — S8 WIP 통합(Astra 워크트리 4개 병합) + 95단 cold boot + OPS-15 생산자

- **S8 D 실행 영속 조합(8d0e2fc7)**: `stock-host/execution`(런타임 자본 예약·intent 핸드오프·execd persist-before-adapter·fill/lot 소비자·reconcile truth) + `execution_chain/runtime_execution/execd_execution.sql`; IMP-40 acceptance 골든 11(`tests/execution_persistence.rs`, 6adfd784) — 봉인 주문 재진술이 execd 를 fence 하던 결함 수정.
- **S8 F HumanCommand 원자 적용(3ebd5ab3)**: `stock-runtime::human` 순수 계약 + `stock-host` 원자 영수증/kill/계정 컨트롤(`human_control.sql`·`runtime_control.sql`), 인증 human pipe + `stock-human` 콘솔, raw 콘솔 RECONCILE 거부. Windows named pipe 재바인드 231 재시도.
- **S8 E provider 조합(689cce6c)**: `stock-host/composition`(RuntimeConfig·orchestrator·capability gate) — FSM 은 IMP-50 §10 두 축 유지, `CapabilityStatus.recovering` 부기.
- **S8 H 레거시 권위 은퇴(eae462a8·05c98ee7)**: Python import 가드(RETIRED)·call-site fence(FENCED, AST 완전성 테스트)·`AuthorityProbeError`·루트 로깅 리덕션 필터; Rust `--deployment` 배포 어댑터(`cutover.rs`: rollback 검증·프로세스/자동기동/보유 0 인벤토리 → `select_rust` → `verify_storage` → `select_release`/`observe_host` 주기 관측). safety-auditor 2회(S0·S1 전부 종결).
- **95단 stockctl(7b65ca6f)**: start/health/drain/stop/reconcile/verify-platform-100, OS lock+고아 회수, health atomic 발행, control 마커, 레거시 daemon/autostart 감지 FAIL, 실프로세스 골든 14.
- **OPS-15 생산자(04c2ab6d·7bd1d5b9)**: `stock-runtime::sla`(예산·판정, NOT_MEASURED≠PASS) + `stock-host::observability` sampler(RSS/private commit/handles/threads/cpu/WAL/queue/tick p95·p99) → runtime.sqlite 세대 6 `soak_samples`/`alerts` → `health/sla.json`. 잔여 = 예산 수치·sink·execd 축.
- **경계 골든 복구(08827034)**: stock-runtime 의 stock-execution/provider dev-dep 제거, IMP-90 조합 테스트를 stock-host 로 이관 → stock-execution e2e 16 GREEN.
- **lease 부트스트랩 원자화(b9a50008)**: DDL+lease 한 트랜잭션, 경합 패자 무커밋; sqlite.rs mojibake 복구; stock-host README.
- 워크스페이스 clippy `-D warnings` 0(bc8569fc).
- **대표님 결정 7건 반영(8207b9e9)**: 가드 범위 승인 · 컷오버 runbook(`rust/stock-host/README.md`) · `SlaBudget::v2`(idle 벤치 `docs/research/2026-09-22-sla-idle-baseline/`) · `ObservationScope`(e531f36f) · Task Scheduler 수동+후속 · reaper 세션 한정 · UI 워크트리 차이 분석.
- **GPT 감사 3건 종결**: 0055 OPEN_ORDERS 봉인-부재 시 execd/runtime 진실 갈림(a452df08, 교차 원장 골든) · 0054 호스트명 셸 env 의존 → `GetComputerNameW`(a452df08) · 0052 `stockctl drain/stop` 마커 우회 → 감사된 `HumanCommand DRAIN/STOP` + 감독자 lifecycle 추종(05c3da21).

- **GPT-AUTO-CHECK-0056 최종 pre-UI 감사 P0-1~7·P1-1~4 전부 반영(d18c4b72·513a07bc·00ce6996·57c386dc·1f47ebd5)**: PLATFORM-100 verifier 가 동결 requirement graph(`release/requirement_graph.v1.json` 44행)·`VERIFY_REPO_STEPS` 결속으로 판정(P0-1) · PIT-4 `ingested_at_ns`·`freshness_clock`(runtime-config.v2)·`ConflictResolved` 재생 이벤트(P0-5/P1-2) · runtime.sqlite 세대 7 = `open_positions.state_revision`(단조 트리거, P0-3)·`human_handoff_resolutions` FILL/RECONCILE/EXPIRY(P0-2)·`execution_accounts` 수수료 2열 분리로 cash 이중 차감 제거(P1-1) · wall-clock skew = `ClockHealth` 저하(신규위험만 차단, 보호/reconcile 유지; monotonic 역행만 fence, P0-4) · `sla_report.v2` HOST 축 분리·의미축 NOT_MEASURED(P0-7) · `AlertLedger::admit` 정확 복원(P1-3) · 레거시 스캔 unknown ≠ green + Task Scheduler 저장소 열거 + 레지스트리 종료코드 구분(P0-6) · `host_rollback_receipt.v1` 를 `RollbackPlan` 7단 재생으로 검증(P1-4). hostile 골든 13종 추가, workspace test/clippy/fmt green.

## 2026-09-20 — OWN-10·OWN-11 결정 + 코덱스 아스트라 계획 감사 반영 (문서만)

- **S8 E-1·E-2·E-3 순수 커널 완료(2026-09-21, 사다리 50, a4 세션)**: `rust/stock-lake`(Parquet 원자 커밋·세대 manifest·CAS·파티션 락·recover·compaction/gc·FailPoint 매트릭스, 골든 53) · `rust/stock-feed`(HOT 배분 IN-0065·dedup IN-0053·시퀀스 FSM IN-0022 Conflicted, 골든 52) · `rust/stock-provider`(KIS 프레임·호가 IN-0056·틱→봉 IMP-50 §8·오케스트레이터 IN-0046/0091, 골든 106) · bars Arrow `revision` 열(`927f0692`). lead 사양 3종 + GPT 검수팩(GPT-PROPOSAL-0001) + opus 적대 검수 3회(S0 2·S1 8 채택) 반영. 커밋 `284a0467`·`0008203e`. 네트워크·observe→Parquet 이관·Python provider 이관은 E-4.

- **S8 F/60 휴먼·운영 루프 순수 커널(2026-09-21; IMP-60 §3~§5·§8~§13, STRATEGY §14 Human Decision Ledger)**: 신설 `rust/stock-surface`(HumanCommand intake FSM·위험 증가 5축 게이트·read-model 카드·Human Decision Ledger, 골든 76 → GPT-0021 dispatch TOCTOU·confirm actor 결합·미래 증거 거부 반영 85 → GPT-0018 stale 클래스별 fail-safe(축소 5종 통과 + StaleObserved 기록) 98) + `stock-runtime::{lifecycle,reaper,alert}`(서비스 라이프사이클 Ready 증거·graceful drain 단계열·고아 reaper 3조건·AlertRecord dedup·IncidentFsm Reviewed 게이트, 골든 77). 실행 파일·영속 writer 는 후속.
- **S8 G/70 ReproCapsule 복원 참조(2026-09-21; IN-0098·GPT-0027 P1-2)**: `dataset_restores`(location+sha256)·`retention_may_delete` 게이트·`input_snapshot`/`reproducible()`. 골든 51.
- **S8 G/70 No-Trade 반사실 3종(2026-09-21; STRATEGY §11 377행)**: `Counterfactual{POLICY,CAPITAL,EXECUTION}`·missing_condition·capital_denial·competing_opportunity·order_ref 클래스별 필수/금지·`by_counterfactual`. 골든 46(stock-runtime 450).
- **S8 G/80 DivergenceLedger 영속 표현(2026-09-21; GPT-8c-0012 잔여·8c-0013 조건)**: `DivergenceLedgerRecord`(rule id 동반)·`restore` = 라이브 API 재실행·`shadow_acceptance` §G 게이트. 골든 49(stock-execution 421).
- **S8 D ④-c IPC transport 순수 상태기계(2026-09-21; IN-0052·IMP-60 §7, Astra gpt-6-astra 구현)**: `stock-runtime::ipc::{frame,session,channel}` — length-prefix/version/max/CRC 프레임·half-frame timeout·connection 격리·session/last-acked·reconnect 모호 replay·채널 분리 backpressure. 골든 37(stock-runtime 434). `stock-ipc` crate 이동 = 대표님 결정 ③.
- **S8 G/70 GPT-0026 반영(2026-09-21)**: P0 `Allocation` 복원 위조 = 권위/wire 분리(`AllocationRecord` + `Allocation::verify` 재실행, `input_digest`; **Astra 구현**, 골든 26→44) · P1 No-Trade candidate↔package 결속(W39, 골든 30).
- **S8 G/70 GPT-0019 반영(2026-09-21)**: PromotionEvidence 계보 결속(registry 되읽기·9축 대조·`LineageMismatch`, **Astra 구현** + Fable 통합: 개봉 없는 행 허용) + UncertaintyReport IN-0088 축(median·p10/p90·tail_loss·method_version). 골든 +29(stock-runtime 395).
- **S8 G/70 §8 deterministic capital arbitration(2026-09-21; IMP-70 §8·STRATEGY §1·§6)**: `stock-position::arbitration` — 단일 스냅샷·OrderingKey 정렬·현금/pending/종목/섹터 상한·전액/거부·`allocation_hash`(순열 불변)·원자 Allocation. 골든 26(stock-position 202).
- **S8 G/70 §15 No-Trade memory(2026-09-21; STRATEGY §11 반사실 기억)**: `stock-runtime::no_trade` — 8 reason 정본·Pit4 결정 시각·evidence·forward outcome 1회 부착·append-only 메모리. 골든 28(stock-runtime 367). 어휘 충돌(§11 7종 vs §15 8종) = 대표님 결정.
- **S8 G/70 §14 불확실성·§16 승격 증거·§17 champion/challenger(2026-09-21; STRATEGY §11 Tier·MinBTL·cohort 게이트)**: `stock-runtime::{uncertainty,promotion}` — effective n·CI·DSR·PBO 리포트, PromotionEvidence 재증명 생성자, Tier 1/2·MinBTL 45/7·cohort 게이트, 4관문 PassSet·old champion NoNew. 골든 70(stock-runtime 339). GPT-0022 P0: row 기록 cutoff 권위(`check()`·`CUTOFF_MISMATCH`).
- **S8 G/70 holdout 원장·row availability(2026-09-21; IMP-70 §2·§3, STRATEGY §11, IN-0087, MEA-15)**: `stock-runtime::{holdout,availability}` — 개봉 원장 append-only·4축 버전 각인·Burned 판정·promotion_evidence 게이트, row 5축·cutoff 판정·미성숙 label 거부. 골든 38(stock-runtime 269).
- **S8 G/70 TrialRegistry 실행 identity(2026-09-21; GPT-AUTO-CHECK-0020 P0)**: `ExecutionSpecHash`(실행 축만, 계보 축 제외) 로 `distinct_trials` = N, `variants_tested_total` = 실행별 최대 선언 합; row 원장(`TrialSpecHash` 18축)은 append-only 유지. Astra P2-4 양수 가격 게이트. 골든 47 → 52(stock-runtime 223). GPT-8c-0012 P0-1·P1-2: TrialSpec +4축(label generator/price basis, RNG algorithm/stream partition — hash v2, `LabelSpec` 각인) + ReplayHash/ReproCapsule RNG 2축(`replay_hash.v2`) — stock-runtime 231.
- **S8 G/80 shadow divergence·ShadowTradeResult(2026-09-21; IMP-80 §12·§13, 순수)**: `stock-execution::shadow` — 4축 divergence 분류 + 사유 등록 원장(미설명 = acceptance 잔류), §13 결과 스키마(정수 MFE/MAE·mark-to-market pnl·ideal 승격 불가). 골든 33(stock-execution 405). Astra(codex) 적대 검수 40d0d17b 반영: mark 스케일 불일치 거부·`mae ≤ pnl+fees ≤ mfe` 생성자 불변식·divergence 원장 = `AxisDetail`(축별 값) 단위 사실·`Divergent` 빈 축 거부 — 골든 38(stock-execution 410). GPT-8c-0012 P1-3: excursion 을 주문 수명 전체(시점별 보유 수량)로 — 골든 39(411).
- **S8 G/70 TrialSpec·purge/embargo·label(2026-09-21; IMP-70 §1·§2·§4·§13, 순수)**: `stock-runtime::trial` — immutable TrialSpec 18축·hash·append-only registry(같은 spec 재등록 = trial count 불변)·`PurgeEmbargoSpec`/`purge`(overlap→embargo, 역할 위반 거부)·`LabelOutcome`(ambiguous·censored 3종). 골든 47(stock-runtime 141).
- **S8 D Astra(codex) 적대 검수 P1 4건 반영(2026-09-21; 커밋 f82168f4 대상, GPT-0015 규율)**: BUY `named+unnamed==filled` well-formedness · OrderRecord wire producer 축 강제 · terminal 주문 attribution-only(late fill 귀속 경로) · `counted_fill_ids` 완전 목록(applied 누락 = 모순). position 176·execution 370.
- **S8 D identity 단일 규칙(2026-09-21; GPT-8c-0009 P0-1~4·P1-5·6)**: `counted_fill_ids` = 현재 cumulative 포함 집합(pool 승격만, None = 0, reconcile 은 held 를 settle 하지 않음) · BUY rung `unnamed_filled` 대칭 증인 · 브로커 order id rung ∪ exit 전역 유일 · lot `FillFacts.order_id` · allocator wire producer 축 강제 · reconcile phase 파생. position 173·execution 361.
- **S8 G/80 EXECUTION_SHADOW 체결 모델(2026-09-21; IMP-80 §3~§7, 순수)**: `stock-execution::fill_model` — `MarketPath`·`PrecisionTier`(EXACT 없음)·3 arm(Ideal/Realistic/Stressed, Bouchaud √impact 상수 = stock-data slippage 재사용, queue share 25%·carry 5 point 는 미측정 prior)·TIF/세션 판정·경매가 없으면 거부·정지 중 fill 0·비용 단조. 골든 37.
- **S8 G/70 Golden Decision Tape·Replay hash·ReproCapsule(2026-09-21; IMP-70 §9~§12, 순수)**: `stock-runtime::{tape,replay}` — 인과 순서 강제 8슬롯 step·append-only 단조 tape·causal_hash 체인·§10 5축 compare·IMP-40 §8 terminal accounting·ReplayHash 14축·ReproCapsule·DeterminismVerdict; GPT-0019 P0-2(step 내 링크 OrderingKey 단조)·P1-3(공유 prefix 우선 divergence)·GPT-0016 P0-1(seal 이 보존식 증명)·P0-2(미봉인 = NotComparable) 반영. 골든 49(stock-runtime 94). Tape 생산자 배선은 실행 파일 뒤.
- **S8 D 복구 귀속 두 장부 + unnamed SELL 증인 + FillAllocator wire(2026-09-21; GPT-0012·0013·8c-0008)**: reconcile 이 rung·exit order 모두 해소(완전성 집합 확장, 누락 = RECOVERY_LOCK), `ExitOrder.unnamed_filled`·`pending`·`counted_fill_ids` 로 늦은 named SELL 이중적용 0, restore 에 `Σ outstanding ≤ qty` 공유 게이트, `FillAllocator` serde 재시작. 워크스페이스 1739.
- **S8 D ④-c 순수 어휘: 브로커 부분취소 + exit order 취소 해제(2026-09-21; GPT-8c-0007 P1·0010 잔여)**: execution `ReconcileResolved.observed_cancelled`(누적, 증분만 해제) · position `ExitOrderCancelled`(누적, outstanding 자동 해제) · E2E ⑬. 워크스페이스 1717.
- **S8 D fill 신원 단일 정본 + 주문/소유자 바인딩(2026-09-21; GPT-0008 P0-1·P1-2, 0009 P0, 8c-0007 P0-1·P0-2)**: `stock_position::fill`(6축 facts, 네 원장 공유) · `FillAllocator` 브로커 order 바인딩 · position 같은 fill_id 다른 facts = recovery · `reduce_lot` 소유자 게이트 · `delta==0` identity 반증 거부 · named 수렴 시 정확 notional 복원 · position SELL fill 은 등록된 `ExitOrder` 에만 귀속(GPT-0010 P0). 워크스페이스 1705.
- **S8 A/D `PositionPin` 정본 검증 값(2026-09-21; GPT-8c-0006 P1-3)**: 필드 private + 단일 생성자(hash 64-hex·7축 non-blank), serde 생성자 경유, `differences()` SSOT, 호출자 전수 accessor 치환(형식 불변 — conformance 37 재빌드 없이 통과). stock-domain 204.
- **S8 D 집행 커널 GPT-8c-0006 반영(2026-09-21; P0-1·P0-2·P0-5·P1-4)**: 같은 side `lot_id` 중복 = netting/allocator 거부 · `PositionTruth` 부재 = 전 주문 Deny(escalate) · late-fill `delta > 0` 은 `counted_fill_ids` 신원으로만 판정(잔여 = unattributed, None = IDENTITY_INCOMPLETE) · 조율된 wire 변조는 crate 경계 밖(독립 증인 = execd `fills` 원장) 골든/doc. stock-execution 295.
- **S8 D 포지션 장부 재시작 wire + CancelAck 단일 의미(2026-09-21; GPT-8c-0006 P1-6)**: `PositionState`/`PlannedLadder`/`LadderRung`/`OrderProgress` 검증형 `Deserialize`(형식 불변·생성자 경유), 골든 24; `CancelAck` = 잔량 전량 확인만(두 장부 동일). stock-position 130.
- **S8 D acceptance E2E lifecycle 골든(2026-09-21; IMP-40 §19 12행 + Acceptance 8항목)**: `golden_lifecycle_e2e.rs` 14 — 순수 crate 3개 합성(entry/TP1·partial+cancel·lost ack→reconcile·duplicate fill·restart·kill+resting BUY·protective SELL·package upgrade/disable·capital insufficient·stale·orphan). stock-execution 281.
- **S8 D 집행 커널 late-fill 이중정산 차단(2026-09-21; GPT-AUTO-CHECK-0007 P0)**: reconcile 이 흡수한 unattributed 가 남아 있는 동안의 새 named fill 은 `pending_attribution` 보관 + reconcile 요청, 브로커 cumulative 로 흡수(재귀속만)/새 체결/거부 판정, 전달 순서·재시작 등가. order 골든 76(stock-execution 267).
- **S8 D 집행 커널 구조 봉인(2026-09-21; GPT-AUTO-CHECK-8c-0005 P0-1·2·3)**: netting/attribution 결과 타입 필드 private(생성 = `net_intents`/`allocate_fill` 만, compile_fail doctest 3) · lot 별 `FillLedger` 로 `open_lot`/`reduce_lot` replay 멱등(1=2=100회) · `OrderRecord.unattributed_filled` 영속 증인 + `Σ fills + unattributed == cumulative` 등식(fill row 삭제 wire 거부). 골든 257(stock-execution).
- **S8 D 집행 커널 소유권·reconcile → preflight 게이트 배선(2026-09-21)**: `PositionTruth`(External orphan = 전부 Deny, UNKNOWN_RECONCILED = 보호 폴백만, truth 미제공 = 신규 리스크 Deny) + reconcile 상태 게이트(`RECONCILE_PENDING`), 검사 13. 골든 +33(stock-execution 240).
- **S8 D 집행 커널 provenance 바인딩(2026-09-21; GPT-AUTO-CHECK-8c-0004 P0-1·2)**: `StrategyIntent` 가 `PositionPin` 을 나르고 `OrderIntent::from_broker_order` 는 기여 executed allocation 에서만 pin 을 읽음(자유 `IntentIds` 제거), `open_lot` 은 allocation 의 pin 으로만 lot 을 만들고 8필드 전부 대조. 골든 +13(stock-execution 207).
- **S8 D ④-b SQLite `user_version` 원자 마이그레이션 러너(2026-09-21; GPT-PROPOSAL-8c-0001 §4.3)**: `stock-domain::sqlite::migrate` runtime 1→3·execution 1→2·human 1→2(`HUMAN_SCHEMA_VERSION` 2), BEGIN IMMEDIATE + 트랜잭션 내 재확인 + failure-injection 롤백 골든, `RESERVED` 번역 거부. 골든 14(stock-domain 195).
- **S8 D ④-a 런타임 커널 교정(2026-09-21; GPT-AUTO-CHECK-0017·0006 P0)**: 같은 priority 스케줄 키 = `OrderingKey` 단독(EventId tie-break 제거, 같은 키 두 번째 = Duplicate Ambiguous 거부) · P3 coalesce 는 `source_revision`/OrderingKey 로 최신값만 보존(`stale_dropped`). 골든 45.
- **S8 D 집행 커널 체결 신원 교정(2026-09-21; GPT-AUTO-CHECK-0005 P0)**: `stock-execution::fill::FillLedger` — 같은 `fill_id` 다른 qty/price/fee/side 는 duplicate 가 아니라 Conflict(UnknownRecovery + reconcile 요청, typed Err), order FSM 과 FillAllocator 가 단일 정의 공유. 골든 +17(194).
- **S8 D ④-a 순수 런타임 커널 완료(2026-09-21, 사다리 40)**: `rust/stock-runtime` lib — `EngineEvent` 봉투·bounded priority queue(P0~P2 drop 구조적 0·P3 coalesce+pin·P4 defer·P5 큐 없음)·결정론 스케줄러(starvation 은 계측, P0~P2 추월 없음)·압박 사다리(hysteresis·flush 1회). 골든 37.
- **S8 D ③ 순수 집행 커널 + 정책 구현체 완료(2026-09-21, 사다리 40)**: `rust/stock-execution`(order FSM·idempotency·broker error·preflight 11검사·intent netting 2층 귀속·fill attribution·lot·reconcile 6상태+orphan·bridge, 골든 177, Python `order_reconciler`/`position_ownership` parity 44행) + `stock-position/policies`(STRATEGY §7-1 격자, parity 54, 골든 35) + GPT-AUTO-CHECK-8c-0003 HOLD 3건 수정(부분 귀속 reconcile `retain_locked`·`promote_class`·`CancelAck` 는 `CancelPending` 만). 생성 스크립트 `scripts/parity/`.
- **S8 D ② 순수 포지션 reducer 완료(2026-09-21, 사다리 40; GPT-AUTO-CHECK-8c-0002 P0-1·2·3·P1 + 0002 P0-1·2)**: `rust/stock-position` — `reduce_position` + STRATEGY §7 불변식 7 타입·전이표 강제, kill → `CancelPending`(비-terminal) → `CancelAck` 만 해제, rung 별 `OrderProgress` 보존식, net 수량만으로는 예약 정산 없음, 동시 resting rung 사이징, `Reservation` serde wire+`TryFrom`. 골든 61.
- **S8 D 계약 승격 완료(2026-09-21; GPT-REPLY-8c-0002 결정 1·2)**: `OrderState::PendingCancel`(비-terminal 전이표) · `stock-domain::reservation`(`ReservationClass` 3 × `ReservationSagaState` 11, `UNKNOWN`/`RECOVERY_LOCK` 해제 간선 없음) · `RUNTIME_SCHEMA_VERSION` 3 / `EXECUTION_SCHEMA_VERSION` 2(구 세대 파일 거부 골든) · `ipc_domain` CAPITAL saga 검증 · `contract_items` 42 · `stockcore.enum_item_ids()` 양방향 conformance. stock-domain 골든 181.
- **S8 C activation custody 강화(2026-09-21; GPT-AUTO-CHECK-0003 P0-1·8c-0002 C 잔여)**: `activate`/`rollback_to` 가 CAS 전에 저장 아티팩트 8축 대조(치환 = `Corrupt`, pointer 불변) · raw 삽입 프리미티브 3종 단일 호출자 경계(Rust 골든 + `test_registry_call_boundary.py`). stock-strategy 162.
- **S8 D ① SQLite writer lease 정책 완료(2026-09-21, 사다리 40; 대표님 결정 GPT-0010·GPT-REPLY-8c-0002 ③)**: `LeasePolicy`(TTL 30.000s 유효·>30.000s takeover·heartbeat 5s·busy_timeout)·`LeaseClock` 주입(`SystemTime::now` = `SystemClock` 어댑터 1곳)·ns 컬럼·만료 뒤 renew 거부·시계 역행 거부·`SQLITE_BUSY` ≠ takeover·`lease_health_at` self-fence 권고. 골든 17(stock-domain 168). 잔여 = PID 재사용·러너 집행(러너 층).
- **S8 C 2차 ② 강화 패스(2026-09-21, GPT-PROPOSAL-8c-0001·GPT-AUTO-CHECK-8c-0001 P0 4건)**: rollback = activation(현재 ctx 재검증·RETIRED 게이트) · register 커스터디(`lower` 재실행 바이트 대조) · `activate_cas` 단일 호출자 경계(Python `test_registry_call_boundary.py` + Rust 골든) · `open_positions` 핀 8 컬럼 BEFORE UPDATE 거부 트리거 · execution_semantics 호환 축 · `load_active` Corrupt 거부. stock-strategy 159·stock-domain 151·워크스페이스 910.
- **S8 C 2차 ② Registry/ActiveSet 완료(2026-09-21, 사다리 30)**: `runtime.sqlite` `user_version` 2 = Strategy Registry 5테이블(`package_record` 불변·`package_research_event` append-only·`deployment_set`/`deployment_member` 불변·`active_pointer` 단일행 CAS revision=expected+1) + `sqlite::registry` API(골든 9) · `stock-strategy::registry::store`(`VerifiedPackage`-only `DeploymentSetDraft`, IN-0075 fail-closed, `activate`/`rollback_to`/`load_active` source-bound 재검증, RETIRED 잔여 포지션 게이트; 골든 18) · `contract_items()` crate 합집합(`stock-py`), semantic_abi 54/IMPLEMENTED 44, contract_trace `crate` 필드. 편성 = 조사원 1 + opus W1·W2·W4 + lead 통합. 검증 = cargo test --workspace 795·clippy·fmt·Python 80.
- **S8 C 1차 슬라이스 완료(2026-09-21, 사다리 30)**: `rust/stock-strategy` 전략 컴파일러 — 정본 10단 파이프라인(`compile()`), 단계 소유 오류 44종, builtin 레지스트리(policy 10·capability 39·feature 13), open 4절 opaque passthrough, 정본 fixture S04_SWING_BREAKOUT·ACC_HIDDEN_GEM(정본 guard 유지 → 생산자 부재로 결정론 `UNDECLARED_INPUT` 거부) + 선언 전용 변형 2(같은 문법, RISK_BASED vs TARGET_WEIGHT), 미선언 입력 방화벽(TF 커버리지 + guard 식별자 바인딩 표 `registry/inputs.rs`), reject corpus 42, E2E 11(결정론 hash·주석/키순서 불변·version→fingerprint·좌표→package_hash), Rust stage 2 ≡ JSON Schema 동치 테스트(`jsonschema` 4.26 설치·`pyproject.toml` 선언). golden 102·clippy·fmt. 2차 ① lowering: `proto/stock_strategy.v1.proto` 18 메시지·`lower()`/`compile_and_lower()`/`load_spkg()`(변조 거부)·산출물 4종 결정론·`ir_hash` transport digest(GPT 0007) + source-bound `load_spkg(bytes, ctx)` 재컴파일 대조(GPT 0008 P0 — 재봉인 위조 거부)·`$defs/manifest` 13키 schema 확장 + 산출 fixture 대조(GPT 0009)·golden 130. 편성 = codex astra(W0 골격)·opus W1~W5 병렬·opus 통합(codex 통합 패스는 프로세스 오류로 중단 후 인계) · GPT 감사 0004(명시 핀 `ID@VERSION` expand 결함)·0005(미선언 입력 누수·schema 조임) 반영, 0006 PASS. 대표님 확인 대기 가정 5건 + fixture 파생 수치 = `plan/S8.md` §C.
- **S8 B 봉 계약 잔여(2026-09-21, GPT 0002)**: `ResampleSpec.session_policy` + `SessionContext`(정규장만/옥션 포함/확장장/명시 집합, 정책 밖 봉 방출 전 제외·계수, 스케줄 표 직독) — golden 25(495), `stockcore.resample` 바인딩 갱신, parity 72.
- **S8 B 성능 잔여 처리(2026-09-21)**: `detect_swings` 봉당 ATR 재계산 → `wilder_atr_prefixes` 증분(bit-identical, 참조 구현 전수 대조) — 유니버스 8,500×252 2,222.8 ms → 48.3 ms(46×), 할당 45×↓, golden 487, 벤치 문서 재측정 절 추가.
- **S8 B 순수 커널 완료(IN-0011 B, 사다리 20)**: `rust/stock-data` 21 모듈 — `stockbot/shared/quant`(numeric·risk_metrics·slippage·setup_geometry·trade_attribution·limit_reaper·candidate_grade·risk_sizer) · `market_data`(daily_indicators·resample·market_regime·sector_rs·breadth_internals·factor_momentum·event_windows·data_quality_gate/us_gates·bar_integrity) · `structure`(swings·cluster·level_map·trendline) · `markets/{kr,us}`(tick·cost·calendar·session) 를 의미 변경 없이 이식 + `feature_registry`(IMP-20 §4, min_observations·min_sessions·PIT). 가격·수량·금액 = `Fixed` 정수, f64 = 통계만, 데이터 부족 = `Ok(None)`, 시계·I/O·env 0. golden 21 파일 479 테스트(손계산 + `.venv` Python 실측값 병기, 정수 exact·f64 bit-parity), `stockcore` +38 함수(합 55) + Python 원본↔stockcore parity 40 테스트, 벤치 예제 `kernel_bench`(증거 `docs/research/2026-09-20-s8b-kernel-bench/`). 실측 함정: CPython 3.12 `sum()` = Neumaier · `round()` = banker's · Windows `math.erf` = libm. 편성 = opus 워커 12 + codex astra 1(bar_integrity) + lead(골격·feature_registry·통합) · GPT 감사 인박스 0002(워커 중간 상태) · 0003(`min_sessions` 미강제 · 미래 `available_at` 나이 0) 반영. 매매 판단·사이징 결정·컴파일러 0줄, Python 호출자 무변경(retire 는 H).
- **GPT 최종 종결 감사 IN-0014~0019 반영(기존 계약과 대조, 빠진 것만 배치)**: OPS-18 `verify_repo`/`verify_platform_100`+`platform_acceptance.v1.json`(IN-0014 P0-1·IN-0015) · OPS-19 ReleaseBundle(P0-2) · OPS-20 호스트·보안·포렌식·DR(IN-0019) · LIVE-12 Golden Market Matrix(IN-0016) · MEA-15 연구 유효성·승격 거버넌스(IN-0017, STRATEGY §11 [목표]) · DAT-17 provider 연속성 세부(IN-0018) · S8 C ActiveSet 원자적 activation/rollback + Tier A/B/C 확장 경계(P0-3·P0-7, ARCH §9-1 조건 5 정정) · S8 D backpressure·clock health(P0-4·P0-6, OPS-15·17) · S8 E Parquet atomic commit·schema evolution(P0-5) · ARCH §9-5 종결 증거 SSOT. 스키마 `lake.layout` 드리프트(symbol 순서 잔재) 수리 + `stockcore.bars_partition*`·`lake_constants` 바인딩 + conformance 대조(21 테스트).
- **PLAN 분할(대표님 2026-09-20 "길이 때문에 요약해서 설계 날려먹지 말고 쪼개라")**: 루트 `PLAN.md`(9.4KB) = 큰 그림·종결 게이트·슬라이스·색인, 세부는 `plan/{STR,DAT,MEA,OPS,LIVE,S8}.md`(원문 설계 복원 + 사다리 단계 세부 + 승계 대상). 계획 리더가 `plan/*.md` 를 병합해 읽고(중복 ID = 오류) `DAT-6·7·9` 식 숫자 목록 전개 결함 수리(BP 진행률 과소 집계 원인). 전역 `PROJECT_LAYOUT.md` §1·§2, `workflow.md` §2, `CLAUDE.md` §1 개정. 테스트 +4.
- **IN-0013 플랫폼 종결선 반영 — PLAN 을 유한한 0→100 사다리로 재구성**: §0-1 PLATFORM-100 = SHADOW_COMPLETE + LIVE_READY_DRY 게이트(정의 = ARCH §9: 7 조건·dry-run 범위·E2E 골든 매트릭스 15행·운영 완성 목록) · 열린 ID 전부 레인 태그(`[100·C]` blocker 38 / `[R]` 연구 21 / `[L]` live 승격 2 / `[H]` 구 경로 소멸 11) · BP-2 = Capability readiness · S5 dry-run 분리·LIVE-1~7·10·11 을 100 전으로 · OPS-17 신설 · STRATEGY §11 Shadow 체결 모델 acceptance(3 arm). PLAN 14.3KB.
- **S8 A 도메인·계약 완료(코드 첫 슬라이스, IN-0011 A)**: `rust/` workspace(rust-toolchain 1.97.1, arrow/parquet 58 pin) + `stock-domain`(계약 40 항목: enum 17종·Pit4/OrderingKey/Deadline 정책 행렬·CandidateId 6요소(§3-5:151)+CLOSED/terminal_reason·ScenarioEnvelope 좌표 6축+policy_version+revision kind·CapitalPolicy/CapitalRequest 분리(horizon·점유·노출)·PositionPin owner·Fixed(scale ≤18)/Prob·ABI v1·fingerprint·package hash/PositionPin·Arrow 4(features value_kind)·lake `market/tf/date[/bucket]`·SQLite STRICT DDL 3+writer lease(pid·펜싱 토큰·write_transaction·user_version·execution FULL)·Protobuf IPC 6 + ipc_domain 검증 6, golden 12파일 141 테스트) + `stock-py`(`stockcore` 17 함수) + `strategies/schema` 2종(계약 52 항목, package schema 확정 절 closed) + conformance 27 테스트 + **정본 문장 추적행렬**(`contract_trace.v1.json`: 원문 인용 실재·심볼 실재·golden 실재를 `test_contract_trace.py` 가 강제, IN-0049 초판). 검증 = cargo build/test/clippy -D warnings/fmt · maturin develop · pytest conformance·경계·전체 회귀. 독립 검수 = code-reviewer 21 + codex 13 → 2차 수정(역직렬화 우회 차단·해시 프레이밍·lease·STRICT·proto presence 등), 기각 1(`MarketId::Kr/Us`) · GPT 후속 감사 IN-0012(P0 5·P1 5) 전건 채택 → 3차 수정(파티션·Timeframe 8·CapitalPolicy 분리·ipc_domain·fencing·scale 18·value_kind·durability) + Candidate terminal 계약 · 4차 = lead 정본 전수 대조(STRATEGY §3-5·§4·§14 문장 ↔ 심볼)에서 어긋남 5건(GPT 지적 CandidateId 6요소 포함) 수정 · GPT 감사 인박스 `aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0001`(serde 가 `CapitalRequestBody` 불변식 우회) = `validate()` 를 생성자·wire(`try_from`)·`CapitalRequest::new` 세 경로에 강제 + 같은 부류 전수 조사에서 잔여 1건(빈 `Invalidation.spec`) 봉투 결합 지점에서 차단. 매매 코드 0줄.
- **IN-0011 언어·도구·저장·프로세스·이관 확정안 반영(대표님 결정 5건)**: 저장소 = 언어별 패키지(전역 `PROJECT_LAYOUT.md` §1 개정, 성능 우선 원칙) · OWN-11 순서를 이관 A~H(S8)로 대체(STR-2·20·22 는 Rust 사양으로 흡수) · 패키지 3층 유지(strategy.toml → IR → spkg.pb) · GPU·증분 엔진·Pixi·Redis/Kafka/NATS v1 제외 · 토스 read-only thin. 정본 = ARCH §2·§2-b·§2-c·§3·§6, STRATEGY §3-5·§14·§16, PLAN BP-9·S4·S8·STR, DEVELOPMENT §2, CLAUDE §3. 인테이크 applied.
- **GPT 데이터 handoff 채택 4건(대표님 위임)**: 품질 어휘 6종(`CONFLICTED` 신설) · Provider Registry(조사 8항목·primary/fallback/UNSUPPORTED) · 재무 restatement revision · Options Intelligence v1 = U13 가설 목록(가중 0). Failed Evidence Registry 신설은 기각(trial registry 실패 보존과 중복). 정본 = `STRATEGY.md` §9·§15·§16, `ARCHITECTURE.md` §5·§6, PLAN DAT-11·16·17.
- **S6 ① 데스크 v2 정적 시장 맵 구현**(대표님 지시 "렉 안 먹게 새 언어·도구로"): `stockbot/surface/dashboard/v2/`(Svelte 5·TS·deck.gl 9·Motion, pnpm) → 단일 번들 `templates/v2_desk.html` = `/v2`; `/api/v2/map`(`market_map.v1`, `market_map_reader.py` — KR 2,718 섹터·시총 + US 6,179 거래소 멤버십, US 섹터·시총 `MISSING`). 테스트 `tests/unit/test_market_map_reader.py` 5건. 브라우저 실측(FPS·모션)은 대표님 확인 항목.
- **OWN-10 종결**: KR 계좌·US 계좌 **완전 독립** — 각 러너는 자기 계좌 총액 + 외부 유입(매월 시드 투입)만 파악해 그 안에서 매매, 상대 계좌 잔액 무지, 배분 비율·교차 게이트·환전 분모 없음, 리스크 규칙 동일. 곱수 **5축 확정**(시장 배분 밴드 축 삭제, 이체 API 가능 여부와 무관). 코드 정렬 = STR-2.
- **OWN-11 종결**: 순서 = STR-2·22(규칙 정렬) → DAT-11·12·14·MEA-12(시점·입력·판단 기록·검산) → STR-20 → S7(Strategy Package·Registry·Golden fixture, HOT 스트림은 하위 분리) → S4. 코드 착수 = 시스템 언어·도구 확정 후. S6·DAT-18 첫 범위 = 정적 맵 + 사이드 패널 + 워치리스트 연결.
- GPT 2차·3차 감사 반영(`STRATEGY.md` §16 2줄): 전략 패키지 계약 = Semantic ABI·Capability Manifest·정적 검사 17·lot owner 1·Scenario 불변 revision · §11 Golden Decision Tape·property 13·반사실 3종·Calibration Registry·실험 계보 · §14 Intent Netting·Fill Attribution·Reconciliation FSM·Shadow 2종 · ARCH §5-9 Capability Registry·§7 typed impact·§8 의미 지표·event sourcing · DEVELOPMENT §2 read-after-write 규칙. 3차 §0 "정본 미반영" = HEAD(미커밋) 판독으로 판정, 답신 2건 `research/lab/GPT_FEEDBACK/CLAUDE_REPLY*_2026-09-20.md`. 용량 실측 정정: `observe` 13GB = SEC 세대 중복 5.7GB·DART 캐시 3.7GB·차트 캐시 2.4GB(JSON 스냅샷 아님), 크립토 82GB.
- 아스트라 감사 7건 반영(`STRATEGY.md` §16): HARD_GATE 17종 통일·상관 표시화·ACCUMULATE 사이징 계약(§7-2)·taxonomy PIT 4시각+`approved_at`·결정 스냅샷 보존(ARCH §2-b)·백업 예산 시간당/공유·§11 경로 분위수·성능 목표 측정 조건. PLAN: STR-1 잔여 복구, BP-1·7·10 귀속 갱신, S4·S7 병행 표기.

## 2026-09-19 — Stock Market Brain 골격 합본 + 정답지 v2 정본 반영 (문서만, 코드 무변경)

- 대표님 목표 전환: 기존 매매 규칙 유지 + ddol-XM(DDOL-X M, Rust) 런타임 이관 + 확률 예측 모델 + 섹터→종목 전파 맵(≈8,500). Brain 설계(대표님·GPT, `research/lab/GPT_FEEDBACK/GPT_GOAL/` 34문서) 채택 — 골격·계약은 `[목표]` 태그로 `ARCHITECTURE.md`(§1-1 4루프·§2-b 런타임·§3 Single Writer·§5 8~10·§6 기억/온도·§7 Semantic·§8 관측 신설)·`STRATEGY.md`(§3-5 시장 문법·8 Family·§4 revision·§5-2 상태·§7-2 논지 영향·§9 역할/온도/전파 맵·§11 검증 3층·출력 계약·§12 세션 프로파일·§14 권한 모드·Human 원장·§15 U11~U14)에 이식. `PLAN.md` BP-9·10, S7, STR-20·21·22, DAT-15·16·17, MEA-13·14, OPS-15, LIVE-11 신설.
- 정답지 v2(`stockbotplan.html` e267414e) 정본 확정: 손실 한도 5종 차단·감쇠 → 표시(§8 전면), A계열 20종 중 A8·A9·A13 만 폐지, 곱수 8축 → 5축(시장 배분 밴드는 OWN-10 토스 API 확인 후), 본절 = 구조 우선·0.75R 폴백(0.35R 폐지). 자본 = KR/US 계좌 각자(조건부, OWN-10) — 단일 장부·7:3·합산 NAV·FX 분모 폐기 예정(STR-2 재정의). 감사(`00_MASTER_AUDIT`) 잠금 전 결정 7건 중 5건 닫힘(Scenario 복원·Risk/Capital 독립·HARD 6종·계좌 분리·TTL≠보유상한).
- DDOL-X 연구 폴더에 환경 후보 조사 `00_CORE/research/ENVIRONMENT_CANDIDATES_2026-09-19.md`(M1 = RTX 5070 Ti 12GB·nvcc 없음 실측, 후보/보류/기각 + 실험 9건). GPT 범용 기획안 3건 판정: 채택 8건(전부 문구 계약) · 충돌(손실한도 차단·단일 점수·q=f(p) 사이징·공분산 한도·분산 플랫폼·C++·Julia) 기각.

## 2026-09-16 — OWN-9 결정: US 섀도우 legacy 포지션 전량 정리 청산 (대표님 "전부 청산 승인")

- 구 `US_SHADOW_EQUITY_USD=100k` 기준 보유 9건(gross ≈ $75k)·pending 은 `nav_basis_version` 마이그레이션 첫 정규장 틱에서 실시세로 전량 청산(`ExitReason.NAV_BASIS_MIGRATION`, 사유 각인) — 단일 분모(NAV×0.30/FX) 위에서 gross 캡이 신규 진입을 막지 않게.
- **OPS-11·OPS-12 닫힘**: aaii 고정부 신선도 판정에 `now` 주입(`_FixedContextCache(now=)`) · 데스크 경고 어휘에 `SCENARIO_FROM_EARLIER_BARS` 추가. **테스트 Ollama 가드**: `tests/conftest.py` 세션 autouse 소켓 가드(11434 만 차단, `BaseException` 파생이라 fail-soft `except Exception` 에 삼켜지지 않음) — 실범인 = `test_broker_report_intake` 분류 1턴 `classify_fn` 미주입 3건(gemma4 12b 실적재). `test_llm_boundary` 계약 락.
- 대표님 추가 지시: ① 테스트 스위트는 Ollama 를 호출하지 않는다(소켓 가드) ② 손익분기 arm(0.35R 즉시)은 휩쏘 유발 — "상승 → 풀백 → 반등 확인 시 풀백 저점에 본절" 로직으로 정교화(브리핑 후 STR 로).

## 2026-09-15 — STR-2 잔여(단일 장부 역방향·US 사이징 분모) + DAT-0 데이터 완결성 감사 완료

- **STR-2**: KR 진입 게이트(gross·heat·일손실·DD)에 US 노출 가산(`capital_accounting.read_us_shadow_side`·`compose_shadow_nav_krw(nominal_krw)`·`us_side_overlay_krw` 환산 단일 지점, 패스당 1회 `apply_us_side`·비교 arm 동일 주입) · HWM = (KR KRW, US USD) 쌍 재평가 · US 당일 실현은 세션 정산 후만 동결 · 미확인(판독 실패·FX 부재·장부 소실)은 untrusted → 진입 보류·일손실 판정 skip(해제 아님) · US 사이징 분모 = NAV×0.30/FX(`US_SHADOW_EQUITY_USD` 삭제, 승인 지문에서 equity 제외) · 영속 앵커/HWM `nav_basis_version` 스탬프 + legacy 리셋 에피소드 · FX 판독기 `night_market.usdkrw_quote` 공유(원자 캐시).
- **DAT-0**: 요구 입력표 `market_data/data_requirements.py`(99축, 생산자·소비자 importlib 강제, `always_present` 표시) + 측정기 `learning/measurement/data_completeness.py`(`data_completeness.v1`, (거래일,프로파일) 분모, 사유 5종, 달력 기준 신선도) + `scripts/run_data_completeness.py` → 워커 EOD 16:50 KR·22:00 US · `/api/data_completeness`(OFFLINE/STALE/NOT_FOUND 정직) · `/api/plan` BP-2 `progress.data_gaps`(actionable) → 계획 페이지 렌더. 결손은 DAT-14.
- 검수: safety-auditor(S1 2·S2 5·S3 5) · code-reviewer(S1 1·S2 6·S3 5) 채택분 전부 반영. 기각 6건(순환 참조·EXIT 차단·FX 패스 사망·auto-kill 전파·지문 무검출·조용한 폴백) 근거 확인.

## 2026-09-15 — S3-c 자본·일과·회고 + STR-19 이벤트 근거 코드 완료

- **STR-19**: `shared/contracts/event_reasons.py` typed 사유 어휘(생산 지점 실명·한국어 템플릿·차트 마커) + FILL·EXIT_SIGNAL·STOP_MOVED·TRADE_CLOSED 에 `reason_code`/`reason_facts` 각인(자연어는 저장하지 않고 소비 시 렌더), 데스크 관리 이벤트 카드 + lightweight-charts 마커 오버레이(장중 epoch·일봉 KST). 사다리 leg 사유 = 존·판정·RVOL·앞당김 사실. 부수 수리: `reverse_signal` 청산이 UNKNOWN 으로 새던 결함(`ExitReason.REVERSE_SIGNAL`, KR/US 동일). 잔여 = live 진입 FILL 경로 유형 미운반(PLAN STR-19 잔여).
- **STR-1**: 토스 실계좌 NAV 스냅샷(일 1파일, KRW=X 환산)·`CAPITAL_DEPOSIT/WITHDRAWAL` 원장(결제일 창 판정, 환전은 보류, 같은 날 2차 입금 revision upsert)·명목자본 괴리 뷰(`/api/capital`). 섀도우 분모 무접촉.
- **STR-13**: 슬롯 = premarket 07:00 · catch-up 08:30~08:50(공시·뉴스·실적·보유이벤트·마스터, 후보 재생성 0) · 장중 3슬롯 = 기존 시나리오 갱신·reconcile 전용(신규 키 0, 제거 축 off) · us_premarket 21:00 · measurement · **일요일 10:00 weekly_review**. 요일 배타 게이트.
- **STR-8**: `weekly_review.v1`(손실 4분류·규칙 준수율(전수 판정)·가설별 net R·ACCUMULATE 강제 의제·파라미터 변경 **제안만**·월 첫 일요일 판정 창) → 텔레그램 + `/api/weekly_review`. `scripts/run_weekly_review.py`(과거 재산출 시 `as_of_mismatch`).
- **STR-9**: `holding_events.v1`(관리종목·거래정지 = KIS 상태, 실적일 = DART 패턴 역산, 배당락 = ABSENT → DAT-13) 4상태(LIVE/DEGRADED/EMPTY/UNAVAILABLE) + `/api/holding_events`(신선도 STALE 판정). **STR-10**: 실적 당일 `earnings_review` 의제 + ACCUMULATE 재평가 스케줄(파생 SSOT, 강제 의제 `enforced:false` — 트랜치 정지 미배선은 잔여).
- 검수: code-reviewer(S2 11·S3 8) 채택분 전부 반영(경로 탈출·환전 오판·멱등 키·dedup 오탐·죽은 어휘·update-only 큐 축소·lease 경합·마커 시간축 등).

## 2026-09-15 — S3-b 서킷·안전 + S3-d 채점·LLM 경계 완료 (커밋 44179550) · 관리 stale HOLD 핫픽스

- **STR-5**: 누적 DD 8% hard block 폐지 → 경고 + 사이징 0.5×(사이저 dd 축 단일) + 회고 의제 원장(`review_agenda.v1`, order·shadow 생산). 일손실 2% 트립 → 당일 정지 + **다음 거래일 09:00 자동 해제**(`auto_release_at`, 판정 SSOT `shared/contracts/operator_control`, 대시보드 동형). US live 임계 `RiskParams` SSOT(2%/8%), US DD 경고화.
- **STR-15**: kill·일손실 발동 시 resting BUY·사다리 leg·피라미딩 마커 전량 취소 요청(`PENDING_CANCEL` non-terminal, 실패 = UNKNOWN fail-closed, SELL 무접촉). shadow 는 enforce 모드에서 패스 상단 판정으로 회수(D7 영속). 시세 stale 5/15/30분 단계(`risk/stale_guard`, EXIT 무접촉).
- **STR-12**: defer 상태머신 ↔ 상·하한가 lock 계약 일치(수리 0, 잠금 테스트 6). **STR-11**: loose 사다리 실패 시 live 도 PULLBACK_LIMIT 복원(초기 구현의 S0 크래시 경로 수리).
- **STR-17**: 플레이북 7행 채점 스펙(`StrategySpec.score_axes`) + 채점기(`playbook_score`, absent 축 정직 제외·최소 3축·가중 등가중 [U]) → 후보 등급 5축·랭킹 블렌드. 확신 등급 = 3축(playbook_tier 0/+1/+2 · rvol · extension −1)으로 재구성(구 ①③⑤ 이중 계상 제거). family 8축 빈 방출 삭제.
- **STR-18**: LLM 경계 테스트(선정·진입·사이징·시나리오·관리·execution·shared/quant LLM import 0, `import ollama` 0), discord `OllamaAdvisor` 삭제, US LLM 비교 arm(`UsShadowComparisonRuntime`) 삭제. 허용 소비자 = 공시·뉴스 수치화 생산자만(`analysis/README.md` 분류표).
- **핫픽스(P0)**: 관리 판정이 pass 초반 스냅샷을 써 오늘 565건 전부 `data_unreliable_hold` 이던 결함(pass ~3분 > 120초) → 관리 직전 보유·섀도우 종목 재조회. `observe_pass` 에 `pass_seconds`·`manage_snapshot_age_max_sec` 각인.
- **STR-19 1단계**: 사다리 leg2/3 발화 = 결정 시점 판정 YES(WATCH/DISCARD 보류 + deny 사유). 오늘 실측: "불타기 알림" = 계획 사다리 tranche 2/3 체결 14건(사유 필드 0).
- 검수: safety-auditor(S0 1·S1 2·S2 3·S3 8)·code-reviewer(S1 1·S2 10·S3 13) 채택분 전부 반영. 전수 unit = OPS-11·12 만 실패.

## 2026-09-15 — S3-a 매매 규칙 정합 완료 (STR-3 · STR-6 종결, STR-4·14·16 본체)

- **STR-3 단타 폐기(코드 삭제)**: 플레이북 4행(S01_orb·S02_vwap_reclaim·S03d_pullback_day·S05_momentum_chase)·검색식 2종·후보 유형 INTRADAY 3종·시나리오 템플릿 6가족·`eod_flatten`·DAY 리스크 축(`max_stop_pct_day`·`min_rr_day`)·승격 어휘(`PROMOTE_TO_SWING`·`new_style`)·`context_multipliers` 체인·US `US-S04_VOLUME_SURGE` 삭제. `STYLES={"SWING","ACCUMULATE"}`. 구 후보 파일(52건)은 `DEPRECATED_*` strip 으로 계속 판독(파일 통째 reject 없음).
- **STR-6 시나리오 완전성**: 7 플레이북 좌표 규칙표(`playbook_coordinate_rules`, stop_source·stop_structure·버퍼 0.4·ATR 하한 1.0·target_policy·무효화 어휘) + import-time 완전성 가드. 눌림 3행의 "구조 스톱"이 존 tie-break 때문에 항상 ATR 스톱이던 결함 수리(`resolve_plan_stop_floor`, 계획↔집행 동일 함수). stop floor provenance 를 시나리오·원장에 각인. 사건 기반 `YES/WATCH/DISCARD` 판정을 진입 원장에 각인.
- **STR-4**: 스타터(1/3, 등급 A·B)는 이미 `loose_entry` 가 생산 — `ENTER_SMALL` 로 정직 라벨(`starter_tranche:{grade}`, live·shadow 동일). 피라미딩 ADD 직전 미체결 사다리 leg 회수(setup 키 한정, 실패 시 복원). 잔여 = 집행층 leg2/3 resting LIMIT.
- **STR-14**: `final_size_multiplier` 8축(grade·vol·regime·overheat·rr·market_band·dd·streak) 단일 함수, clamp 0.25~2.0, 분해를 결정 sink 에 각인. allocator 의 DD throttle 제거(단일 감쇠). shadow 에 rsi·rr·dd 축 신규 적용(live 파리티). 잔여 = ACCUMULATE 트랜치·US 사이징 경유, market_band·streak 생산자.
- **STR-16**: 큐 TTL 거래일(SWING 5·ACCUMULATE 90, env `SCENARIO_TTL_TRADING_DAYS`)·진입 거래일 영속·SWING 60거래일 보유 상한(`holding_limit`, `ExitReason.HOLDING_LIMIT` 별도 코호트, 캘린더 미상 시 거절 원장). `trading_days_between(KR|US)`.
- 부수 수리: `_params_for` 가 전략 오버라이드로 env `ManageParams` 를 통째로 버리던 결함(선언 dict 로 전환) · 관리 입력 16축 실채움 잠금 · `level_map` 존 tie-break · `regime_plan` TTL 표시 · `kr_is_open_day` 캐시.
- 검수: quant-reviewer(S1 1·S2 6·S3 14)·code-reviewer(S1 1·S2 5·S3 9) → S1·S2 전부 반영, S3 채택 10. codex 불가(릴레이). 전수 회귀 31배치: 실패 = OPS-11·OPS-12 + 검수 반영 직후 파리티 3건(D3 에서 종결).
- 지도 `/atlas` 갱신(M-0 "코드가 된 것" 6건·M-1 잔여 6건·표 17종).

## 2026-09-15 — 큰 그림 확정(PLAN §0 BP-1~8) · OWN-4/5 종결

- 대표님 확정: 완성 = 섀도우만 돌리며 전략 튜닝만 하면 되는 상태. 순서 S3-a → S3-b → S3-d(STR-17 플레이북별 채점·STR-18 LLM 역할 고정) → S3-c → DAT-0 완결성·MEA-12 검산 → 통합 검수 1차 → S4 패밀리 백테스트+민감도 → 통합 검수 2차. STR-7 은 S4 뒤. 단타 폐기 = 코드 삭제. STR-1 은 섀도우 중 명목자본 유지(토스 NAV 는 읽기·표시·대조).
- OWN-4(LLM 판단 계층)·OWN-5(LLM overlay) 종결: LLM = 공시·뉴스 해석 → 보유 포지션 가중치 + 데스크 해석 표시만, 선정·진입·사이징 관여 0, 환각 금지(입력 = 봇이 읽는 원문 그대로). US LLM 비교 arm 삭제 예정(STR-18).
- 계획 페이지 `stockbotplan.html`(대시보드 `/plan`, `/api/plan` 직독) 신설 결정 — 큰 계획 → 세부 → 완성 목표 → 현재 위치, 커맨더센터 연결.

## 2026-09-15 — 프로젝트 표준 구조 · 커맨더센터 진행상황 연동 · 지도 페이지 알고리즘 전수 (대표님 승인 4건)

- 전역 표준 `~/aibrain/main/instructions/PROJECT_LAYOUT.md`(루트 허용 목록·계획 3파일 PLAN §1/STATUS/CHANGELOG·`docs/research/`·커맨더센터 등록) + PRINCIPLES·CODEX 참조 1줄(aibrain 342d76a).
- 루트 정리: 스모크 로그 9건·probe 임시 3개·codex 임시물 삭제, `.goal-lock-progress.md` 은퇴, `.gitignore` 보강, PROFILE root 정정. 조사·감사 보고서 12건 → `docs/research/2026-09-15-s2b/`.
- 커맨더센터(`~/orca/control`, git 외): stockbot 등록 = 루트 6문서 + md 패널(PLAN `## 1.`·STATUS `## 커서`), `surfaces.json` 구 경로 정정 → doctor PASS. `sync_claude_cursor.py --check` 에 PLAN §1 완료 슬라이스 ↔ STATUS 커서 드리프트 검사(+테스트 5건).
- 지도(`/atlas`): 기존 18절 보존 + 심화 14절(파이프라인·슬롯·데이터 소스 20행·깔때기 11단·지표 산출 전수·점수/등급·시나리오 12가족·진입 상태기계·사이징 체인·관리 18단·리스크 18체인·집행/측정·없는 것·완성 목표), SVG 6, 수치 전부 코드 실측(R5·R6 원료, 30건 재대조). 코드≠의도 항목 20건은 "[계획·미구현]" 으로 표기.

## 2026-09-15 — S2-B US 파이프라인 단계 일치 완료 (커밋 5d2c108b · 1c19dae3)

- 관리: US 섀도우 격자(arm·TP1·TP2·트레일) → KR `PositionManager.manage` 위임. `us_manage_params` 가 US 장부가 집행 못 하는 4축(피라미딩·스윙 승격·재시나리오·전략 리맵)만 off. stop 관통·계획 target·보유 세션 time-stop 은 US 고유 단. 어떤 사유든 스톱 상향 시 스톱 이하 지정가 leg 회수. 위임으로 US 에 새로 생긴 거동 = giveback 청산·INITIAL_RISK 구조 트레일(KR 파리티 방향).
- 리스크: US 등록 게이트 = KR 섀도우와 같은 `portfolio_gates` 4판정식 + `RiskParams` env SSOT(`load_portfolio_risk_limits` 공유 로더). 분모·집계·손익 = 단일 장부 NAV(KRW) — KR `shadow_book.json`(신뢰 불가 시 보류) + KR core 원장 + US 장부(USD × Yahoo `KRW=X`, TTL 90s, as_of 6h stale → 보류). US 장부 `equity` 블록 신설(당일 실현·anchor NAV·(KR KRW, US USD) peak 쌍 → 환율 단독 DD 발화 없음·KR 당일 실현은 US 거래일 앵커에 동결). kill = KR·US 파일 교차 판독, `us_kill_switch.py` 삭제 → `KillSwitch` 공용. `US_SHADOW_MAX_GROSS_PCT`·`US_SHADOW_MAX_OPEN_RISK_PCT` 폐지. 틱 경로 env 오설정은 `sizing_env_invalid` hold(스레드 사망 경로 폐쇄).
- 스캔: 러너 `_SCAN_SLOTS` `us_premarket`(21:00~21:45 KST, measurement 앞) — `us_scan_runner` 자식 프로세스(타임아웃 2400s·NYSE 개장일 게이트·산출 mtime 검증·`--env-file`). 워커 PRE 는 21:45 이후 산출 부재 시 폴백, 워치리스트 정리는 산출 다이제스트로 승계.
- 검수: code-reviewer(S2 3·S3 10)·safety-auditor(S1 1·S2 5·S3 7) — S1·S2 전부 채택 반영(S2 "US 한도 2%→합산 6%" 는 단일 장부 설계로 기각), S3 기록. codex 는 로컬 릴레이 연결 거부로 결과 0(cross-model 불가).
- 검증: 전수 unit 회귀 31배치(1c19dae3) = 실패 집합이 재편 이전 결함 OPS-11·12·13 과 동일(신규 0) · 재기동 후 `/api/ops` diagnosis OK · 실환율·실 KR 장부 probe 로 `KR_PLUS_US` 합산 확인.
- 잔여 = PLAN STR-2(KR 게이트 역방향·US 사이징 분모), DAT-12(US spread/RVOL 입력), LIVE(us_order_runner heat 집계는 아직 현재 스톱 기준).

## 2026-09-15 — S2-A 코드 트리 개편 완료 (`trade/`·`us_trade/`·`dashboard/`·`surface/` → `stockbot/`)

- 652파일 git mv(이력 보존), import 7,183행·문자열 모듈 경로·리터럴 경로·`-m` 런처 인자·pyproject·경계 테스트 3종·테스트 fixture 재작성. 로직 변경 0, 호환 shim 0. 편집 설치 재실행(`stockbot` 단일 top-level).
- 목적지 판정: 파일 전량 매핑(조사원 2명, UNASSIGNED 0) + lead 교정 = 순수 커널 5종(`risk_sizer`·`setup_geometry`·`limit_reaper`·`risk_metrics`·`trade_attribution`)은 `shared/quant` 잔류, 토스 어댑터는 `integrations/toss` 격리, 의존 순서 `entry·position → scenario`, KR/US 전용 분석 생산자는 `analysis/`.
- 경계 규칙 재정의: US 코드(`markets/us` + `us_*`) ↛ `markets.kr.kr_tick`·`cost_model`·`surface`(구 "us_trade 트리 ↛ trade 코어" 대체). 코어 ↛ discord 표면·surface ↛ order-path 는 접두만 교체.
- 검증: compileall 0오류 · import 스모크 OK · ruff 6건(HEAD 기준선 7건 이하, 전부 기존) · 전수 unit 회귀 31배치 = 실패 집합이 재편 이전 결함 3종(OPS-11·12·13)과 동일 · 영향 테스트 33파일 통과.
- 문서: 루트 6문서·`.claude/rules`·agents·skills·commands·aibrain 계층·engine 분류 정규식(manifest 재고정)·패키지 README 신규.
- 잔여 = PLAN OPS-14(SPLIT_LATER 19·역행 간선·주석 포인터).

## 2026-09-14 — 문서 재편 (구 flow_V2 · us_flow · docs · PHASES · HANDOFF 삭제)

루트 6문서 + 패키지 README 체계로 교체. 구 계획 열린 항목 141건(체크박스 61·진행 21·계층 plan 6·체크리스트 5·PHASES 22·STATUS 7·backlog 6·HANDOFF 11·건의사항 2)을 아래처럼 판정했다. 유지 항목은 `PLAN.md` 의 새 ID 로 옮겼다.

### 종결 (완료가 코드·문서로 확인됨)
- 토스 조회 전용 probe(2026-07-30) · HANDOFF SB-4 README 문구 3건 정정 · SB-4 커밋 고정 요청(이후 커밋 다수로 소멸)
- KN 지식 트랙 부모(하위 전부 완료) · W13 데스크 재정립 부모(C1~C3·S1·S2·실브라우저 완료) · W2 시나리오 감사 부모(W2-1~8 완료) · DK-11 미장 캠페인(U7-a~n 완료) · DK-13 마감 후 시세 정직화
- 데스크 헤더 DEGRADED 두 구획(L2 수리로 LIVE) · 워치리스트 로테이션 5시간 밀림(SH-8.20③ 수리)
- SH-1.1~1.4 전략 인벤토리·1:1 추적·불완전 기능 판정·owner 승인(계층 문서 완료 표기 · 승인 문서 역할은 `STRATEGY.md` 가 승계) · SH-2.7 유동성 하한 월별 재교정(코드 확인) · SH-4.2 리스크 불변식(17종 hard block 구현) · SH-4.2b 표본 수집기 분리 · SH-4.3-plan-sizing(배선 확인) · SH-4.4 동적 관리(구현) · SH-4.5 상태손상 카운트 · SH-5.1 net 성과 · SH-3.4 미진입 정직성(deny·observation·band_transitions 3원장)
- SH-8.12 KRX→KIS 전면 전환(S8 purge) · SU-6d 스캔 WARN(advisor WARN 수용) · Grok 독립 검수 요청(5단 절차로 대체) · support_floor 이원 리터럴(단일 SSOT 표기)
- Phase 4 게이트 중 ApprovedScenarioManifest·FIRST_VALID_WINS claim·봇 OFF DISARM/MANAGE_ONLY 분리(구현 확인)
- W11-B Alpha Vantage(워커 슬롯 배선, 25/일 캡) · L1 safety ①(L1-fix) ②(X-1 동반 완화 = 설계 의도) ③(롤백 노트: `git revert 17928f28` 단독은 러너 부팅 불가 — 기록만)
- STATUS 잔여 중 종결: 로그 3.99GB 삭제 · 유동성 하한 실값 28.07억 확인 · owner 결정 9건(lead 결정 2026-09-06) · W2-8 토큰축 83/427→0 · 등급 카드 한 자리 · 텔레그램 자격증명 조립 main 전용 이관
- backlog AB-0003(SH-4 → PLAN STR/LIVE 로 승계) · AB-0004 DART·ECOS(17/85 op·9지표 실배선)
- HANDOFF entry_pause 고지(`--boot` 가 토글 ON 일 때만 러너 기동)
- 구 owner 결정 4건 중 결정됨: KR/US 자본 분할 = 7:3(2026-09-14) · 월 적립 원장 사건 = 지원(STR-1)

### 폐기 (새 방향과 충돌하거나 근거가 없어 지움)
- KP-3 13F/ARK 보유 비교 — 13F 45일 지연·단일 장부 방향과 무관
- KP-5 적립 가속(12분할 재조정) · W7 US CORE 슬리브 잔여 · 슬리브 예산 사이징 바인딩 · DAY:SWING 1:2 prior — 단일 장부·지평 태그로 대체(STR-2), 단타 폐기(STR-3)
- KP-4.4c ②③④(KOSPI200 교차 UNKNOWN·index.html 은퇴·LLM suspect 지시) · KP-4.5 ② 스플래시 HIG — 데스크 폴리시, 수익 무관
- SH-2.6 매크로 오버레이 신호 소비 — 데이터는 배선됨, 신호 가설 없음(`STRATEGY.md` 데이터 규칙)
- SH-4.1b 취소선 항목(대체됨) · SH-4.1c KONEX(유니버스 밖)
- SH-6.6 mypy 556건 · SH-9.4 vulture/pip-audit/madge — 위생 도구, S2 코드 개편에서 자연 처리
- SH-8.8 KR 지수선물 실시간(KIS 불가 판정) · SH-8.14 해외 지수선물 실시간(스윙 지평에서 우선순위 없음, owner 가 KIS 신청 시 부활 가능)
- SH-9.1 틱 오더플로 신호층 — 단타 폐기로 소멸 · SH-9.2 메타패턴 7종 — 엣지 측정 전 신호 추가 금지(⑥ 이벤트 창은 완료)
- SU-6c γ 유료 축(stock-loan·options·SIP) · S12 후순위(13F/Form4 family·FINRA/FTD·뉴스 스탠스·승인 시트 축) — 가설 없는 데이터 추가 금지
- DK-12 Polymarket 레지스트리(HTTP 451·가설 약함) · DK-14 인물 레이더 발신자 확장 — 측정 전 확장 금지
- AB-0005/0007 Discord 표면·채널(표면은 무키 상시 가동 중, 채널 구성은 필요 시 owner) · AB-0006 aibrain forward-evidence(engine 변경 금지)
- STATUS 잔여 "루트 shared/ 테스트 누출 생산자" — 현 트리 미재현
- Alpha Vantage EARNINGS_CALENDAR 후보 — 25/일 캡 안에서 가설 약함
- 문서: `flow_V2/surface/plan.md` W13 화면 명세(구현 완료, 현행 화면 사실은 `dashboard/README.md`) · `us_flow/observe/plan.md` U3 스캐너 계약(현행 = `us_trade/README.md`) · `docs/` 역사 자료 전부 · SYSTEM_CHECKLIST(2026-07-15 기준 낡음) · FLOW_MAP(2026-07-14 기준 낡음)

### 2026-09-14 대표님 결정(재편 보고 후)
- 코드 트리 목표안(`ARCHITECTURE.md`) 승인 · 토스 주문 API 는 실거래 진입 시(S5 를 S4 뒤로) · 시세 전용 앱키 2개 이미 설정(OWN-3 종결) · LLM 후보 선정 금지, 규칙만(컴퓨터 업그레이드 10~11월 말 후 재검토) · LLM overlay 기본 OFF 유지 · `data/state/krx_auth_lockout.json` 삭제(소비자 0) · US SU-6b 외부 호출 승인 · engine 보호 파일 2건(`aibrain/engine/LOOP.md`·`scripts/aibrain/validate_state.py` 안내 문구) 경로 갱신 + manifest 재고정.
- 전수 회귀에서 드러난 재편 이전 결함 3건 등재: OPS-11(AAII 시한폭탄 테스트)·OPS-12(desk 어휘 드리프트)·OPS-13(US shadow 테스트 실원장 폴백).

### 문서≠코드 불일치 정리(재편에서 흡수)
- 엔진 수 57/58 · HardBlockCode 17/18 · 섹터 RS 수치축 2중 서술 · risk/README XML 잔재 · Phase 1/2 호칭 혼재 · entry 활성화 조건 8/9 — 구 문서 삭제로 소멸, 현행 수치는 패키지 README 가 코드에서 재확인.

## 2026-09-13 이전 — 요약 (상세 = git 이력 · 구 `docs/phases_archive.md` 는 2026-09-14 커밋 이전 이력에서 열람)

- 2026-05-29 저장소 시작. Phase 1 Shadow 자동매매: RD-0~6 Research Desk, S-계열(스캔·시나리오·진입·관리·측정·복구), SH-1~10 Shadow 완성 큐.
- 2026-07-19 문서 4층 체계(PHASES → flow_V2/PLAN → 계층 plan → README) 확정 · 2026-07-30 Phase 2 Research Desk 구현 게이트 충족(승격 승인 대기).
- 2026-08-03~05 KP 포트폴리오 운용 설계(core 적립 레인 shadow 집행·계획 익절·성과 회전 루프) · DK-1~19 데스크·데이터·미장 캠페인.
- 2026-09-03~07 DK-19: US 리허설, 봉 무결성, 무료 소스 6축, 방향 등급 판정(KR UNDETECTABLE·US FAIL), 유동성 하한 월별 재교정(50억→28.1억), 참여율 상한 1% ADV, W13 데스크 재정립, 정전 사고 복구(fsync→replace), 세션 자동 감사.
- 2026-09-08 observe 루프 crash-loop 근본 수리(rescue 가 REJECTED 셋업 재적재) · 2026-09-13 진입 게이트 인벤토리·유지율 계측·전략 연구 5단 절차 게이트.
