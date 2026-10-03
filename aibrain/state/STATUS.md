# STATUS — STOCKBOT V3 aibrain 커서

> 사람이 읽는 현재 실행 커서다. 계획 본문과 완료 로그를 복제하지 않는다(열린 작업 = `PLAN.md`, 완료 = `CHANGELOG.md`).
> backlog 표는 SSOT가 아니라 `scripts/aibrain/validate_state.py --fix-status`가 생성하는 view다.

## 커서

현재: **[2026-10-03 저녁 — S8 Rust 이관 진행 중. 본선(s2a-stockbot, push 없음)에 통합: STR-26 공시 A11 차단·악재 청산(Rust) · STR-24 지지저항 다중 존 + 차트 박스 · DAT-25 시장구조(BOS/CHoCH·OB·FVG·EQH/EQL·스윕·추세선, 관측 전용) · MEA-16 존/구조 조건부 빈도(N·Wilson CI·유효표본, KR 47만·US 94만 사건 lake 적재) · STR-4/25 S04@1.1.0 스타터+3트랜치(미활성, §3-3 등급 생산자 없어 스타터 미발화 → 2-C 진행) · STR-25 S1 구 Python 삭제 ≈4.6만 줄 + desk_sections(143MB JSON → 3MB SQLite) · DAT-24 수집기(KIS 시장·종목 관측, DS005 36종·예탁원·VI·US 권리·순위·추정실적) · 종목 마스터 부트스트랩+KRX 상장일(gen-2) · OPS-MON 러너 정지 원인(15초 전체 quick_check·IPC TRUTH 하루 110~140만 건·receipt 무기한) + 이관 후 lease 클레임 수정(d262b8e2). Windows 대상 테스트·UI 501 PASS. 맥북 미사용(대표님 지시).]**
정리(원 후보 조건): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-candidate-conditions-20261002-71c60fa971 ·1192files/30195733B ·root/entries reparse0·관련 실행/SSR server 종료. 확인한 LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B. 재시도·우회 없음. 이전 denied roots/shared 산출물/다른 변경 보존.
정리(Piotroski): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-piotroski-periods-20261002-0ad29fbfa7 ·195files/835214B ·root/entries reparse0·실행 및 SSR server 모두 종료. 확인한 PowerShell LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B. 재시도·우회 없음. 이전 denied roots/shared target/venv/node_modules/다른 변경 보존.
가동: 러너 정지(10-01 03:09 KST stockctl exit — 15초 quick_check 지연 → execd fence → 재오픈 228s > 300s 핸드셰이크; 감시기는 해당 사유 미대상). surface_refresh Disabled(주말, 대표님 승인). 새 예약작업 등록: KIS 관측 KR 19:20·US 08:10, DS005 19:40, 예탁원 20:00, VI 16:10, US 권리 07:10, 추정실적 20:10, 종목 프로그램·체결량 20:30, US 순위 07:00, edge 통계 KR 19:05·US 08:40(새 stock-analysis 배포 전제). `C:\stock\venv-desk` stockcore 113 바인딩으로 교체. 마지막 배포 2026-09-29 e3604ddd.
이번 인수 범위: SEC11/KR2 synthetic 생산자 사례167840B에서 Python writer/기존 SQLite additive 이행→Rust read-only staging→v1/v2 lake/old manifest·Parquet bytes 유지→실제 KR/US compute/commit→종목 financial_periods 원 proof/제외 사유·숫자 전달을 확인했다. 원 hash/통화/재무 값 변조 거절과 공시일 미확인/미래 제외·기간 충돌 마진 보류를 검증했다. 실제 Python staging CLI 표본 US11/v2/20047B·KR2/v2/16083B, US 재적재11 unchanged/added0/generation1이다. 기존 CompanyAnalysis/pin/v19 모델/position/원 packet/score/Rust 비교/재무 화면 연결은 보존했다. 새 upstream 원 응답 진위·당시 available_at·모든 재무 비율의 독립 검산·8500종목 성능/운영 새 화면/가동/경제성 증거는 아니다.
정리(SEC): SEC 작업 owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-sec-flow-20261002-9885b153fa · 2483files/11808341B · reparse0 확인 · 실행 모두 종료. PowerShell LiteralPath 삭제 한 번은 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존/회수0B; 재시도·우회 없음. 이전 denied roots/shared 산출물·다른 변경 보존.
정리(유니버스 재무): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-fundamental-receipts-20261002-a70de6622c · 619files/4600115B · reparse0/실행 모두 종료. 확인한 LiteralPath 삭제1회는 자동 승인 검토 blocked by policy로 프로세스 생성 전에 거절돼 보존/회수0B; 재시도·우회 없음. 기존 denied roots/shared 산출물 보존.
이번 밸류 인수 범위: 실제 native KR 연간 이익/분기 자본·세 보류/EUR·overflow·범위미확인, US cap-only와 같은 자본 행의 shares/다른 compact shares·통화 미확인을 저장/조회에서 대조했다. 영구 native export fixture76329B의 원 UTF-8/SHA를 Python/화면이 읽으며 결과/가격/판본 변조 거절·legacy 근거 부재를 확인했다. 기존 재무 탭 SSR 정상10485B/EUR10071B/overflow12145B/범위미확인10098B와 legacy137B다. 원 자료의 진위/전체 산식 독립 검산·과거 시스템 가용성·양수 BPS 전체 typed 인수·실제 기업 후보/경제성 증거가 아니다. Reference v1 미보존 metadata를 추측하거나 shares_basis 계약을 완화하지 않았다.
정리(밸류 입력): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-valuation-inputs-20261002-8548aa07c0 · 13files/141185B · root/entry reparse0·실행 모두 종료. 확인한 LiteralPath 삭제1회는 자동 승인 검토 blocked by policy로 프로세스 생성 전에 거절돼 보존/회수0B; 재시도·우회 없음. 이전 denied roots/shared target/venv/다른 변경 보존.
이번 SEC 참조 인수 범위: 실제 Python SEC 두 source의 parser/book 정규화→sec_status/export의 원 종류·개별 기준일을 입력 fixture6738B에 보존했다. 실제 native read-only SQLite→v1/v2 이행→계산/조회 응답 fixture39125B에서 자본400(2025-06-30)/주식수10(2025-09-30)/완료가100의 BPS40·PBR2.5와 보고 종류 WAVG/COMMON, 관측일2027-04-30을 구분했다. 숫자/종류 치환과 미래 원 기준일 보류·부재/손상 구분을 대조했다. 기존 재무 탭 SSR6601/6511B는 브라우저 픽셀/운영 자료·배포·실가동·원 진위/과거 availability/전체 CompanyAnalysis pin·실제 후보/경제성 증거가 아니다. KR/compact의 미보존 metadata를 source 이름으로 추측하지 않는다.
정리(SEC 참조): owned Temp C:\Users\ddolm\AppData\Local\Temp\sb6-reference-metadata-20261002-ade20f35f2 · 33files/2625351B · root/entry reparse0·실행 모두 종료. 확인한 LiteralPath 삭제1회는 프로세스 생성 전 자동 승인 검토 blocked by policy로 거절되어 보존·회수0B; 재시도/우회 없음. 이전 denied roots/공유 빌드·사용자 원본/변경 보존.
다음: 월 08:00 KST 전 — OPS-2(검사 분리·TRUTH 감소·receipt 보존) 통합 → release 빌드·배포(데스크 사본 stock-surface 동일 빌드, stock-analysis.exe.new 교체) → DB 백업(backup API, ~3.8GB) → 캐시 데우기 → start_timeout 900000(월요일) → 러너 기동·SERVING 확인 → desk_sections 시드·예약작업 등록·surface_refresh 삭제 → 데스크 → 감시기(재연결 실패 사유 Shadow 재기동 대상 추가). 진행 중 워커: 1-A2(데스크 투영 Rust), 2-C(§3-3 등급 생산자), OPS-2. 이후: U5 Shadow 즉시 vs 대기 비교, 이관 S3~S7.
결정 대기: ⓢ S04@1.1.0(스타터·사다리) — 무효화 시 청산 방식·미체결 사다리 재주문·본진입 시 사다리 처리·활성 시점 · ⓡ IPC TRUTH/receipt 설계·준비 판정 근거 변경(OPS-2 결과로 확정) · ⓟ ACC 실가동 4건(plan/STR.md STR-23: 발견 규칙·승격 입력·W1 이력·조건 ② 원천) · ⓘ 2번째 KIS 시세 앱키 발급(대표님, 설정은 리드) · 확정(09-29): 재시작 예산 10분 반환·감시기 6시간 2회(Shadow만) · 미장 R 제외 · 송신함 확인 행 7일 · SEC UA = 대표님 이메일 · 장외 세션 스캔 미반영 · 지평 임계 10점 유지 · 로고 현행 · ⓐ IN→check 매핑(W6 판단분) 검토 · superseded 대체 check ⓑ PressureGate 임계·예산(IN-0044) ⓒ L13 capsule 축(RNG 없는 run 의 seed 등) ⓓ R7 커널 롤백 전체 아티팩트 요구 ⓕ 마일스톤 교차 검수 시점 ⓖ 디스크(`C:\pt` 70GB·GPT target 27GB·Temp·Downloads, 대표님 직접). 확정(09-26): Shadow 자본 KR 20,000,000 KRW·US 15,000 USD(scale 4)·`quote_max_age_ns` 30 s · execd 신원 = 자격증명 보유 시만. 확정(09-27): 봉인 대신 러너 관리자 실행 · Shadow execd 대사 = 가상 장부 · 분석 요청 POST 는 접속 사용자 확인 없음(리드 판단) · 대량 데이터 JSON 저장 금지(전역 PRINCIPLES §1).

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
