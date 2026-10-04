# STATUS — STOCKBOT V3 aibrain 커서

> 사람이 읽는 현재 실행 커서다. 계획 본문과 완료 로그를 복제하지 않는다(열린 작업 = `PLAN.md`, 완료 = `CHANGELOG.md`).
> backlog 표는 SSOT가 아니라 `scripts/aibrain/validate_state.py --fix-status`가 생성하는 view다.

## 커서

현재: **[2026-10-04 오전 — S8 Rust 이관·완전 업그레이드 진행 중(마감 없음, 완료 뒤 Shadow). 10-03~04 본선 통합: 러너 = STRATEGY 정본(⑥ 격자·③.42·⑥.5 피라미딩·VI 실시간·조기청산 ①③·사이징 3축·참여율, 대조표 `plan/impl/strategy-conformance.md`) · 구 Python 최종 정리(가동 폐포 밖 삭제, 태그 edge Rust) · HIST·2-G·CLEAN·이관 계보 · 차트 KST · 테스트 상태 루트 격리. 검증: Rust 워크스페이스 4,794 통과·clippy·fmt 0(10-04 06시 기준, 이후 커밋은 crate 단위) · pytest 실패 0 · vitest 524.]**
정리(원 후보 조건): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-candidate-conditions-20261002-71c60fa971 ·1192files/30195733B ·root/entries reparse0·관련 실행/SSR server 종료. 확인한 LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B. 재시도·우회 없음. 이전 denied roots/shared 산출물/다른 변경 보존.
정리(Piotroski): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-piotroski-periods-20261002-0ad29fbfa7 ·195files/835214B ·root/entries reparse0·실행 및 SSR server 모두 종료. 확인한 PowerShell LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B. 재시도·우회 없음. 이전 denied roots/shared target/venv/node_modules/다른 변경 보존.
가동: 러너 정지(Shadow 는 업그레이드 완료 뒤) — 10-04 22:11 재부팅 뒤 로그온 자동 시작이 09-29 설치본 러너를 띄워 22:41 `stockctl stop`(감사 경로)으로 내림 · `C:\stock\bin\stack-boot.cmd` 러너 줄 보류(`rem HELD`, 백업 `.bak-20261004`, Shadow 승인 때 복원). 데이터: KR 보드 2010~ 3,600일 · 미장 원장 829만 행 · Tiingo 2010~ 136종목(파리티 부족 34종목 = 10-06 09:30 재실행 예약) · 종목 마스터 KR gen 5 · DART 기업행위 2015~ 완료, KSD 2010~ 진행 중(1회성 작업 `STOCK OneOff hist ca backfill`). 예약작업: KOFIA 08:05·예탁원 대차 19:50·`us_market_daily` 화~토 07:45·tag_edge KR 19:00/US 화~토 08:50. 배포 10-04 22:45 부분(`deploy-20261005.ps1 -Step b,c,d,e,f,g,j`, 릴리스 31dcbb64: 바이너리·데스크·deploy init, 백업 `C:\stock\backup\pre-deploy-20261005`) — 러너 기동 h·desk_sections i 미실행이라 DB 는 runtime 세대 10·execution 5 그대로(첫 러너 기동 때 16·8 이관), 데스크 러너 패널 = "세대 불일치" 표시(정상). 감시기 다시 켬(STOPPED 은 안 건드림). 예약작업 80개 stock-launch 전환(보관 `archive-relaunch-20261004-225335`) · stockcore 3 venv(.venv·venv-desk·venv-dev) 교체(휠 `C:\stock\wheels\31dcbb64`). 신규 예약: screen_inputs KR 평일 21:30·US 매일 10:00 · kr_status 평일 07:40 · (꺼둠, Shadow 기동 때 켬) kr_status_hot·disclosures_kr·disclosures_us. 1회성 `STOCK OneOff tiingo ca backfill`(Tiingo 기업행위 136+123 → US 원장 commit, 10-04 23:00~ 약 5.4시간).
이번 인수 범위: SEC11/KR2 synthetic 생산자 사례167840B에서 Python writer/기존 SQLite additive 이행→Rust read-only staging→v1/v2 lake/old manifest·Parquet bytes 유지→실제 KR/US compute/commit→종목 financial_periods 원 proof/제외 사유·숫자 전달을 확인했다. 원 hash/통화/재무 값 변조 거절과 공시일 미확인/미래 제외·기간 충돌 마진 보류를 검증했다. 실제 Python staging CLI 표본 US11/v2/20047B·KR2/v2/16083B, US 재적재11 unchanged/added0/generation1이다. 기존 CompanyAnalysis/pin/v19 모델/position/원 packet/score/Rust 비교/재무 화면 연결은 보존했다. 새 upstream 원 응답 진위·당시 available_at·모든 재무 비율의 독립 검산·8500종목 성능/운영 새 화면/가동/경제성 증거는 아니다.
정리(SEC): SEC 작업 owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-sec-flow-20261002-9885b153fa · 2483files/11808341B · reparse0 확인 · 실행 모두 종료. PowerShell LiteralPath 삭제 한 번은 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B; 재시도·우회 없음. 이전 denied roots/shared 산출물·다른 변경 보존.
정리(유니버스 재무): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-fundamental-receipts-20261002-a70de6622c · 619files/4600115B · reparse0/실행 모두 종료. 확인한 LiteralPath 삭제1회는 자동 승인 검토 blocked by policy로 프로세스 생성 전에 거절돼 보존/회수0B; 재시도·우회 없음. 기존 denied roots/shared 산출물 보존.
이번 밸류 인수 범위: 실제 native KR 연간 이익/분기 자본·세 보류/EUR·overflow·범위미확인, US cap-only와 같은 자본 행의 shares/다른 compact shares·통화 미확인을 저장/조회에서 대조했다. 영구 native export fixture76329B의 원 UTF-8/SHA를 Python/화면이 읽으며 결과/가격/판본 변조 거절·legacy 근거 부재를 확인했다. 기존 재무 탭 SSR 정상10485B/EUR10071B/overflow12145B/범위미확인10098B와 legacy137B다. 원 자료의 진위/전체 산식 독립 검산·과거 시스템 가용성·양수 BPS 전체 typed 인수·실제 기업 후보/경제성 증거가 아니다. Reference v1 미보존 metadata를 추측하거나 shares_basis 계약을 완화하지 않았다.
정리(밸류 입력): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-valuation-inputs-20261002-8548aa07c0 · 13files/141185B · root/entry reparse0·실행 모두 종료. 확인한 LiteralPath 삭제1회는 자동 승인 검토 blocked by policy로 프로세스 생성 전에 거절돼 보존/회수0B; 재시도·우회 없음. 이전 denied roots/shared target/venv/다른 변경 보존.
이번 SEC 참조 인수 범위: 실제 Python SEC 두 source의 parser/book 정규화→sec_status/export의 원 종류·개별 기준일을 입력 fixture6738B에 보존했다. 실제 native read-only SQLite→v1/v2 이행→계산/조회 응답 fixture39125B에서 자본400(2025-06-30)/주식수10(2025-09-30)/완료가100의 BPS40·PBR2.5와 보고 종류 WAVG/COMMON, 관측일2027-04-30을 구분했다. 숫자/종류 치환과 미래 원 기준일 보류·부재/손상 구분을 대조했다. 기존 재무 탭 SSR6601/6511B는 브라우저 픽셀/운영 자료·배포·실가동·원 진위/과거 availability/전체 CompanyAnalysis pin·실제 후보/경제성 증거가 아니다. KR/compact의 미보존 metadata를 source 이름으로 추측하지 않는다.
정리(SEC 참조): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-reference-metadata-20261002-ade20f35f2 · 33files/2625351B · root/entry reparse0·실행 모두 종료. 확인한 LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존·회수0B; 재시도/우회 없음. 이전 denied roots/공유 빌드·사용자 원본/변경 보존.
다음: Shadow 기동 때 함께 할 일 = stack-boot 러너 줄 복원 · 꺼둔 예약 3개 켜기 · deploy 단계 h·i·k. 새 결함: ① human IPC 2초 기한 vs 러너 틱 4.5~5초(host_observe)·틱당 명령 1건 → `stockctl stop` 1회는 대부분 시간 초과(이번 6회 재시도), 배포 스크립트 Stop-Stack·Rollback 도 1회만 보냄 ② 토스 읽기 FX 6시간 신선도 → 주말 내내 NAV 없음(`FX_UNUSABLE`) — 외환 세션 기준 신선도 설계 필요 ③ 달력 끝 2026-12-31(88일, 90 미만 경고) — 2027 특수 세션 근거 뒤 연장. 통합 완료: 모의투자 U5c(ca9c5bb6·ac9012df). Shadow 는 대표님 10-04 체크리스트 전부 완료 뒤(검색식·전략·자동매매·모의투자·토스 읽기·종목분석·데이터 완전성·데스크↔자동매매 대조). 점검 보고서 C:\t\audit\{screeners-strategies,desk-vs-runner,autotrading-e2e,toss-and-analysis}.md. 이 레인 작업 묶음(메모리 탓 동시 ≤3): U4 모의 계좌별 intent(진행) · 입력 생산자(검색식 재무·수급·공매도·실적·테마, 관리·투자경고 지정, 악재 공시 300초 폴링, 매크로 창)(진행) · 운영 정리(달력 연장·로그 회전·ACC JSON→lake·desk_sections 등록 준비)(진행) → 데스크 안전 표시 = Rust 러너 DB·동결 구 스캔 화면 교체·모아가기 거부 표시 → 러너 결정 근거(사이징 곱수·레짐·RVOL·VI) 데스크 투영 → 러너 결측 기록 보강(사이징 곱수·스타터 지지·섹터 미분류)·매크로 0.5배·장중 지정 게이트·공시 폴링 소비 → 검색식 러너 연결(감지기 → 후보 생성, 국장 유니버스 하한, 거래대금 28.07억 재교정, 패키지 등록·활성 경로) → 미장 공백(30·60분봉, 보유일 상한) → 전체 회귀 → 배포. 분담: 검색식 설계·측정 = stockbot-v3-0b, 모의투자 = stockbot-v3-dd(paper-lane 병합 예정), 토스 읽기·미장 유니버스 v2 = stockbot-v3-65.
결정 대기: 확정(대표님 10-04, 모의투자 레인 세션 경유): J 피라미딩 파라미터 패키지 편입 · K 집중관찰 구간(근접 트리거 단계적 관찰 — 시나리오별) → 구현 중 · A 무효화 청산 = 확실하면 청산(평단 밑 손절·위 익절/본절), 기준은 스캔 전략·차트 패턴·종목 성격별로 구체화, 2·3차 구간 정상 눌림을 무효화로 오판 금지 · N 초기 손절 = 진입 무효화 지점(널널하게, 그 안에서 3차까지 평단 낮춤), RR 사전 거절 완화 방향 → A·N 은 무효화 스키마 설계안(모의투자 레인 작성) 뒤 착수 · C 등급 배수 현행 유지(Shadow 보고 결정) · P VI 보류(제도·실증 조사 중, 현 §5-1 게이트 유지) · 모의투자 주문 경로·데스크 탭 승인(별도 세션 소유). 남은 결정: B 존 기반 손절·사다리(A·N 과 함께) · D 미장 임계·미장 레짐 지수 · E ACC 4건 · F 미장 8-K 악재 · G 2번째 KIS 시세 앱키·VACUUM·영수증 7일 · H 레버·TP 변조 · I ⑥.6 재시나리오 · L 추격 강등·즉시/대기·리테스트 사다리 · M 스프레드 기준 · O 코스닥 지수 수집 · Q 호재 공시 가중 · R 연구 프리미티브 유지. 확정(09-26~10-03): Shadow 자본 KR 2천만·US $15k · 재시작 예산 10분·감시기 6시간 2회 · 송신함 확인 행 7일 · SEC UA = 대표님 이메일 · 대량 JSON 금지 · 맥북 빌드·테스트 금지 · 마감 없이 완료 뒤 Shadow.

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
