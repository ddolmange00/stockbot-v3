# 한국시장 특화 — KIS/KRX/pykrx/국내 자동매매 — GitHub 핫 리포 (2026-06-14 수집)
> STOCKBOT V3 KIS OpenAPI·KRX·DART·BOK 데이터/실행 레이어 보강 목적 (V3 최직결 주제).
> 수집 방법: `gh search repos` + `gh api repos/{owner}/{repo}` 실측. 환각 0 — 미확인 repo는 제외.
> 수집 시각: 2026-06-14. 별표(⭐)는 gh API 반환 실측치.

---

## 1. 핵심 리포 요약표

| 리포 | ⭐ | 언어 | 최근활동 | 한줄 설명 | V3 관련성 |
|---|---|---|---|---|---|
| [sharebook-kr/pykrx](https://github.com/sharebook-kr/pykrx) | 1,032 | Python | 2026-06-13 | KRX·Naver 주식·채권 스크래핑 | **최고** — V3 OHLCV 소싱 현 방식과 직결 |
| [FinanceData/FinanceDataReader](https://github.com/FinanceData/FinanceDataReader) | 1,501 | Python | 2026-06-13 | KRX/KOSPI/글로벌/FRED 다소스 리더 | **최고** — 시가총액·유니버스·환율 보완 |
| [FinanceData/OpenDartReader](https://github.com/FinanceData/OpenDartReader) | 454 | Python | 2026-06-11 | Open DART API 래퍼, CLI, pandas 통합 | **높음** — V3 DART 공시 소싱 비교 |
| [josw123/dart-fss](https://github.com/josw123/dart-fss) | 371 | Python | 2026-06-08 | DART 크롤링 + 재무제표 추출 | **높음** — Piotroski/SUE 재무 데이터 보강 |
| [Soju06/python-kis](https://github.com/Soju06/python-kis) | 281 | Python | 2026-06-07 | KIS OpenAPI Python 래퍼 (웹소켓 복구 포함) | **최고** — V3 common/kis 비교·개선 참조 |
| [FinanceData/marcap](https://github.com/FinanceData/marcap) | 284 | Python | 2026-06-12 | KRX 시가총액 일별 1995~2026 (1천만 행+) | **높음** — 유니버스 유동성 필터 보강 |
| [jjlabsio/korea-stock-mcp](https://github.com/jjlabsio/korea-stock-mcp) | 145 | TypeScript | 2026-06-11 | DART+KRX 공식 API 기반 MCP 서버 | **중간** — P8 OllamaAdvisor 아이디어 참조 |
| [chrisryugj/korean-dart-mcp](https://github.com/chrisryugj/korean-dart-mcp) | 52 | TypeScript | 수집시점 | OpenDART 83 API → 15 MCP 도구, 내부자 시그널·XBRL | **높음** — 내부자 매매 신호 발굴 아이디어 |
| [unohee/kis-agent](https://github.com/unohee/kis-agent) | 20 | Python | 2026-06-13 | KIS OpenAPI 래퍼 + CLI + LLM Agent 연동 | **높음** — rate-limit 실측(18 RPS/900 RPM) |
| [migusdn/KIS_MCP_Server](https://github.com/migusdn/KIS_MCP_Server) | 23 | Python | 2026-06-06 | KIS 166개 REST API MCP 서버, 주문 기본 차단 | **중간** — 안전 기본값 설계 참조 |
| [smallfish06/krsec](https://github.com/smallfish06/krsec) | 3 | Go | 2026-06-13 | KIS·키움·LS·토스 증권 통합 REST 게이트웨이 | **낮음** — 멀티 브로커 설계 참고 |
| [pjueon/pykis](https://github.com/pjueon/pykis) | 56 | Python | 2026-04-09 | KIS OpenAPI Python 래퍼 (Apache-2.0) | **중간** — KIS 인증 처리 비교 |

---

## 2. KIS API 래퍼/실행 — V3 common/kis 대비 비교

### 2-1. Soju06/python-kis (⭐281, 최근 활동 활발)

**특징:**
- `PyKis` 객체에 실전+모의 계좌 동시 주입 지원 (`kis = PyKis("secret.json", "virtual_secret.json")`)
- WebSocket 클라이언트: **GC 기반 이벤트 구독 관리** — 객체 소멸 시 구독 자동 해제, 재연결 시 구독 자동 재등록
- **표준 영어 네이밍**: KIS 한글 발음/비표준 약어를 모두 영어로 매핑 (예: `stck_prpr` → `current_price`)
- 완전한 타입힌팅, Python 3.11 기준
- 의존성: `requests`, `websocket-client`, `cryptography`, `colorlog`

**인증 방식:** `KisAuth` 객체 → `secret.json` 파일 저장 → `keep_token=True`로 토큰 재사용
**rate-limit 처리:** 별도 명시 없음 (V3가 앞섬)

**V3 대비 포인트:**
- V3 `common/kis`는 httpx 기반, python-kis는 requests 기반 — 비동기/동기 차이
- V3에 없는 **WebSocket 복구 로직**(재연결 후 구독 재등록)은 실시간 호가·체결 수신 시 참조 가치 있음
- 영어 필드명 매핑 방식은 V3 `order_records.py` 필드명 정합성 개선에 참조 가능

---

### 2-2. unohee/kis-agent (⭐20, 2026-06-13 업데이트)

**특징:**
- **Rate-limit 실측치 명시**: `18 RPS / 900 RPM` (V3가 EGW00201 기반 reactive 쿨다운으로 처리하는 것과 비교)
- 지능형 캐싱: API 호출 80~95% 감소 주장
- `stck_prpr` → `currentPrice` 같은 한투 필드명 자동 변환 (96개 TypedDict 응답 모델)
- 국내 KOSPI/KOSDAQ/NXT 및 해외 9개 거래소 지원
- `KIS_APP_KEY`, `KIS_APP_SECRET`, `KIS_ACCOUNT_NO`, `KIS_BASE_URL` 환경변수명 — **V3와 동일한 네임스페이스** (v1.7.0에서 `KIS_*` prefix로 통일)
- Python 3.8+ 지원, LLM Agent 연동 특화

**V3 대비 포인트:**
- 18 RPS / 900 RPM 실측치: V3 `KIS_CALLS_PER_SEC` 기본값 설정 시 참조 (현재 V3는 EGW00201 reactive 방식)
- 캐싱 전략(80~95% 감소)은 V3 P2 rate-limit 트랙에서 R1 캐시 설계 시 참조 가능

---

### 2-3. migusdn/KIS_MCP_Server (⭐23, 안전 기본값 설계)

**특징:**
- 166개 KIS REST API 카탈로그 (`API_CATALOG.md`) — 8개 그룹 분류
- **주문/정정/취소 API 기본 차단**: `KIS_ENABLE_TRADING=true` 명시 시만 활성화
- 토큰 캐시: 앱키+계좌 타입 키 기반
- `stdio` / `sse` / `streamable-http` transport 지원
- 계좌번호 `KIS_CANO` 환경변수 (V3는 `KIS_ACCOUNT_NO` — 명칭 차이)

**V3 대비 포인트:**
- `ENABLE_TRADING` 패턴이 V3와 동형 — 독립적으로 수렴한 설계 확인
- V3 `TraderEnvGuard`와 동형인 안전 기본값이 커뮤니티 베스트 프랙티스임을 재확인

---

### 2-4. smallfish06/krsec (⭐3, Go, 멀티 브로커 게이트웨이)

**특징:**
- KIS·키움(Kiwoom)·LS증권·토스증권 4개사 통합 `broker.Broker` 인터페이스
- `GET /quotes/{market}/{symbol}/ohlcv` 같은 통합 API — 증권사별 파라미터 차이를 내부에서 처리
- `/accounts/summary`: 멀티계좌 통합 잔고

**V3 관련성:** 낮음(Go 기반), 그러나 **키움 API 접근법** 참조 시 활용 가능

---

## 3. 국내 데이터소스 — KRX/DART/네이버 수집 라이브러리

### 3-1. sharebook-kr/pykrx (⭐1,032 — 한국 주식 데이터 사실상 표준)

**특징:**
- KRX 및 Naver 스크래핑 기반 (공식 API 아님, 저작권 주의)
- `from pykrx import stock, bond`
- **KRX 회원 로그인 필요** 데이터: `KRX_ID`, `KRX_PW` 환경변수 필요
- 일별 OHLCV, 투자자별 매매동향, 시가총액, ETF 등

**V3 현재 방식과 비교:**
- V3는 KIS OpenAPI `/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice` 직접 호출
- pykrx는 KRX 웹 스크래핑 — 라이선스/안정성 리스크 있으나 **투자자별 매매동향(외국인/기관)** 등 KIS API 미제공 데이터 접근 가능
- V3 `credit_balance`(신용잔고) 소싱 보완에 pykrx 활용 검토 가능

**주요 데이터 (KIS API 미제공 가능성 높은 항목):**
- 외국인/기관/개인 매매동향 (일별)
- ETF 구성종목
- 채권 시세
- 시장별 PER/PBR/배당수익률 집계

---

### 3-2. FinanceData/FinanceDataReader (⭐1,501 — 멀티소스 통합 리더)

**특징:**
- `pip install finance-datareader` / `fdr price 005930 --start 2024`
- **소스 통합**: KRX, Naver, FRED(美 연준), 환율, 글로벌 거래소
- `fdr snap ECOS/KEYSTAT/LIST`: 한국은행 ECOS 100대 경제지표 직접 접근 → **V3 BOK 매크로 대안**
- `fdr snap NAVER/FINSTATE/005930`: 네이버 재무제표 (분기/연간) → **V3 SUE 계산 원천**
- `fdr listing KRX-MARCAP`: KRX 시가총액 일별 데이터 → 유니버스 필터 보강
- 상장폐지(`KRX-DELISTING`), 관리종목(`KRX-ADMINISTRATIVE`) 리스팅 지원 → **V3 universe survival bias 제거**

**V3 활용 포인트:**
- ECOS 접근: V3 BOK 매크로가 `probe 확정` 게이트 상태인데, FinanceDataReader의 ECOS 래퍼로 대안 소싱 가능
- 상장폐지 목록: V3 universe 구성 시 survivor bias 제거에 직접 활용 가능
- 환율 데이터(`USD/KRW`): 외국인 수급 분석 보조

---

### 3-3. FinanceData/OpenDartReader (⭐454 — DART 공시 표준 래퍼)

**특징:**
- `pip install opendartreader` (CLI도 지원: `uv tool install opendartreader`)
- 종목코드 ↔ DART 고유번호 자동 매핑
- pandas DataFrame 통합
- `dart list "삼성전자" --start "2026-01-01"`: 공시 목록
- `dart finstate "005930, 000660" 2025`: 다종목 재무제표 일괄 조회
- `dart shareholders "삼성전자"`: 주요 주주 변동 (내부자 시그널)
- 정기보고서 첨부 재무제표 엑셀 다운로드

**V3 현재 방식과 비교:**
- V3 `v3_discord/scanner/enrich/dart_client.py`: corpCode ZIP + 공시검색 probe 실측 구현
- OpenDartReader가 corpCode 매핑 자동화·다종목 배치 조회·재무제표 파싱을 이미 처리 → **V3 Piotroski 스코어 계산용 재무 데이터 소싱 개선** 참조
- 주요 주주 변동 데이터: V3 미사용 — **내부자 매매 시그널 신규 축** 가능성

---

### 3-4. josw123/dart-fss (⭐371 — 재무제표 추출 특화)

**특징:**
- `pip install dart-fss`
- DART 크롤링 + XBRL 기반 재무제표 구조적 추출
- `samsung.extract_fs(bgn_de='20120101')`: 2012년부터 연결재무제표 일괄 추출
- 분당 1,000회 이상 요청 시 서비스 제한 (rate-limit 주의)
- Python 3.7+, MIT License

**V3 활용 포인트:**
- V3 Piotroski F-Score 계산 시 XBRL 기반 정형 재무데이터 소싱 개선에 참조
- 현재 V3는 DART 공시검색 probe 방식 — dart-fss의 구조적 재무제표 추출이 더 robust

---

### 3-5. chrisryugj/korean-dart-mcp (⭐52 — 내부자 시그널 특화)

**특징:**
- OpenDART 83개 API → 15개 MCP 도구
- **`insider_signal`**: 임원·대주주 매수/매도 클러스터 집계 (`strong_buy_cluster` 등)
- **`disclosure_anomaly`**: 회계 이상 탐지
- XBRL `format="markdown_full"`: BS 50+ / IS 15+ / CF 10+ 계정 전체 커버
- `search_disclosures` 90일 자동 분할: "전체시장 3개월 제약" 우회
- v0.9.1 보안 하드닝: ZIP slip/bomb 방어, HTTPS 스크래핑, 재귀 depth 가드
- TypeScript(Node.js), npx 1줄 설치

**V3 활용 포인트 (원칙 G — 측정 전제):**
- **내부자 매매 시그널**: V3 DISCLOSURE_BLOCK/WARN_RISK 태그에 임원 대량 매도 클러스터를 risk flag로 추가 가능 (forward edge 측정 후 가중)
- 회계 이상 탐지: Piotroski와 교차하여 재무 fraud risk 신호로 활용 가능

---

### 3-6. FinanceData/marcap (⭐284 — 시가총액 일별 데이터셋)

**특징:**
- 1995~2026 일별 시가총액 (1천만 행+)
- KRX 기준 KOSPI/KOSDAQ/KONEX 전종목
- Python 패키지 + CSV 직접 다운로드 가능
- 컬럼: `Date, Code, Name, Close, Changes, ChagesRatio, Open, High, Low, Volume, Amount, Marcap, Stocks, Market`

**V3 활용 포인트:**
- V3 유니버스 필터의 `시가총액 1,000억 하한`(A6 설계) 보완: KIS API 미제공 시 fallback 소싱
- 장기 시계열 시가총액으로 종목 성장성 검증 (V3 thesis_cohort measure-first 입력 후보)

---

## 4. 국내 자동매매/스캐너 오픈소스

### 4-1. jjlabsio/korea-stock-mcp (⭐145 — DART+KRX 공식 API MCP 서버)

**특징:**
- DART(전자공시) + KRX(한국거래소) **공식 API** 기반 — 스크래핑 아님
- KRX API KEY 발급 필요 (승인 1일 소요): 유가증권/코스닥/코넥스 일별매매정보·종목기본정보
- TypeScript(Node.js), npx 설치
- XBRL 기반 재무제표 분석

**V3 관련성:**
- KRX 공식 API 경로로 V3 OHLCV 소싱 다변화 가능성 (pykrx 스크래핑 대안)
- DART+KRX 연동 패턴 참조

---

### 4-2. Mrbaeksang/korea-stock-analyzer-mcp (⭐19 — 투자 대가 전략 MCP)

**특징:**
- 버핏·피터린치·그레이엄·모멘텀·성장주·배당 6가지 전략 MCP 도구
- TypeScript, KRX+DART+Naver 데이터 활용
- 2026-06-06 업데이트

**V3 관련성:** 낮음 — 전략 아이디어 참조 수준. V3 measure-first 원칙상 측정 전 가중 불가.

---

### 4-3. tgparkk/autoStockTrading (⭐5) · leebyeungkok/AutoStock (⭐6)

- KIS 자동매매 샘플 코드. 단순 구조, rate-limit/boot-guard 미구현.
- **V3 관련성:** 없음 — 학습용 참조에 그침.

---

## 5. V3 적용 아이디어 (측정 전제 — 원칙 G)

아래 5개는 모두 **"family={} 유지, forward edge 측정 후 가중"** 전제다. 측정 통과 전 bot 로직에 반영 금지.

### A. KRX 공식 API로 외국인·기관 순매수 데이터 소싱 (신호 후보)
- **근거:** pykrx가 스크래핑으로 제공하는 투자자별 매매동향(외국인/기관 순매수·누적)을 **KRX 공식 API**(jjlabsio/korea-stock-mcp 방식)로 공식 경로화
- V3 broker_flow(외국계 거래원) 신호는 TR probe 작동 확인됐으나, **종목별 외국인 순매수 누적**은 별도 축
- 구현 방법: KRX OpenAPI 회원 가입 → 일별매매정보 API → V3 `specialists/` 새 엔진 또는 `enrich/` 레이어
- **측정 게이트:** tag_verdict forward edge 확인 후 가중 — 외국인 집중 매수가 이후 수익으로 연결되는지 ≥2 cohort

### B. FinanceDataReader ECOS로 BOK 매크로 대안 소싱
- **근거:** V3 BOK 매크로 소싱이 `probe 확정` 게이트(셰이크아웃 후)에 막혀 있는 상태
- FinanceDataReader의 `fdr snap ECOS/KEYSTAT/LIST`로 한국은행 100대 경제지표를 **probe 없이** 소싱 가능
- 활용: 금리·M2·CPI 데이터를 V3 regime 레이어 입력 후보로 — RG-M1 regime 축 확장
- **주의:** ECOS API KEY 필요(한국은행 공식). 측정 게이트: 경제지표 regime 구분이 forward edge 예측력이 있는지 DSR/PBO

### C. marcap 데이터로 Survivor Bias 없는 유니버스 구성
- **근거:** V3 universe 하한(`A6` 1,000억 시가총액)은 현재 라이브 데이터 기준 — 과거 backlook 시 survivor bias 존재
- marcap(1,995~2026 일별) + KRX-DELISTING 목록으로 **특정 과거 시점 실존 유니버스** 재구성
- 활용: V3 측정 하니스(`run_overfitting_analysis`, `purged-CPCV`)의 백테스트 유니버스 정확성 향상
- **구현:** `measurement_scan`에 `marcap_date_snapshot` 파라미터 추가 — 라이브 봇 로직 무변경

### D. OpenDartReader 주요 주주 변동으로 내부자 시그널 엔진 추가
- **근거:** korean-dart-mcp의 `insider_signal`이 임원 대량 매도 클러스터를 적발 — **낙관 편향 차단**에 효과적
- V3 현재 DART 엔진은 부정공시(DISCLOSURE_BLOCK/WARN_RISK)에 집중, **내부자 매매** 커버 없음
- 구현: `specialists/insider_selling.py` — 최근 60일 임원 순매도 강도(매도건수×수량)가 임계 초과 시 `INSIDER_SELL_CLUSTER` risk flag
- **playbook 없음, CONTEXT 롤 (`_context_vote`)** — bullish 설정 아닌 risk 태그
- **측정 게이트:** 해당 태그 후 forward 수익 lift (음수 lift 확인 후 WARN 강도 조정)

### E. python-kis WebSocket 복구 패턴 참조 — 장중 실시간 데이터 안정성 강화
- **근거:** V3 `KisIndicatorFeed`는 현재 REST 폴링 방식 — 장중 KIS transient 오류(ConnectTimeout/Error) 4건 T5 셰이크아웃에서 확인됨
- python-kis의 **GC 기반 WebSocket 재연결 + 구독 자동 재등록** 패턴을 V3 향후 WebSocket 피드 전환 시 참조
- 단기 적용: `KisIndicatorFeed` retry backoff 개선 (현재 600s cap 지수백오프 — 유지), 장기 적용: WebSocket 전환 검토

---

## 6. 제외·주의 항목

| 항목 | 이유 |
|---|---|
| `pykrx` 스크래핑 소싱 직접 사용 | KRX/Naver 약관 리스크, 데이터 불안정. 공식 API(KRX OpenAPI, KIS) 우선. 투자자별 매매동향 등 공식 미제공 항목만 보조 활용 검토 |
| `sharebook-kr/pykrx` KRX 로그인 요건 | `KRX_ID/KRX_PW` env — bot에 계정 자격증명 추가 필요, 장애 단일점. V3 boot guard 설계와 충돌 가능 |
| `pyefriend` (softyoungha/pyefriend, ⭐7) | eFriend Expert HTS 연동 방식 (Windows 전용), V3 비적합 |
| `pjueon/pykis` (⭐56) | 개발 단계 명시 ("아직 개발 단계"), 2026-04 이후 업데이트 없음 |
| `방치 repo` (star < 3, 2024년 이전 업데이트) | KIS API v2→v3 변경으로 인증 깨진 경우 많음. 직접 사용 금지 |
| `Mrbaeksang/korea-stock-analyzer-mcp` 전략 | 6대 투자대가 전략이 V3 measure-first 원칙과 충돌 — 측정 전 가중 금지 |

---

## 부록 — 수집 키워드 실행 내역

실제 실행한 `gh search repos` 키워드 (일부 rate-limit으로 결과 없음 포함):

```
"한국투자증권"       → 30건 반환 (상위 분석)
"KIS API korea"      → 0건 (rate-limit 후 재시도)
"pykrx"              → 5건 (sharebook-kr/pykrx ⭐1,032 확인)
"korea stock"        → 15건 반환
"opendart"           → 15건 반환
FinanceData user     → repos API로 15건 확인
개별 repo 메타데이터 → gh api repos/{owner}/{repo} 직접 검증
README               → python-kis, kis-agent, KIS_MCP_Server, pykrx, dart-fss, OpenDartReader, FinanceDataReader, korean-dart-mcp 8건 직접 확인
```
