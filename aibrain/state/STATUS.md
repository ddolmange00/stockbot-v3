# STATUS — STOCKBOT V3 aibrain 커서

> 사람이 읽는 현재 실행 커서다. 계획 본문과 완료 로그를 복제하지 않는다(열린 작업 = `PLAN.md`, 완료 = `CHANGELOG.md`).
> backlog 표는 SSOT가 아니라 `scripts/aibrain/validate_state.py --fix-status`가 생성하는 view다.

## 커서

현재: **[2026-10-04 새벽 — S8 Rust 이관·완전 업그레이드 진행 중(마감 없음, 완료 뒤 Shadow). 10-03~04 본선 통합: HIST(KR 보드 2010~·상장폐지 편입 도구·날짜별 가격제한폭·US Tiingo) · 2-G(가격 기준 러너·차트·stage-1 배선, 정책 `price-policy.2026-10-04.4`) · CLEAN-1~5(미장·국장 일자별 JSON 원장 → lake, yfinance 퇴역, KR·US 시장 폭 Rust, core 스크린 → 분석 lake Parquet, completeness 재정의, 수집기 병합 Rust) · 이관 계보 판독(이어 온 원가 행 = 원가, gc 가 계보 세대 보존) · KSD NODATA·일일 한도 · env 리더 단일화 · 차트 KST · 테스트 상태 루트 격리. 검증: Rust 워크스페이스 4,752 통과·clippy·fmt 0 · pytest 실패 3(기준 트리 동일, 정리 워커 처리 중) · vitest 524.]**
정리(원 후보 조건): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-candidate-conditions-20261002-71c60fa971 ·1192files/30195733B ·root/entries reparse0·관련 실행/SSR server 종료. 확인한 LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B. 재시도·우회 없음. 이전 denied roots/shared 산출물/다른 변경 보존.
정리(Piotroski): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-piotroski-periods-20261002-0ad29fbfa7 ·195files/835214B ·root/entries reparse0·실행 및 SSR server 모두 종료. 확인한 PowerShell LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B. 재시도·우회 없음. 이전 denied roots/shared target/venv/node_modules/다른 변경 보존.
가동: 러너 정지 유지(Shadow 는 업그레이드 완료 뒤). 데이터: KR 보드 2010-01-04~ 3,600일 적재(실패 0·휴장 대조 247일 어긋남 0) · 미장 원장 이관 829만 행(122개월) · core 스크린 30일 이관 · KR 시장 폭 산출 · US Tiingo 2010~ 백필 진행 중(1회성 작업). 예약작업: KOFIA 평일 08:05·예탁원 대차 평일 19:50 신설, `us_scan` → `STOCK Data us_market_daily`(화~토 07:45, 재시도 2), completeness 에 러너 상태 인자. `C:\stock\venv-desk` stockcore 10-04 교체(`.venv` 는 Tiingo 종료 뒤). 마지막 배포 2026-09-29 e3604ddd.
이번 인수 범위: SEC11/KR2 synthetic 생산자 사례167840B에서 Python writer/기존 SQLite additive 이행→Rust read-only staging→v1/v2 lake/old manifest·Parquet bytes 유지→실제 KR/US compute/commit→종목 financial_periods 원 proof/제외 사유·숫자 전달을 확인했다. 원 hash/통화/재무 값 변조 거절과 공시일 미확인/미래 제외·기간 충돌 마진 보류를 검증했다. 실제 Python staging CLI 표본 US11/v2/20047B·KR2/v2/16083B, US 재적재11 unchanged/added0/generation1이다. 기존 CompanyAnalysis/pin/v19 모델/position/원 packet/score/Rust 비교/재무 화면 연결은 보존했다. 새 upstream 원 응답 진위·당시 available_at·모든 재무 비율의 독립 검산·8500종목 성능/운영 새 화면/가동/경제성 증거는 아니다.
정리(SEC): SEC 작업 owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-sec-flow-20261002-9885b153fa · 2483files/11808341B · reparse0 확인 · 실행 모두 종료. PowerShell LiteralPath 삭제 한 번은 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B; 재시도·우회 없음. 이전 denied roots/shared 산출물·다른 변경 보존.
정리(유니버스 재무): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-fundamental-receipts-20261002-a70de6622c · 619files/4600115B · reparse0/실행 모두 종료. 확인한 LiteralPath 삭제1회는 자동 승인 검토 blocked by policy로 프로세스 생성 전에 거절돼 보존/회수0B; 재시도·우회 없음. 기존 denied roots/shared 산출물 보존.
이번 밸류 인수 범위: 실제 native KR 연간 이익/분기 자본·세 보류/EUR·overflow·범위미확인, US cap-only와 같은 자본 행의 shares/다른 compact shares·통화 미확인을 저장/조회에서 대조했다. 영구 native export fixture76329B의 원 UTF-8/SHA를 Python/화면이 읽으며 결과/가격/판본 변조 거절·legacy 근거 부재를 확인했다. 기존 재무 탭 SSR 정상10485B/EUR10071B/overflow12145B/범위미확인10098B와 legacy137B다. 원 자료의 진위/전체 산식 독립 검산·과거 시스템 가용성·양수 BPS 전체 typed 인수·실제 기업 후보/경제성 증거가 아니다. Reference v1 미보존 metadata를 추측하거나 shares_basis 계약을 완화하지 않았다.
정리(밸류 입력): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-valuation-inputs-20261002-8548aa07c0 · 13files/141185B · root/entry reparse0·실행 모두 종료. 확인한 LiteralPath 삭제1회는 자동 승인 검토 blocked by policy로 프로세스 생성 전에 거절돼 보존/회수0B; 재시도·우회 없음. 이전 denied roots/shared target/venv/다른 변경 보존.
이번 SEC 참조 인수 범위: 실제 Python SEC 두 source의 parser/book 정규화→sec_status/export의 원 종류·개별 기준일을 입력 fixture6738B에 보존했다. 실제 native read-only SQLite→v1/v2 이행→계산/조회 응답 fixture39125B에서 자본400(2025-06-30)/주식수10(2025-09-30)/완료가100의 BPS40·PBR2.5와 보고 종류 WAVG/COMMON, 관측일2027-04-30을 구분했다. 숫자/종류 치환과 미래 원 기준일 보류·부재/손상 구분을 대조했다. 기존 재무 탭 SSR6601/6511B는 브라우저 픽셀/운영 자료·배포·실가동·원 진위/과거 availability/전체 CompanyAnalysis pin·실제 후보/경제성 증거가 아니다. KR/compact의 미보존 metadata를 source 이름으로 추측하지 않는다.
정리(SEC 참조): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-reference-metadata-20261002-ade20f35f2 · 33files/2625351B · root/entry reparse0·실행 모두 종료. 확인한 LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존·회수0B; 재시도/우회 없음. 이전 denied roots/공유 빌드·사용자 원본/변경 보존.
다음: 07:40 KST 뒤 KR 종목 클래스 부트스트랩(gen 4) → 상장폐지 종목 편입(`stock-migrate symbols history`) → 기업행위 과거 백필(DART 2015~ 이틀·KSD 2010~) → 원장 커밋·adjust-breaks 측정 → STR-25 최종 정리(구 매매 그래프 도달성 기반 삭제) 통합 → 전체 회귀 → 문서 → `deploy-20261005.ps1` -WhatIf → 배포 → 대표님 결정 반영 → Shadow.
결정 대기: A S04@1.1.0(무효화 청산·미체결 2/3트랜치 재무장·본진입 시 사다리·활성 시점) · B 존 기반 손절·사다리 · C 등급 사이징 배수(확신 등급 권장) · D 미장 임계(₩100억 → $10M ADV, UPSIDE_ROOM N/A) · E ACC 실가동 4건 · F 미장 8-K 악재 규칙 · G 2번째 KIS 시세 앱키·Shadow 전 VACUUM·영수증 7일 유지. 확정(09-29): 재시작 예산 10분 반환·감시기 6시간 2회(Shadow만) · 미장 R 제외 · 송신함 확인 행 7일 · SEC UA = 대표님 이메일 · 장외 세션 스캔 미반영 · 지평 임계 10점 유지 · 로고 현행. 확정(09-26): Shadow 자본 KR 20,000,000 KRW·US 15,000 USD(scale 4)·`quote_max_age_ns` 30 s · execd 신원 = 자격증명 보유 시만. 확정(09-27): 봉인 대신 러너 관리자 실행 · Shadow execd 대사 = 가상 장부 · 분석 요청 POST 는 접속 사용자 확인 없음(리드 판단) · 대량 데이터 JSON 저장 금지(전역 PRINCIPLES §1). 확정(10-03): 맥북 빌드·테스트 금지 · 마감 없이 완료 뒤 Shadow.

## backlog 요약
> generated by `scripts/aibrain/validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | KR 미시구조·수급 신호 후보 | backlog | P2 |
| AB-0003 | 청산·리스크 거버너 완성 | backlog | P1 |
| AB-0004 | DART·ECOS 외부 데이터 후보 | rejected | P2 |
| AB-0005 | Discord 운영·분석 표면 | rejected | P3 |
| AB-0006 | aibrain forward-evidence 강제 고도화 | rejected | P2 |
| AB-0007 | Discord 채널 환경 구성 | rejected | P3 |

> done: AB-0001, AB-0008, AB-0009

## 승인 대기

- 실주문·live 점화·토스 주문 API 구현(S5)·runner 재기동·env·kill 해제는 각각 대표님 별도 승인 대상(`PLAN.md` §6·§7).
