# trade/shared — market-agnostic 커널 (계약·quant·utils·indicators)

> S0 골격. 상세 설계(모듈별 계약 표)는 S1에서 채운다.

## 역할
매매 파이프라인 전체가 공유하는 base 계층 — 데이터 계약(스키마), 순수 수치·통계 유틸(quant),
지표 계산(indicators), 공통 유틸(atomic write·env 로딩·로깅), 시장 데이터 원형(daily_bar·session).
**상위 폴더(observe~infra)를 절대 import하지 않는다**(단방향 base).

- `watchlist.py`: KR/US가 공유하는 관심종목 JSON 스키마의 저장·등록·제거·분류 전이만 소유한다.
  후보 선별 기준과 시장별 전략 해석은 상위 전략/실행 계층이 소유하며 커널로 역수입하지 않는다.

## 입력 → 출력
- 입력: 없음(최하위 계층). third-party(httpx 등)·stdlib만 의존.
- 출력: 모든 상위 폴더가 import하는 계약 타입·유틸·지표 함수. 인접 계약 = "모든 폴더가 같은 스키마·같은
  지표 정의를 단일 출처에서 쓴다"(중복 정의 금지).

## 이주 소스 (engine/ 현 위치 — MASTER §2-A)
- `engine/shared/contracts/` (~11) — candidate/신호 스키마 계약
- `engine/shared/quant/` (~16) — 순수 통계·수치
- `engine/shared/indicators/` (~2) — 지표 계산
- `engine/shared/utils/` (~8) — atomic_json·env_loader·로깅 등
- `engine/shared/market_data/` (~4) — daily_bar·market_session·kis_minute_records (→ trade/observe/market_data, observe 귀속)
  - **정정(2026-07-12)**: S1 당시 3종 전부 observe로 귀속했으나, `daily_bar`·`market_session`은 import 0의 순수
    어휘 모듈인데 코어(observe)에 두면 shared/contracts·utils·quant가 그것들을 쓰려고 상위 레이어를 import하는
    역의존 6건이 실측됐다 → `daily_bar` → `trade/shared/contracts/`, `market_session` → `trade/shared/` 루트로
    교정 이동(shared 귀속). `kis_minute_records`(MinuteBar)만 observe 잔류(shared 비의존). 재발 방지 =
    `tests/unit/test_layer_boundary.py`.
- **kis read 스택 포함(U7·2026-07-11 S1 확정)**: `engine/shared/kis/`(auth·transport·client·config·holiday_calendar·order_records·rate_limiter 8파일)는 read-only 공유 1차요소 — observe·execute 양쪽 공용 의존(상호 의존 0)이라 **trade/shared/kis/로 귀속**(발주 코드 0, KisOrderClient는 engine/entry/execution에 별도). §2-b U7·MASTER §2-A.
- 대략 ~42파일. **S1-W1 이주 완료(경로): quant·indicators·utils·contracts[strategy_catalog·candidate_brief 제외]·kis → trade/shared/*.**

## 불변식 / red line
- **단방향 base**: 상위 레이어(observe~infra) import 0 — 의존 방향 규칙(architecture.md).
- 비밀값 로깅·출력 금지(env_loader·http client 로거 음소거 계약 승계).
- atomic write 계약(write_json) 보존 — 소비처가 반쪽 파일 읽지 않게.

## 귀속 스테이지
S1(커널·관측 이주 — byte-identical 우선·import 재배선).

## 미해결 설계 질문
- (없음 — byte-identical 이주 + import 경로 재배선이 원칙. 새 계약 신설은 상위 스테이지에서 필요 시.)
