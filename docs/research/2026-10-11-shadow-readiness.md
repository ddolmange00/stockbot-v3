# Shadow 가동 준비도 — 자동매매 경로 점검과 DB 사본 리허설

작성: 2026-10-11, 세션 33(PM 97 배정 "Shadow 준비 엔지니어링"). 대상: `scripts/ops/deploy/deploy-20261006.ps1`의 Shadow 단계(`-Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart`)를 다음 설치본(fd444624, runtime 세대 21·execution 8) 위에서 실행하는 일.

이 문서는 점검·리허설 기록이다. 러너 기동·예약작업 변경·운영 DB 쓰기·설치는 하지 않았다(PM 97·정민님 몫). 판정 = READY(증거로 확인) · BLOCKER(Shadow 시작 전에 닫아야 함) · OWNER(정민님 결정·키·승인 필요). 코드 존재·테스트 통과·실제 가동·경제성은 서로 대체하지 않는다.

> 상태(2026-10-11 16시 이후): 정민님 결정(결정 문서 f2d632d0) — **카탈로그 22종 + D3 를 러너 발굴·셋업별 시나리오·진입 방식·데스크 차트에 연결한 뒤 Shadow·모의 시작**(STR-31, 계약 = `plan/impl/STR-31-setups.md`). Shadow 는 1~2주 뒤로 간다. 그래서 DB 사본 전체 리허설(이관 시간·러너 메모리·재시작)은 셋업 반영 설치 뒤 Shadow 직전에 하고, 이 문서는 지금까지의 판정·결함 수정·절차로 확정한다. 리허설 스크립트는 준비만 됐다(§3, 미실행).

## 1. 결론

1. **Shadow 시작을 지금 막는 것**: ① 항목 1 — 정민님이 Shadow 선행 조건으로 정한 셋업 22종 + D3 의 러너 연결(STR-31 진행 중: WP-A 커널·WP-B 규칙/팩토리·WP-C 러너 셋업 사실·발견이 본선 반영 — WP-C 는 레이크 스캔과 KR·US 일치 시험 통과; WP-D 진입·자본·러너, WP-E 데스크 남음) ② 항목 8 — 데스크에 안 보이는 러너 판단 7(5a 3·4단계, 4단계는 러너 변경) ③ 항목 7 — 필수 8종 Capability 판정이 한 번도 측정되지 않음(준비도 탐침 KR·US 1회) ④ §4.2 `active_runtime.json` 오래된 pid — 생성 시각 대조가 본선에 있음(9c0c533c, 시험 통과), 다음 설치에 들어가야 효력(그 전이면 보관 이름 이동).
2. **배포 절차의 결함 — 수정함**: step h 가 엉뚱한 로그를 읽어 SERVING 직후 멈추던 문제(§4.3, acc04a7c·2a7eb23f), o·h 직전 구 데몬 인터프리터 사전 점검(§4.1 (다-3)), 롤백이 Shadow 를 서빙한 적 없는 직전 릴리스를 자동 기동하던 문제(`-RollbackNoStart`). 97 이 본선에 cherry-pick 한다.
3. **정민님이 오늘 정한 것으로 해소**: 개발 Python = 저장소 밖 `C:\stock\venv-dev` + 훅(§4.1). 대조표 '결정 대기' 8건 중 7건은 이미 결정돼 있었다(§2.1, 문구 정정 5b390d07).
4. **실행 방식 조건**: Shadow 단계는 관리자 PowerShell 에서(§4.4 — 비승격 `stockctl start` 가 작업 저장소 스캔에서 거부됨을 2026-10-11 16:5x 시험으로 확인: 봉인 뒤 Windows 가 고친 정의 1건, 그 파일은 같은 날 16:20 에 다시 바뀜).
5. **soak(120 h) 를 세려면 Shadow 시작과 별도 조건이 있다**(§3.8): 모든 자식 재시작 0·시계 건강·한 boot_id(재부팅 금지 — 이 호스트는 커널 풀 누수로 재부팅이 필요해진다)·메모리 예산 512 MiB(과거 US 135 종목 때도 721~807 MiB 로 초과, 지금 US 2,549) — 그리고 120 h 표본을 판정할 운영 진입점이 아직 없다.
6. **READY**: 토스 읽기(항목 5) · 수집기·broker_view 단독 → 러너 소유 전환(§3.7) · 종목분석(항목 6, KR 은 다음 실행 관측) · 세부 전략 구현·대조(항목 2, 열린 결정 = conviction 정의 1건, 비차단).

## 2. 정민님 Shadow 가동 조건 8항목 — 자동매매 경로 판정표

조건 원문(2026-10-04): 미장·국장 검색식 · 세부 전략 · 자동매매 · 모의투자 · 토스 실거래 읽기 · 종목분석 · 자동매매가 필요한 데이터 전부 · 데스크↔자동매매 누락 없음(데스크에만 별도 구현 없음).

| # | 항목 | 근거(파일:줄 · 실행 결과) | 판정 | 막는 것 | 근거 출처 |
|---|---|---|---|---|---|
| 1 | 미장·국장 검색식(러너 스캔·유니버스) | 러너 발견 = S04 의 `D1_BREAKOUT_DETECTORS_V1` 두 화면(52주 모멘텀·박스 돌파: `rust/stock-host/src/composition/derive.rs:49`, `rust/stock-data/src/structure/breakout.rs`). 정민님 10-04 지시 "검색식 2개뿐인 건 말이 안 된다 → 근본 형태 × 검색식 여러 개"의 확장 설계(`docs/research/2026-10-04-scan-setups/`)는 `[R]` 오프라인 측정이고 러너에 없다. 유니버스(5ac7ef4f 설치 step f 의 deploy init 리허설 출력, `C:\stock\tmp\deploy-20261011b\deploy-init.txt`): KR = `LAKE_D1` 2,854 종목(2025-06-02..=2026-10-08, D1 1,346,745행, ≥60봉 2,787·≥252봉 2,668), US = `US_LIQUIDITY_FLOOR@2026-10-06` 2,549 종목(D1 3,066,350행, ≥60봉 2,541·≥252봉 2,467; 정민님 정정 "하한 뒤 2~3천이면 됨"과 맞음; 설치 step f 가 다음 세션 유효 판본으로 갱신) · 기준지수 KOSPI·SPY 각 501봉 → 발견 유니버스 게이트(KR 시총·거래대금 하한·HARD 지정, US 시총·거래대금 하한) | **BLOCKER**(정민님 결정 2026-10-11 16시) | **갱신**: 정민님이 "카탈로그 22종 + D3(하락추세 지지선 분할) 전부 러너 발굴·셋업별 시나리오·진입 방식·데스크 차트에 연결한 뒤 Shadow·모의 시작"으로 정했다(결정 문서 f2d632d0, STR-31, 작업 WP-A~F — 33 = WP-C 러너 발굴). 아래는 그 전 판단 기록: 정민님 결정 이력이 순서를 이미 정했다: 10-06 "검색식 4가지 권고대로"(진입선 거리 상한 0.5 ATR·H2 관찰·하한 KR ₩50억/US $1천만 유지·기저율 누적 — "러너 연결은 STR-29 축과 함께"), 10-08 "12번 전략 항목(미장 검색식 원화 문턱·추격 강등·…)은 **Shadow 가 돌아가는 것을 확인한 뒤** 연구·조사하며 들어간다"(`docs/research/2026-10-05-owner-decisions.md` 10-06·10-08 절). 권장 = 두 화면(S04 1.4.0)으로 기반 측정 운전을 시작하고 검색식 확장은 c2 패키지 연구 → 새 버전. 10-04 조건 문구("검색식 완벽 세팅")와 이 순서가 같은 뜻인지만 정민님 확인 | 33 |
| 2 | 세부 전략(S04_SWING_BREAKOUT 1.4.0) | 정본↔러너 대조표 `plan/impl/strategy-conformance.md` 115행: PRESENT 58 · IMPLEMENTED 38(+부분 1) · NOT_READY 7 · DIFFERENT 5 · N/A 6. NOT_READY = 4.7 등급 C 강등 만료 · 4.18 종목 성격 스케일 · 6.2 conviction `grade_mult`(정본 6축 vs 코드 3축) · 6.13 KOSDAQ 지수 원천 · 6.14 ACC 사이징(ACC 퇴역으로 무관) · 7.11 재시나리오(정본 미정의) · 7.46 과열 조임(측정상 이득 없음). DIFFERENT = 5.18 spread 평탄 50 bp · 5.19/5.20/5.27 추격 강등·IMMEDIATE/QUEUE·리테스트 사다리 · 11.2 반사실 시뮬. 1.4.0 = STR-28 구조 손절 사다리·구조 불타기(7.40~7.49 IMPLEMENTED, [U] 값은 Shadow 에서 처음 잰다고 패키지에 명시) | **READY** · OWNER 1건(비차단) | 대조표 '결정 대기' 8건 중 7건은 정민님이 이미 결정·순서를 정했고, 열린 것은 conviction 등급 정의 1건(지금 `grade_mult` = 1.0 중립 → Shadow 를 막지 않음). 목록 = §2.1 | 33 |
| 3 | 자동매매(스캔→후보→시나리오→진입→사이징→PM→would-submit) | 연구 수직 인수 `rust/stock-host/tests/research_run.rs`(같은 production composition 축소판: S04 발견→진입→부분체결→PM→청산 회계→새 폴더 복원, Shadow venue Realistic arm) — 게이트 5826d528 release 5/5, fd444624 게이트 실행 중. 실제 lake 위 부팅: 설치 step f 의 deploy init 리허설이 매 설치마다 `Runner::boot` 를 실 lake 로 통과(5ac7ef4f: 158 s, KR 2,854·US 2,549 종목 D1 이력 적재, 장중 시드 KR 2,653·US 2,546). 계약 공백(실돈 위험 아님, 2a): execd 쪽 kill 래치 `ShadowExecutionAdapter::set_kill` 호출처 0(`shadow_adapter.rs:854`) — kill 은 runtime 의 매수 승인 거부·러너 취소로만 집행 | **BLOCKER**(범위) | 정민님 16시 결정으로 Shadow 의 자동매매 = 셋업 22종 + D3 의 발굴·시나리오·진입 방식(T1~T6·T4 사다리)·자본 순서(측정 기대값 순 + 셋업별 동시 보유 상한) — WP-A~E 구현·게이트 뒤. 그 설치 뒤 DB 사본 리허설(§3.2~3.6)로 이관 시간·러너 메모리·재시작을 잰다 | 33 |
| 4 | 모의투자 매매(KIS PAPER) | 2a 런북 [paper-keyday-runbook](2026-10-11-paper-keyday-runbook.md)(855febd1·5c8950c5). `env/kis-paper.env` 없음(이름만 확인, 값 안 읽음) → 정민님이 템플릿 `env/kis-paper.env.example` 로 작성. `C:\stock\etc\deploy.toml` 에 `[[paper]]` 미선언(모의 예외 줄만 있음, 240행) — 97 결정 = 다음 설치에 포함(선언 블록 = 런북 §3, LIVE-13 예시 경로는 이 PC 에 없음). `kis-paper-probe` 미설치·실측 안 함(설치 시작 때 `[[paper]]` 가 있어야 step a 가 probe 와 `kis-paper-order` execd 를 빌드, `deploy-20261006.ps1:247-253`). U4 러너 계좌별 intent 본선(c438396f, runtime 세대 16)·U5c 배선(ca9c5bb6·ac9012df). 키가 없으면 venue DISABLED·러너가 그 계좌만 빼고 Shadow 는 READY(설계, 테스트 `a_paper_account_declared_before_its_key_is_off_and_shadow_is_ready`, `plan/LIVE.md:29`). 대회 10-12~11-20, 참가 신청 ~10-31, 신청 다음 영업일부터 집계 | **OWNER**(Shadow 는 막지 않음) | 정민님: 모의/대회 키 파일 · AI리그 참가 신청. 97: `[[paper]]` 선언을 설치 시작 전에(빌드가 그때 결정됨). SUBMIT=1 전 결정 3건(런북 §10: stock-human 이 모의 계좌를 서비스하지 않음 · SUBMIT=0 이면 보호 청산도 거부 · '한 번만 보냄' HTTP 시험이 게이트 밖). 10-12 첫 주문은 오늘 밤 키+설치+Shadow 기동+SUBMIT=1 이 모두 될 때만 | 2a |
| 5 | 토스 실거래 읽기(broker_view) | broker_view 단독(`\STOCK\STOCK Broker view standalone`, pid 12632): 마지막 동기 성공 2026-10-11 14:38:28 KST, 10-06 02:13 이후 성공 4,116·실패 2(10-11 00:02·00:07 토스 HTTP 500, 다음 주기 회복; `C:\stock\logs\broker-view-standalone.log`). `toss_account.sqlite` 14:41 스냅샷 LIVE·관측 155초(기준 300초, `account_toss.rs:66`). 데스크 `/api/v1/account` ↔ 저장소 snapshot_id·예수금·시장별 평가·NAV 일치(2a 실측, 금액 미출력). 러너 소유 전환: 단독 감독은 `stockctl start` 에 스스로 물러남(`collector_standalone.py` 3번, `stockctl.owner.json` pid 확인), stockctl.toml `[broker_view]` 인자 = 같은 env/salt | **READY** | 비차단 결함 1: 데스크 원화 환산 NAV 곡선이 미장 보유 평가를 빠뜨림(저장 스냅샷 212개 모두 `market_krw=0`, `ledger.rs:450-499`, 97 지시로 수정 예정). 클래스주 표기는 미관측 그대로(현재 US 보유 1건은 클래스주 아님). Shadow 기동 뒤 `stock-broker-view.exe` 가 1개인지 확인(§5) | 2a · 33 |
| 6 | 종목분석 | US 정상: 최근 저장 분석 10-10 21:25 UTC(BTI)·NVDA 10-10 12:44 UTC(5a). KR: 10-08부터 OpenDART corpCode 점검(status 800 → 10-11부터 302)으로 전부 실패 → fb63f166(800 폴백)·52881035(HTTP 오류 시 30일 안 마지막 정상 맵) 본선 반영(저장소 Python, 즉시 적용). 52881035 뒤 1회 실행 005930 성공 `analysis_0a8e03cec08b54a8d32eacc0`(10-11 00:11 UTC). 데스크 요청 마지막 기록은 09:07 KST 실패(52881035 이전, `data/state/logs/analysis_requests/2026-10-11.log`), 다른 KR 종목은 10-08 분석 그대로 | READY(관측 대기) | 다음 KR 배치 또는 데스크 요청 1건 성공 관측. 러너 판단 입력이 아님(데스크 표시) | 5a |
| 7 | 자동매매가 필요한 데이터 | af [runner-data-readiness](2026-10-11-runner-data-readiness.md)(9c1be427). **러너 판정(Capability)** S04 필수 8종 × KR·US 전부 NOT_MEASURED — 판정 도구(stock-research 준비도 탐침, `scripts/run_data_completeness.py --readiness-bin`)가 옵트인이라 한 번도 안 돌았다. **lake 입력**은 충족: D1 KR 10-08(10-09 한글날 휴장)·US 10-09 봉까지, 이력 KR 508·US 528 세션(D1 252·W1 20·등급 창 445/501 충족), M1 시드 KR 99.98 %·US 99.14 %, 완결성 리포트 KR_2026-10-09·US_2026-10-09(US 는 10-05부터 매일 — 10-08 문서의 '부재'는 데스크 결함, 121e0e2e). SESSION.ACTIVITY = 개장 전 부팅에서 `live_tape_only`(설계), 첫 체결 뒤 READY. 이음매: 러너는 마지막 cut 뒤 봉만 읽음(`derive.rs:1817`, fail-closed) — US 의 설명 안 된 이음매·달력 공백은 cut 이 아니라 가로질러 읽힘(`derive.rs:95-101`). F2 B(배치 사이 배당 되돌림, 창 안 8,993행·최대 3 %)는 다음 cargo 슬롯, US 이관 행만 있는 레인 177. LIVE-12 전 단계 fd444624 포함. runner_inputs 3작업 = 실행 이력 0(설계상 step m 이 켬, 없어도 fail-closed). features `kr_status` 최신 10-09 07:42(2,719종목), 러너는 그날 관측만 씀(`runner.rs:5716`) → 매 거래일 07:40 작업이 단일 의존 | **BLOCKER** · OWNER | BLOCKER = 준비도 탐침 KR·US 1회(설치 뒤 97 1회성 작업, 저장소 `.env` 를 읽어 세션 실행 불가; af §7 명령) → 8종 판정 READY 확인. OWNER = ARIS(Aris Water+Aris Mining 이 252 창에 섞임)·B(Barnes→Barrick, 존이 옛 가격대) 레인 분리 전 유니버스 제외 vs 사건 행 · 선택 `SECTOR_RS.MAP` 미결합(늘 DEGRADE_GRADE) · KR 거래 종목 46(리츠·펀드·KDR·900xxx)은 kr_status 생산 대상 밖 → 영구 NOT_READY · trial 라벨 `corporate_action_revision` 09-26 고정. 권고 = Shadow 전 runner_inputs `--dry-run` 1회(키 → 97) | af · 33 |
| 8 | 데스크↔자동매매 누락 없음 | 대조 감사 1판 [desk-runner-parity](2026-10-11-desk-runner-parity.md)(f502e93a): 러너 판단 요소 40 중 **안 보임 7**(유니버스 제외·KR 유동성 하한·추가 차단·escalation·focus/skipped = `SHADOW_RUNNER_TICK` 로그만 · re-arm·LIVE-12 기업행동 보류 = sidecar · 구조 손절 사다리 다음 칸) · **결정 기록에서만 6**(A2/A3-5/A11/A16/VI/스프레드의 '지금 상태' 표면 없음) · 참조 계좌 계획에서만 4. 데스크 전용 파생 2: 호가 매수 비중 = 막대 폭(값 표시 없음, 그리기로 재분류) · 컨센서스 '평균까지 거리 %' = 792b0825 로 제거(wk/5a-parity, 본선 미반영). 5a 수정 단계: 3단계(sidecar 표면, 러너 변경 없음) 진행 중 · 4단계(러너 관측 로그 `runner_observations`, LADDER_FACTS — **러너 변경**) 미착수 · 5단계(`ui.runtime_gates.v1` 게이트 미리보기) 미착수 | **BLOCKER** | 안 보임 7 = 5a 3·4단계(4단계는 러너 코드 변경 → 게이트·설치 한 번 더). 결정 기록에서만 6 을 '누락'으로 볼지(5a 제안 = PARTIAL) 는 97 판단. 데스크 전용 구현 없음 = 792b0825 병합 뒤 READY | 97(f502e93a) · 5a |
| + | 운영 전제: 부팅 인벤토리·배포 절차·soak 시계 | §4.1 저장소 인터프리터 = 정민님 결정으로 해소(venv-dev + 훅) · §4.2 오래된 manifest pid = 생성 시각 대조 본선 반영(9c0c533c, cutover 20/20) · §4.3 step h 로그 = 수정, 본선 반영(e540cb2f·b604384b) · §4.4 비승격 첫 부팅 = 거부 확인(봉인 뒤 Windows 가 고친 정의) · §3.8 soak = 재시작 0·시계·boot_id·메모리 512 MiB·판정 진입점 없음 | READY(§4.2 코드, 설치 뒤 효력) · OWNER(§4.4 관리자 실행, §3.8 soak 시작 조건) | §4.2 다음 설치(그 전 Shadow 면 97 의 보관 이름 이동) · §4.4 Shadow 단계 관리자 실행 · soak 판정 산출기(OPS-18) | 33 |

### 2.1 항목 2 — 대조표 '결정 대기' 8건의 현재 상태

`plan/impl/strategy-conformance.md` '대표님 결정 대기' 중 열린 표기(1·3·4·6·7·10·11·14)를 정민님 결정 기록(`docs/research/2026-10-05-owner-decisions.md`, 10-06·10-08·10-10 절 — 10-08 "나머지도 쭉 권장대로", 10-10 "결정해야 할 거는 권장대로")과 대조했다. 대조표·정본 문구가 결정을 따라가지 못한 곳 2(6.3/6.4, 정본 §5-1 스프레드)는 97 지시로 5b390d07 에서 정정했다(문구만).

| # | 무엇(대조표 번호) | 상태 | 권장·Shadow 에서의 동작 | 근거 위치 |
|---|---|---|---|---|
| 1 | conviction 등급 정의(6.2 `grade_mult`, 4.7 등급 C 강등 만료): 정본 §3-3 6축 vs 정본이 가리키는 코드 3축 | **열림** | Shadow 는 지금처럼 `grade_mult` = 1.0(중립, 결정 테이프에 `grade_mult` 각인)으로 시작 — 진입 수·크기에 영향 없음. 정의는 c2 패키지 연구에서 10-07 승인 '선정 품질 축'(관측 태그 가중 0 → 측정 → 승격, STR-30)과 함께 정한다 | conformance 6.2·4.7 |
| 2 | 추격 강등·즉시/대기·리테스트 사다리(5.19·5.20·5.27) | 결정됨(순서) | 10-08: 전략 항목은 Shadow 확인 뒤 연구. Shadow 는 현행(트리거 봉 종가 확인 + 계열별 추격 상한 지정가 DAY) | 결정 문서 #7·10-08 절, `docs/research/2026-10-08-strategy-items-codex.md` §7 |
| 3 | 활성화 스프레드 tier 표(5.18) | 결정됨 | 50 bp 단일 유지 + 문서 정정(정본 §5-1 의 '미상 tier 25 bp [코드]' 문구 → 5b390d07 정정) | 결정 문서 #15, `plan.rs:407` `MAX_SPREAD_BP` |
| 4 | US 사이징 레짐·변동성 지수(6.3·6.4) | 결정·구현됨 | 10-06: 섹터별 기준(Technology·Telecommunications = QQQ, 나머지 = SPY), vol 목표 = 기준별 장기 중앙값(`regime_basis.v1.json` 1.3.0: KOSPI 14.0·SPY 12.4·QQQ 16.2). 대조표 6.3·6.4 의 낡은 "US = 1.0" 문구 → 5b390d07 정정 | 결정 문서 10-06 절, `composition/regime_basis.rs` |
| 5 | KOSDAQ 지수 원천(6.13) | 결정됨 | 일봉만 먼저 수집(가중 0). Shadow 에서 KOSDAQ 종목은 KOSPI 레짐·변동성(레거시의 피드 부재 폴백과 같음) | 결정 문서 #16 |
| 6 | RR 1.5 미만 곱수(5.14) | 결정됨([U]) | ×0.5 [U] 사전값 승인. S04 는 목표가가 없어 지금 효과 없음 | 결정 문서 #11 하위 값 |
| 7 | 트랜치 가중(4.12) | 결정됨([U]) | 3개 이하 균등·4개 = 3:2:2:2 [U], Shadow 표본으로 조정 | 같은 곳 |
| 8 | 종목 성격 스케일(4.18) | 결정됨([U]) | 처음엔 단일값, Shadow 거절 사유 표본 뒤 tier | 같은 곳, 정본 §4-1 |

## 3. DB 사본 리허설

### 3.1 격리 배치

| 무엇 | 운영 | 리허설 | 왜 |
|---|---|---|---|
| 상태 폴더 | `C:\stock\state` | `C:\t\33-shadow\state` — `runtime.sqlite`(gen 10)·`execution.sqlite`(gen 5)·`human.sqlite` 를 설치 직전 백업에서 복사, 각 sha256 = `backup_manifest.json` | 운영 DB 를 열지 않는다. `stockctl.children.json`·`owner.json` 같은 감독 기록은 복사하지 않는다(남의 pid 를 거두지 않게) |
| 바이너리 | `C:\stock\bin` | `C:\t\33-shadow\bin` 사본(sha 동일) | 운영 이미지를 쥐지 않는다. 인벤토리의 '우리 이미지' 판정은 실행 폴더 기준이라 운영·리허설이 서로를 세지 않는다. 단 배포 스크립트 step c 는 이미지 **이름**으로 세므로 리허설 스택은 설치·Shadow 실행과 겹치면 안 된다 |
| authority_root | 저장소 `data/state` | `C:\t\33-shadow\authority` | `rust-authority.v1` 표지는 한 authority root 를 한 상태 폴더에 묶는다(`safety.rs` `select_rust`) — 같은 root 를 쓰면 fail-closed |
| 파이프 namespace | `stockbot-shadow` | `stockbot-33-rehearsal` | 운영 데스크(`stock-surface serve`)가 리허설 human 파이프에 닿지 않게 |
| 수집기·broker_view | stockctl 자식 | **없음**(`[collector]`·`[broker_view]` 절 제거) | KIS 웹소켓·토스 GET 을 열지 않는다(키 0). 라이브 틱이 없으므로 '첫 틱' = 장 밖(일요일) 틱 |
| 운영자 파일 | `C:\stock\etc\deploy.toml` | 사본에서 install_dir·state_dir·authority_root·output_dir·pipe_namespace·log_dir 만 바꾸고 `[broker_view]` 삭제, 패키지 줄은 운영 그대로(S04 1.0.0 + ACC) 두어 step o 를 그대로 재현 | |
| lake | 저장소 `data/lake/*` | 같은 lake 를 **읽기만** | 러너·deploy init 은 lake 를 쓰지 않는다(쓰는 쪽은 수집기) |
| 작업 저장소 스캔 | `%SystemRoot%\System32\Tasks` | 첫 시도는 그대로(§4.4 거부 확인), 이후는 이 세션이 읽을 수 있는 정의의 사본(`C:\t\33-shadow\tasks`, `legacy_task_store` 키) | 비승격 세션의 한계 — 운영 러너는 승격 실행이라 해당 없음. 리허설 전용 편차로 기록 |
| 구 데몬 실험 | — | `legacy_root` 를 `C:\t\33-shadow\legacy`(cmd.exe 를 `.venv\Scripts\python.exe` 로 복사)로 잠시 바꿔 실행 | 저장소 인터프리터를 띄우지 않는다(AGENTS.md §5, 2026-10-11) — `tests/cutover.rs` 와 같은 방식 |

스크립트 = `docs/research/2026-10-11-shadow-readiness/rehearse.ps1`(단계 prep·init·shim·backup·firstboot·packages·retire·runner·legacy·stop·restart·restore·status·cleanup, 로그 `C:\t\33-shadow\logs\rehearsal.log`, 증거 사본 기본 `C:\t\33-shadow-evidence`). 모든 시작 전에 리허설 프로세스 0·배포 실행 중 아님·물리 여유 ≥ 3 GB 를 확인한다.

### 3.2~3.6 실행 계획(보류 — 셋업 반영 설치 뒤 Shadow 직전)

2026-10-11 16시 정민님 결정으로 Shadow 가 셋업 22종 + D3 뒤로 갔다. 지금 이관·러너 부팅을 재면 셋업이 들어간 다음 릴리스(세대·메모리·부팅 시간이 다시 바뀜)에는 쓸 수 없어, PM 지시대로 결함 수정 확인 중심으로 줄였다. 스크립트는 `docs/research/2026-10-11-shadow-readiness/rehearse.ps1`(미실행 — 파싱·ASCII 만 확인)에 두고, 그때 이 순서로 돈다:

| 단계 | 명령(`pwsh -File rehearse.ps1 -Phase …`) | 잴 것 |
|---|---|---|
| 준비 | `prep -TaskStoreShim -Backup C:\stock\backup\pre-deploy-<설치 스탬프>` | DB 3개 sha = 백업 manifest · 바이너리 sha = 설치본 |
| deploy init | `init -Edit s04` | 소요·최고 작업집합·최저 여유 메모리, 경고·미결합 capability |
| 백업 | `backup` | step d 와 같은 `state_db.py backup` 소요 |
| 첫 부팅(비승격, 봉인 그대로) | `firstboot` | §4.4 거부 사유 줄 |
| 첫 부팅(편차: 읽히는 정의 사본) | `shim` → `firstboot` | 이관 10→릴리스 세대 소요(`HOST_OPEN_STAGE`), SERVING 까지 시간 |
| 스텝 o | `packages` → `init -Edit acc -TaskStoreShim` → `retire` | handover(열린 후보·lot — lot > 0 이면 drain = 정민님 승인), supersede·activate·RETIRED |
| 러너 | `runner -RunMinutes 10` | 부팅 단계별 시간, 부팅 중 메모리 궤적(5초)·최고치(runtime·execd), `sla.json` 측정 축, SLOW_STEP |
| 재시작 | `restart` | 데운 DB 부팅 시간·복원·`host_migrate` 표지 |
| 인벤토리 실험 | `legacy` | 스크래치 legacy_root 로 (A) 서빙 중 READY 철회·회복 시간 (B) manifest pid (C) 부팅 거부·재시작 예산 |
| 롤백 | `restore` | `state_db.py restore` 소요·세대 복귀(증거는 먼저 scratchpad 로) |
| 정리 | `cleanup` | 삭제한 용량 |

모든 시작 전에 리허설 프로세스 0·배포 실행 중 아님·여유 ≥ 3 GB, 실행 중 여유 < 900 MB 면 스택을 내리고 멈춘다(호스트 보호).

### 3.7 수집기·broker_view 단독 → 러너 소유 전환

리허설 스택은 KIS·토스에 붙지 않으므로(수집기·broker_view 절 제거) 이 전환은 코드·로그로 판정했다.

- **지금**: `\STOCK\STOCK Collector standalone`·`\STOCK\STOCK Broker view standalone` 이 `C:\stock\venv-desk` python 으로 `scripts/ops/collector_standalone.py` 를 띄우고, 그것이 `C:\stock\deploy\stockctl.toml` 의 `[collector]`(`--rest-tape` 만 뺌)·`[broker_view]` 인자 그대로 `stock-stream.exe`·`stock-broker-view.exe` 를 자식으로 감독한다(로그온·08:30·15분마다 재기동 트리거, 같은 인스턴스 중복 무시).
- **Shadow 단계 안에서**: step c `Stop-Standalones` = 켜진 작업만 정지 파일 → 자식에 `STOP`(120초 유예) → 작업 비활성. h 에서 stockctl 이 자기 수집기·broker_view 자식을 띄운다. 실행이 성공으로 끝나면 `Resume-Standalones` 가 두 작업을 다시 등록·기동하고, 감독자는 `stockctl.owner.json` 의 pid 가 살아 있는 `stockctl.exe` 인 동안 "stockctl is running - it owns the …; waiting" 으로 30초마다 확인만 한다(`collector_standalone.py` 141~153·264~270행). 실행이 중간에 멈추면 단독 둘은 꺼진 채 남는다(로그에 재기동 명령).
- **러너가 내려갈 때**: stockctl 이 사라지면 30초 안에 "stockctl gone" → 다른 `stock-stream.exe` 가 없을 때만 자기 수집기를 띄운다(남은 고아가 있으면 60초마다 재확인). 데스크 실시간 분봉·호가·토스 관측이 끊기지 않는 설계다.
- **러너가 다시 올라올 때**: 새 stockctl 이 `stockctl.owner.json` 을 쓰는 즉시(코어 부팅 전) 감독자가 5초 안에 알아채고 자기 수집기에 `STOP` 을 보낸다. stockctl 의 수집기 자식은 코어가 SERVING 된 뒤(수 분 뒤) 뜨므로 실제로는 겹치지 않는다. 다만 stockctl 쪽에는 '남의 `stock-stream.exe` 가 있으면 기다린다'는 검사가 없다(`supervisor.rs` grep) — 안전은 이 시간 차에 기댄다. 코어 부팅이 몇 초로 짧아지면 다시 볼 곳.
- **증거**: 단독 수집기 감독 로그(10-08 14:14~ 현재 파일) 기동 6·정지 파일 정지 5·비정상 종료 0. 토스 읽기 10-06 02:13 이후 성공 4,116·실패 2(2a). 2026-10-11 15:0x 현재 각각 1개 실행 중(pid 30264·12632, 부모 = 각 감독자).
- **판정: READY.** Shadow 첫 1시간에 `stock-stream.exe`·`stock-broker-view.exe` 가 각 1개이고 부모가 stockctl 인지, 감독 로그에 양보 줄이 있는지 본다(§5.4).

### 3.8 SLA(OPS-15) 측정과 soak 시계(120h) 조건

**판정 규칙(코드).** `rust/stock-runtime/src/soak.rs` `SoakReport::reduce`(860~): 창 길이 `FIVE_DAYS_NS` 연속 120 h(단조 시계), 표본 간격 ≤ 300 s(`MAX_SAMPLE_GAP_NS`), 한 릴리스 identity·한 호스트·**한 boot_id**(재부팅 = 창 무효). 다음 중 하나라도 있으면 `ResetRequired`:

| 실패 | 조건 | 지금 근거 |
|---|---|---|
| Restart | `counters.restarts > 0` — 감독자가 띄운 **모든 자식**(collector·broker_view 포함)의 `restarts_total` 합(`observability.rs` 표 `counters.restarts`) | 단독 수집기 감독 로그(10-08 14:14~): 기동 6·정지 파일 정지 5·**비정상 종료 0**(수집기는 웹소켓 재접속을 프로세스 안에서 함, `stock-stream/src/session.rs`). 반면 §4 의 부팅 거부가 나면 runtime 재시작이 곧 리셋 |
| ClockUnhealthy | 한 표본이라도 `clock_healthy=false`(SNTP 오프셋 예산·벽시계 자기 일관성) | 2026-09-29 재부팅 뒤 w32time 미동기(Local CMOS)로 준비 증거 역행(메모리 `reboot-runner-boot`). 재동기는 관리자 권한 |
| MemoryPeak · MemoryGrowth | RSS·private commit 최고치 > 예산, 기울기 > 예산(SoakSpec 에 선언) | OPS-15 예산 512 MiB(`SlaBudget::v3`). 과거 창: RSS 721.9 / private 777.9 MiB(10-04 25표본), 검수 표본 RSS 약 807 / private 약 1,005 MiB(`plan/OPS.md` §5) — 그 값으로도 **MemoryPeak 실패**였고, 그때 US 유니버스는 135 종목(지금 2,549)이었다. 새 릴리스 값은 셋업 반영 설치 뒤 리허설(§3.2~3.6 `runner` 단계)로 잰다 |
| DeadlineBudget | PM·실행 deadline miss > 예산(0) | 생산자 있음(`host_wired` 일 때, `observability.rs:939-951`) |
| DuplicateOrder · Orphan · ReconcileDivergence | 하나라도 > 0 | 생산자 있음(조건부: execd 중복 수 읽힘·divergence/deadline 추적 용량 안) |
| Incident | 재설정 대상 사건(ProcessCrash 등) | 측정 못 한 축은 첫 표본에 `ExplainedOperational`(리셋 아님)로 기록 |

여섯 계수 축(`COUNTED_ACCEPTANCE_AXES`) 중 하나라도 생산자가 없으면 결과는 `NotMeasured`(통과 불가)다. `Sampler::measured`(`observability.rs:920-960`)는 이제 여섯 축을 조건부로 모두 낸다 — 10-08 진단의 'NO_PRODUCER 6축'은 그 뒤 생산자가 붙었다. 실제 측정 축은 그 리허설의 `sla.json` 으로 확인한다(§3.2~3.6, 보류).

**선행 증거(SoakSpec.prerequisites).** FaultSuite · ResourceBenchmark · LegacyPathOff · MetricsAndAlerts · LogRetention · RestartRecovery 각각의 evidence ref 가 있어야 창을 판정한다.

**판정 산출기 공백.** 표본은 러너가 `runtime.sqlite` `soak_samples` 에 쓰고 7일 보존한다(`SAMPLE_RETENTION_NS`, 24 h 마다 정리). 그런데 120 h 창을 `SoakReport::reduce` 로 판정해 증거로 남기는 **운영 진입점이 없다** — 호출은 테스트(`golden_soak_acceptance.rs`·`golden_soak_restore.rs`)뿐이고 `verify_platform_100` 은 증거 객체를 받기만 한다. Shadow 시작은 막지 않지만, **시작 뒤 5~7일 사이에** 판정 명령이 있어야 한다(7일 지나면 첫 표본이 지워진다). → OPS-18 항목, 다음 묶음.

**호스트 조건.** 마지막 부팅 2026-10-09 02:02:51, 2026-10-11 15:2x 커널 nonpaged pool 4,012 MB·paged 5,636 MB·커밋 63.9/87.3 GB(부팅 직후 기준선 nonpaged 1.39 GB — 메모리 `memory-pressure-serena-dashboard`, 누수 약 1~1.7 GB/일, 재부팅만 회수). 120 h 창 동안 재부팅하면 창이 무효이므로, soak 를 세려면 **Shadow 시작 직전 재부팅 → w32time 동기 확인(관리자) → 시작** 순서가 맞고, 5일 동안 무거운 cargo·LLM 이 물리 메모리를 바닥내지 않게 해야 한다(수집기·러너가 메모리 압박으로 죽으면 Restart).

**판정: OWNER(soak 시계 시작 조건).** Shadow 시작(기반 측정)과 soak 시계 시작은 분리하는 것이 정직하다: ① 메모리 예산 초과가 리허설에서도 재현되면 그 창은 끝에서 MemoryPeak 로 실패가 정해져 있다 — 원인 측정·수정(OPS-15 §5 순서) 뒤 시계를 시작하거나, 예산을 정민님이 다시 정한다(성능 수치 완화는 계획상 해결책이 아님). ② 판정 산출기는 시작 뒤 5일 안에 들어가야 한다.

## 4. BLOCKER 상세와 해법

§4.1·4.2 는 같은 장치(컷오버 인벤토리)의 두 입력이다. 안전 가드 변경 여부는 PM 97 이 정민님께 올린다. 여기서는 가드를 약화하지 않는 해법을 우선으로 비교한다.

**장치(코드 사실).** `rust/stock-host/src/cutover.rs` `Deployment::inventory` 가 프로세스 스냅샷을 읽어 역할을 매긴다. `role_of`(1577~1612) 는 이름이 `python.exe`·`pythonw.exe`·`python3.exe`·`pythonw3.exe`·`py.exe` 인 프로세스 중 **이미지가 `legacy_root`(= 저장소 `C:/Users/ddolm/orca/stockbot-v3`, `host_deployment.json`) 아래**인 것과, 이미지를 읽을 수 없는 것을 `LegacyTrading` 으로 센다. 주석: "There is no allow list: a read-only poller of that deployment must be stopped for cutover too". 또 `legacy_manifest_pid`(1614) 는 `authority_root/active_runtime.json` 의 pid 가 살아 있고 우리 이미지가 아니면 `LegacyTrading` 으로 센다(347~360, 주석 "PID reuse included"). `safety.rs` `ColdBootInventory::verify`(83~) 는 `LegacyTrading` 이 하나라도 있으면 `old Python daemon count must be zero` 로 거부한다. 머리말(1~8행)은 명령줄을 읽지 않는다고 못 박는다("they can carry credentials and need debug rights"). 운영 결정: 정민님 2026-09-22 "순서대로 검증, 허용 목록 없음"(`plan/OPS.md` OPS-17).

**언제 도는가.** ① 부팅: `local.rs:622` `deployment.cutover(now)?` — 거부면 프로세스가 exit 1(`host startup/runtime refused; no Python fallback: …`)하고 감독자가 재시작 예산(restart_limit 10)을 쓴다. ② 서빙 중: `local.rs:996` 이 표본 주기(`observation_max_age_ns` 60 s / 4 = **15 s**)마다 `observe` → `inventory` 를 다시 돈다. 실패한 표본은 프로세스를 죽이지 않고 증거를 거둔다 — runtime 은 `SchemaMigrationDone=false`("host safety evidence absent or expired", `service.rs:2100`), execd 는 `CredentialHealth=false` → READY 를 잃고 신규 위험이 막힌다. 다음 통과 표본이 회복시킨다.

**과거 증거.** `C:/stock/logs/stack.err.log`(09-27~10-04) 에 이 거부가 8회. 7회는 부팅 중(`STOCK_RUNTIME exited with code Some(1) during boot`), 1회는 서빙 중 재시작 직후(2026-09-28 15:24:02Z, 당시 빌드). 로그만으로는 인터프리터 경로와 manifest pid 경로를 구분할 수 없다(같은 문구).

### 4.1 저장소 `.venv` 의 python.exe = 구 데몬 판정

- **사실.** 2026-10-11 오후 전까지 AGENTS.md §5 가 저장소 venv(`.venv\Scripts\python.exe`)를 지정해 개발 세션의 pytest·스크립트가 모두 이 이미지로 돌았다(venv 런처 프로세스 자체의 이미지가 저장소 안) — 아래 판정대로 같은 날 바뀌었다. 예약 작업 중 저장소 venv 를 부르는 것은 `\STOCK\STOCK OneOff hist us tiingo retry`(Ready, 1회성) 하나뿐이고, `C:\stock\bin` 래퍼는 모두 `C:\stock\venv-desk`(저장소 밖)를 쓴다(2026-10-11 15:0x 조회).
- **실관측.** 2026-10-11 15:12 KST 다른 세션의 분석 작업이 `C:\Users\ddolm\orca\stockbot-v3\.venv\Scripts\python.exe <scratchpad>\lanev\stale\stale_runs…`(pid 54480, 부모 = 그 세션의 bash)로 돌고 있었다 — 러너가 서빙 중이었다면 그동안 READY 철회, 그 순간의 부팅이면 거부다. 같은 순간 `C:\stock\venv-dev` 프로세스는 0.
- **영향.** Shadow 동안 세션이 저장소 python 을 띄우면 그동안 runtime·execd 가 READY 를 잃어 신규 진입 판단이 빠진다(Shadow 표본 왜곡). step h·첫 부팅·감독자 재시작 순간에 떠 있으면 부팅이 거부되고 재시작 예산이 깎인다. 재시작은 soak 창을 리셋한다(§3.8).
- **해법 비교.**

| 안 | 내용 | 안전선 | 비용·전제 | 판단 |
|---|---|---|---|---|
| (가) 운영 규칙 | Shadow 중 개발 세션은 저장소 밖 `C:\stock\venv-dev\Scripts\python.exe` 를 쓴다. venv-dev = 저장소 `.venv` 와 같은 패키지 134/135(차이 `inflate64` 1개, 같은 판본), editable `stockbot_v3`·pytest 포함, 설치 step f 가 stockcore 휠도 넣는다(`-WheelVenvs` 기본값) | 변경 없음 | AGENTS.md §5 문구 변경 = 정민님 승인(PRINCIPLES §6). 습관만으로는 새는 곳이 생기므로 강제가 필요: PreToolUse 훅이 `C:\stock\state\stockctl.json` phase=SERVING 동안 `.venv/Scripts/python`·`.venv/Scripts/pytest` 호출을 거부하고 venv-dev 경로를 안내(PRINCIPLES §6 "반복 실수는 훅으로") | **권장** |
| (가′) 저장소 안 `.venv` 폐지 | 개발 venv 를 venv-dev 하나로(저장소 안에 인터프리터가 없게) | 변경 없음 | (가)와 같은 승인. junction 으로 `.venv` → 밖을 가리키게 하는 것은 이미지 경로가 junction 이름으로 보고될 수 있어(미확인) 쓰지 않는다 | (가)의 영구판 |
| (나) 진입점으로 좁히기 | 구 데몬의 모듈·스크립트 경로만 센다 | **약화** | 진입점을 알려면 명령줄을 읽어야 한다 — 모듈 머리말이 금지(자격증명 노출·디버그 권한). 명령줄은 프로세스가 스스로 바꿀 수 있고, `-c`·`-m`·runpy·REPL·임의 래퍼에서 같은 코드를 import 할 수 있어 목록은 원리적으로 불완전 = 정민님이 거부한 허용 목록과 같다 | 비권장 |
| (다-1) `legacy_root` 를 `stockbot/` 등으로 좁히기 | 설정 변경 | **약화** | 인터프리터 이미지는 `.venv` 안이라 판정이 사실상 꺼진다 | 비권장 |
| (다-2) 서빙 중 판정을 경보만으로 | READY 철회 대신 경보 | **약화** | 서빙 중 구 데몬이 떠도 신규 위험을 막지 않는다 | 비권장 |
| (다-3) 배포 사전 점검 | `deploy-20261006.ps1` step o(첫 부팅 전)·h(schtasks 전)에 cutover 와 같은 규칙(이름 5종 × 이미지가 저장소 아래, 이미지 읽기 실패 포함)으로 프로세스를 세어 있으면 목록을 찍고 멈춘다. 지금 step c 는 `desk_sections|session_brief` python 만 본다 | 강화 | 스크립트 수정(코드, worktree) | **권장**((가)와 함께) |

- **판정: 해소(정민님 결정 2026-10-11) — 가드 변경 없음.** (가) 채택: `AGENTS.md` §5 = "Python은 저장소 밖 개발 venv(`C:\stock\venv-dev\Scripts\python.exe`)를 사용한다(정민님 2026-10-11). 저장소 안 인터프리터(`.venv` 등)는 … 실행하지 않는다", 강제 = PreToolUse(Bash|PowerShell) 훅 `.claude/hooks/guard_repo_venv.py`(명령의 실행 위치에 저장소 `.venv` 의 python/pythonw/pytest/py 가 오면 거부). (다-3) 배포 사전 점검 = acc04a7c(wk/33-shadow, 97 승인·본선 cherry-pick 예정). 남는 위험 = 훅 밖에서 뜨는 저장소 인터프리터(예약 작업 `\STOCK\STOCK OneOff hist us tiingo retry` 가 저장소 `.venv` 를 부른다 — 1회성, 지금 Ready) → (다-3)이 o·h 직전에 잡고, 서빙 중에는 READY 철회로 드러난다. 리허설 실측은 §3.2~3.6 의 `legacy` 단계(보류 — 저장소 인터프리터는 띄우지 않고 스크래치 legacy_root 로 재현).

### 4.2 `active_runtime.json` 의 오래된 pid(재사용 위험)

- **사실.** `data/state/active_runtime.json`(2026-09-25 16:21, schema `active_runtime.v2`): pid 13252, `process_started_at_utc` 2026-09-25T07:21:26.478110Z. 이 값은 구 Python 러너가 `psutil.Process(pid).create_time()`(OS 생성 시각, `stockbot/shared/utils/process_probe.py:126`, db8a9920 이전 판)로 적었다. 그 러너의 manifest 작성기는 db8a9920 에서 삭제됐다 — 저장소에서 이 파일을 새로 쓸 코드가 없다. 읽는 곳 = `cutover.rs`(판정) · `surface_http/system_ext.rs:108`(데스크 시스템 화면 표시)뿐.
- **위험.** 판정은 부팅 + 15 s 표본마다(§4 머리) 돈다. 2026-10-11 15:0x 조회: 13252 는 비어 있었다. 같은 대역(12000~14500, 4의 배수 625개) 중 39개가 사용 중(≈6 %) — 한 순간 점유율의 대략치이지 확률 측정은 아니다. 프로세스가 많이 생겼다 사라지는 이 호스트에서 120 h 동안 13252 가 재사용되면 그 프로세스가 사는 동안의 표본마다 READY 가 철회되고, 그 순간의 부팅·재시작은 거부된다.
- **해법 비교.**

| 안 | 내용 | 안전선 | 비용·전제 | 판단 |
|---|---|---|---|---|
| (가) 생성 시각 대조 | 살아 있는 pid 의 OS 생성 시각(`GetProcessTimes`, 이미 쓰는 `PROCESS_QUERY_LIMITED_INFORMATION` 권한, 명령줄 불필요)이 manifest `process_started_at_utc` 와 같을 때만(부동소수 반올림 허용 ≈1 ms) 구 러너로 센다. 생성 시각이 다르면 = 그 러너는 이미 죽었고 다른 프로세스가 pid 를 받은 것. 시각 필드가 없거나(v1) 생성 시각을 못 읽으면 지금처럼 센다 | **약화 아님** — (pid, 생성 시각)은 한 부팅 안에서 한 프로세스만 가진다. 기록된 그 프로세스는 계속 잡힌다 | `cutover.rs` 수정 + 테스트(`tests/cutover.rs`), 게이트·설치 1회 | **권장(다음 릴리스)** |
| (나) manifest 보관 이름으로 옮기기 | 컷오버(2026-09-27 `rust-authority.v1`) 완료 뒤 `data/state/active_runtime.json` → `active_runtime.json.retired-<날짜>` | 변경 없음(구 러너 코드 자체가 없음) | `data/state/` 는 보호 경로 → 정민님/PM 승인. 누가 = PM 97, 언제 = Shadow step h 전(러너 정지 상태), 되돌리기 = 이름 복원. 데스크 시스템 화면의 manifest 칸이 '없음'으로 바뀐다(표시만) | **권장(지금)** |

- **판정: BLOCKER(잠복) → 해소(코드, 본선 9c0c533c, 2026-10-11).** (가): `rust/stock-host/src/cutover.rs` `LegacyManifest::may_be` — manifest 의 `process_started_at_utc` 와 `supervisor::os::identity(pid)`(같은 크레이트가 자기 자식 pid 재사용을 가리는 기존 규칙: pid **와** 시작 시각)의 생성 시각이 1 ms 안에서 같을 때만 센다. 시각 없음·파싱 실패·`Opaque`·오류 = 지금처럼 셈(fail-closed), `Gone` = 안 셈. 시험 `tests/cutover.rs` 3개(기록 시각 일치 = 여전히 거부 · 나중에 생긴 프로세스가 같은 pid = 구 러너 아님 · 파싱 안 되는 시각 = 셈). 빌드 슬롯(본선 dc42da0c 위, 공유 debug): `cargo test -p stock-host --test cutover` 20/20, fmt·clippy `--all-targets -D warnings` 0건. **설치에 들어가야 운영에 효력** — 그 전의 Shadow 단계라면 97 이 (나)를 한다. 리허설은 스크래치 authority_root 를 쓰므로 이 경로를 자연히 타지 않는다 — 스크래치 manifest 에 살아 있는 남의 pid 를 넣은 합성 실측은 §3.2~3.6 의 `legacy` 단계(B)(보류).

### 4.3 step h 가 엉뚱한 로그를 읽어 SERVING 뒤 멈춤(배포 스크립트 결함)

- **사실.** `deploy-20261006.ps1` Step-H-Start 는 `HOST_OPEN_STAGE host_migrate`·`SHADOW_RUNNER_BOOTED` 를 `C:\stock\logs\stack.err.log` 에서 찾았다(1868·1908행). 그런데 step f 가 deploy.toml `[supervisor] log_dir` → `stockctl.toml [log]` 를 쓰고 나서는 `stockctl start` 가 자기 stderr 를 파이프로 돌려 모든 자식 줄을 `C:\stock\logs\stack.log`(회전)에 쓴다(`rust/stock-host/src/supervisor/log_capture.rs` 머리말; 스크립트 1494~1495행 주석도 같은 말). `runner-start.cmd` 의 `stack.err.log` 엔 시작/종료 표지와 최종 오류만 남는다. `[log]` 가 들어간 뒤 러너가 한 번도 뜨지 않아(`C:\stock\logs` 에 `stack.log` 없음) 드러나지 않았다.
- **영향.** 실제 Shadow 단계에서 러너가 SERVING 이 된 직후 h 가 "no HOST_OPEN_STAGE host_migrate line for STOCK_RUNTIME" 로 중단 → i·j·k·m·n 미실행: 데스크 꺼짐(-StopDesk), 감시기·desk_sections 꺼짐, 입력 작업 꺼짐, 로그온 러너 줄 보류, 단독 수집기·토스 읽기도 재개 안 됨.
- **수정.** acc04a7c: `Get-StackLogPath`(stockctl.toml `[log] dir` → `stack.log`, 없으면 `stack.err.log`) · `Read-StackLogSince`(시작 전 offset 부터, 회전 파일 `stack.<YYYYMMDD-HHMMSS>[-N].log` 포함) · 표지를 못 찾으면 읽은 파일·offset 을 찍고 멈춤. `host_migrate` 표지는 이관이 없어도 매 부팅 찍힌다(`service.rs:514-515` `DurableExecution::migrate` 직후 `trace("host_migrate")`) — o 의 첫 부팅 뒤 h 에서도 성립. 검증: 함수만 뽑아 Windows PowerShell 5.1 로 8사례 PASS(§6). **판정: BLOCKER → 수정됨(본선 e540cb2f·b604384b).**

### 4.4 비승격 실행의 작업 저장소 스캔(첫 부팅 거부 — 확인됨)

- **사실.** stockctl 의 구 데몬 스캔(`supervisor/legacy.rs`)과 runtime 의 컷오버 인벤토리(`cutover.rs` `legacy::observe_task_store`)는 `%SystemRoot%\System32\Tasks` 를 직접 열거한다. 비승격 프로세스가 못 여는 정의는 관리자 봉인(`C:\stock\state\legacy_attestation.v1.json`, 2026-09-27, 344개)이 경로·크기·수정 시각까지 같을 때만 '관측됨'으로 인정되고, 아니면 `legacy_scan_incomplete` = `stockctl start` 거부·inventory 미완 = 부팅 거부(OPS-17).
- **실측(2026-10-11 15:2x, 이 세션 = 비승격).** 정의 412개 중 읽힘 349 · 못 읽음 63 → 그중 봉인이 덮는 것 55, **봉인 뒤 Windows 가 고친 것 8**(InstallService\SmartRetry · PushToInstall\Registration · SoftwareProtectionPlatform\SvcRestartTask(오늘 15:12) · UpdateOrchestrator\Schedule Scan·Schedule Work · WindowsAI\ClickToDo 2개 · DeviceDirectoryClient\RegisterDeviceWnsFallback). → 지금 비승격으로 `stockctl start` 를 하면 거부될 것으로 예측했다.
- **시험(2026-10-11 16:5x, 설치 20261011c 끝 뒤, 이 세션 = 비승격).** `C:\t\33-priv` 에 설치본 `stockctl.exe`(sha256 앞 16 = `79ECF65D480C89FF`) 사본·빈 상태 폴더·봉인 사본만 두고 자식은 전부 `cmd.exe /c exit 3` 인 설정으로 `stockctl start` 1회(`scratchpad\33-shadow\privtest.ps1`). **3.7 초 만에 거부**, stderr 원문: ``legacy trading daemons must be retired and their absence observed before the platform starts: daemons [] autostart [] unresolved [scheduled tasks C:\windows\System32\Tasks: `C:\windows\System32\Tasks\Microsoft\Windows\WindowsAI\ClickToDo\ModelCachingIdle` (2754 bytes, mtime 1791703201014856200) is not the definition legacy_attestation.v1.json sealed; re-seal as an administrator]``. 그 mtime 은 **2026-10-11 16:20:01 KST** — 설치가 돌던 중에 Windows 가 다시 고쳤다. 구 데몬·자동시작은 0 이고, 거부 사유는 봉인 불일치 하나다. 시험 폴더는 지웠다(증거 = `scratchpad\33-shadow\privtest-evidence\start.err.log`).
- **영향.** 러너 작업(`STOCK Rust runner`)은 RunLevel Highest → step h 와 감시기 재기동은 무관. 하지만 **step o 의 첫 부팅은 배포 스크립트 프로세스가 직접 `stockctl start` 를 띄운다**(`Invoke-FirstBoot`) — 설치 one-off 작업(`\STOCK\STOCK OneOff deploy 20261011c`)처럼 RunLevel Limited 로 돌리면 첫 부팅이 거부되고 o 가 멈춘다. Windows 가 작업 정의를 계속 고치므로 재봉인은 그때뿐이다.
- **해법.** Shadow 단계(§5.2 본 실행)를 **관리자 PowerShell 에서** 실행(정민님 한 줄). 대안 = 직전에 관리자 `C:\stock\bin\stockctl.exe legacy-attest C:/stock/state --config C:/stock/deploy/stockctl.toml` 재봉인 후 비승격 실행 — 시험에서 본 대로 Windows 가 같은 날에도 정의를 다시 고치므로(16:20) 권하지 않는다. 러너 작업 `\STOCK Rust runner` 는 RunLevel Highest 로 다시 확인(16:5x) — step h·감시기 재기동은 영향 없음. 설치 one-off 작업들(`\STOCK\STOCK OneOff …`)은 전부 Limited 이므로 Shadow 단계를 one-off 작업으로 돌리면 step o 에서 멈춘다. **판정: OWNER(정민님 관리자 실행), 확인됨.**

## 5. Shadow 시작 명령 · 되돌리기 · 첫 1시간 확인

> 이 절의 명령은 정민님 Shadow 승인 뒤 PM 97(또는 정민님)이 실행한다. 33 은 실행하지 않는다. 아래의 스탬프 `20261011c`·보관본 `archive-20261011c` 는 오늘(fd444624) 설치 기준이다 — Shadow 는 셋업 22종 + D3 반영 설치 뒤이므로 **그 설치의 스탬프·보관본으로 바꿔** 쓴다(절차·확인 항목은 같다). 승격 실행이 필요함은 §4.4 시험으로 확인했고(2026-10-11), 소요 시간은 그때의 §3 리허설로 확정한다.

### 5.1 시작 전 조건(모두 확인 뒤 실행)

1. **설치 완료**: fd444624 설치(스탬프 `20261011c`) 끝, `C:\stock\tmp\deploy-20261011c\deploy-state.json` 에 `commit`·`bundle`·`backup_manifest` 가 있음. Shadow 단계는 반드시 **같은 `-Stamp 20261011c`** 로 돈다(o·h 가 이 파일의 릴리스·번들을 읽고, 롤백이 이 스탬프의 백업을 쓴다).
2. **스크립트 수정 반영**: step h 로그 위치 · 인터프리터 사전 점검 · `-RollbackNoStart` 가 본선 `scripts\ops\deploy\deploy-20261006.ps1` 에 있어야 한다 — 없으면 step h 가 SERVING 뒤 멈춘다(§4.3). **반영됨**: e540cb2f(acc04a7c)·b604384b(2a7eb23f), 2026-10-11.
3. **§2 판정표의 BLOCKER 처리**: 항목 7 준비도 탐침(KR·US) 결과 READY · 항목 8 은 97 판단 · OWNER 항목은 정민님 결정.
4. **§4.2**: cutover 생성 시각 대조(본선 9c0c533c)가 그 설치에 들어 있는지 확인. 없으면 `data\state\active_runtime.json` → `active_runtime.json.retired-20261011` 이름 변경(97, 보호 경로 승인).
5. **저장소 인터프리터 0**: 모든 세션이 `C:\stock\venv-dev\Scripts\python.exe` 로 바꿨거나 실행 중인 저장소 python 이 없음(acc04a7c 의 사전 점검이 o·h 직전에 다시 본다).
6. **메모리**: cargo/rustc 없음, 물리 여유 ≥ 3 GB(스크립트 자체 하한은 1.5 GB). 리허설 스택이 떠 있지 않음(이미지 이름으로 세므로 step c 거부).
7. **시점**: KR·US 장 밖(일요일 밤이 가장 안전 — US 월요일 정규장은 10-12 22:30 KST, KR 은 10-12 09:00). 수집기 창은 KR 08:50부터.
8. **soak 를 셀 거라면**(§3.8): 시작 직전 재부팅 → w32time 동기 확인(관리자) → 시작. 기반 측정만이면 생략 가능.

### 5.2 실행 명령

먼저 계획 미리보기(읽기 전용 — 상태를 바꾸는 줄은 `WHATIF:` 로만 찍힌다. 로그가 설치 로그에 섞이지 않게 다른 스탬프. 그 스탬프에는 `deploy-state.json` 이 없으므로 릴리스 확인(세대·패키지 diff)은 저장소 HEAD 기준으로 찍힌다 — 미리보기용으로는 무해, 본 실행은 반드시 `-Stamp 20261011c`):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart -Stamp 20261011w -WhatIf
```

본 실행 — 아래 한 줄을 **관리자 PowerShell** 에 그대로 붙여 넣는다(비승격이면 step o 첫 부팅이 거부됨, §4.4 시험으로 확인; 스탬프만 그 설치의 것으로):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart -Stamp 20261011c
```

단계 의미(스크립트 머리말): b 감시기·desk_sections 끔 → c 단독 수집기·토스 읽기 정지(끝에 재등록·기동, stockctl 에 양보) + 데스크 정지 → g DB 예열 → o S04 1.4.0 활성(deploy init 리허설 · 첫 부팅 이관 10→21 / 5→8 · handover · register · supersede · activate) + ACC 퇴역 → h 러너 기동(`schtasks /run "STOCK Rust runner"`, Highest) · SERVING · 세대 21/8 확인 → i desk_sections 씨앗·예약 → j 데스크 → k 감시기 → m runner_inputs 3작업 켬 → n 로그온 러너 줄 복원 → l 요약. 실행 로그 = `C:\stock\logs\deploy-20261011c.log`, 스택 로그 = `C:\stock\logs\stack.log`.

중단되면: 스크립트가 "Resume with -Step <next>" 를 찍는다. h 가 SERVING 뒤 표지 확인에서 멈췄다면 러너는 돌고 있으므로 `-Step i,j,k,m,n,l -ShadowStart -Stamp 20261011c` 로 이어 간다. 단독 둘은 중단 시 꺼진 채 남는다 — 롤백이 아니면 `C:\stock\bin\register-collector-standalone.ps1 -Child collector -Run` / `-Child broker_view -Run`.

### 5.3 되돌리기 — 두 단계

**(A) Shadow 멈춤(데이터·릴리스 유지)** — 운영 문제(데이터 이상·과부하·판단 보류)일 때. DB 는 세대 21 로 남고 다음 시작은 h 부터.

```powershell
schtasks /change /tn "\STOCK\STOCK Stack watchdog" /disable
C:\stock\bin\stockctl.exe stop C:/stock/state --namespace stockbot-shadow --runtime-sid S-1-5-21-1367474777-677569335-3138092759-1001 --account KR-SHADOW-1 --config C:/stock/deploy/stockctl.toml
```
(`human IPC timeout` 이면 15초 뒤 같은 명령 재시도 — 스크립트 `Stop-Stack` 과 같은 방식.) 그 뒤: runner_inputs 3작업 끄기(`STOCK Data symbol_features kr_status_hot`, `STOCK Data runner_inputs disclosures_kr`, `… disclosures_us`) · 로그온 러너 줄 다시 보류(`C:\stock\tmp\deploy-20261011c\stack-boot.cmd.held` → `C:\stock\bin\stack-boot.cmd`) · 감시기 켜기(러너 STOPPED 는 건드리지 않음). 단독 수집기·토스 읽기는 stockctl 이 사라지면 스스로 넘겨받는다(최대 15분, 즉시 원하면 `-Run`).

**(B) 전체 롤백(세대 10/5 DB + 직전 릴리스 5ac7ef4f)** — 릴리스 결함일 때. **`-RollbackArchive` 를 반드시 이번 설치의 보관본으로**(기본값 archive-20261005 는 09-29 릴리스), **`-RollbackNoStart` 를 반드시**(5ac7ef4f 는 Shadow 를 서빙한 적이 없다 — 붙이지 않으면 h 이후 롤백이 그 러너를 자동 기동한다). `-RollbackNoStart` 는 본선 스크립트에 e540cb2f 부터 있다 — 그 전 스크립트로 실행하면 알 수 없는 매개변수로 **아무것도 하지 않고** 멈춘다:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Rollback -Stamp 20261011c -RollbackArchive C:\stock\bin\archive-20261011c -RollbackNoStart
```
하는 일: 감시기·desk_sections 끔 → 데스크 정지 → 감사 stop(15초마다 재시도, 5분) → DB 복원(`backup\pre-deploy-20261011c`, 운영 파일은 `post-deploy-<시각>` 으로 보존) → 보관본 파일 복원 → 작업 상태 복원 → m·n 되돌림 → 데스크 → 감시기. Shadow 동안 쌓인 기록은 보존 폴더에만 남는다. LIVE-12 기업행동이 lot 에 적용된 뒤에는 바이너리만 되돌리는 롤백이 불가(머리말 "NO BINARY-ONLY ROLLBACK") — 이 (B) 경로만 쓴다.

**셋업 사다리 로트가 한 번이라도 열린 뒤에는 이전 릴리스로 되돌리지 않는다**(WP-D a004e688, 근거 2a 보고). `LadderMemory` 에 `setup` 필드가 생겼다(`manage.rs:2327-2336`). 이 구조체는 `deny_unknown_fields` 이고, `setup` 필드는 셋업 사다리 로트에만 기록된다. 그래서 옛 바이너리는 `setup:true` 사이드카를 복원하지 못한다. 이전 릴리스로 되돌리기는 **셋업 사다리 로트가 처음 열리기 전까지만 안전**하다. 그 뒤에는 롤백 대신 kill + 보호 청산을 먼저 하고 되돌린다.

### 5.4 첫 1시간 확인 항목

| 시점 | 확인 | 명령·위치 | 기대 |
|---|---|---|---|
| h 직후 | 스택 상태 | `C:\stock\bin\stockctl.exe health C:/stock/state --config C:/stock/deploy/stockctl.toml` | stockctl SERVING · runtime/execd `host_safety_verified=true`·`execution_connected=true`·fault 없음 · collector IDLE/STREAMING · broker_view SYNCED |
| h 직후 | 부팅 기록 | `C:\stock\logs\stack.log` | `HOST_OPEN_STAGE`(runtime·execd) · `SHADOW_RUNNER_BOOTED` · `SHADOW_BOOT_REFUSED`/`HOST_COMPOSITION_REFUSED`/`old Python daemon` 없음 |
| h 직후 | 세대·패키지 | 요약(l) 줄 · `stockctl packages list C:/stock/state` | runtime 21 · execution 8 · `S04_SWING_BREAKOUT@1.4.0=ACTIVE` · `ACC_HIDDEN_GEM@1.0.0=RETIRED` |
| h 직후 | 프로세스 | 작업 관리자/CIM | `stock-stream.exe` 1개·`stock-broker-view.exe` 1개(단독 감독은 `collector-standalone.log` 에 양보 줄) · 저장소 `.venv` python 0 |
| 첫 10분 | 틱·지연 | `stack.log` `SHADOW_RUNNER_TICK`·`SHADOW_SLOW_STEP` | 거부(`refused`) 없음 · 1초 넘는 단계가 매 틱 반복되지 않음(과거 09-27~10-04: SLOW_STEP 41,301줄) |
| 첫 10분 | SLA | `C:\stock\state\health\sla.json` | 측정 축 목록(여섯 계수 축) · RSS/private vs 512 MiB · host step p95/p99 vs 10/25 ms |
| 첫 30분 | 데이터 판정 | 틱 기록의 거절 사유·데스크 시스템 › 데이터 상태 | 장 밖이면 신규 진입 없음이 정상. 개장 뒤 `DATA_NOT_READY` 사유가 필수 8종의 어느 것인지(SESSION.ACTIVITY 는 첫 체결 전 `live_tape_only`, af) |
| 첫 30분 | 입력 작업 | `Get-ScheduledTaskInfo` 3작업 | 켜짐·첫 실행 결과 0 · KR `kr_status` 는 매 거래일 07:40 작업이 단일 의존(af) |
| 첫 1시간 | 데스크(5a) | 데스크 | ① 상단 배지(러너 가동·모드) ② 자동 KR/US 레인 대기·관찰 수와 첫 미진입 사유 ③ 추적 종목 계획 블록 `RUNNER_CANDIDATE`·`PIN_NOT_ACTIVE`/`PACKAGE_UNAVAILABLE` 없음 ④ 시나리오 요청 화면 ⑤ 첫 결정의 결정 서랍(`CAPITAL_DECISION` 축·`budget_1r`) ⑥ 시스템 › 데이터 상태 러너 원천 READY ⑦ 후보·보유 실시간 호가(WS 계층) ⑧ 보유 일정(runtime 원천) |
| 첫 1시간 | 호스트 | `Get-Counter '\Memory\Pool Nonpaged Bytes'`·물리 여유 | 누수 추세 기록 시작(§3.8), 여유 3 GB 이상 |

## 6. 실행한 검증 · 미확인 범위 · 재료 정리

### 6.1 실행한 것(2026-10-11)

| 무엇 | 범위·명령 | 결과 |
|---|---|---|
| 배포 스크립트 새 함수 | acc04a7c 의 `Get-StackLogPath`·`Read-StackLogSince`·`Get-LegacyInterpreters`·`Assert-NoLegacyInterpreters` 를 AST 로 뽑아 Windows PowerShell 5.1 에서 임시 파일로(`scratchpad\33-shadow\test-deploy-funcs.ps1`) | 8/8 PASS — `[log]` 표/없음/다른 표의 dir 키, offset 읽기, 회전(회전 파일 offset + 새 파일 전체), 시작 전 회전 파일 제외, 부재 파일 표기, 저장소 인터프리터 탐지·정지·소멸(15:12, AGENTS 변경 전) |
| 배포 스크립트 파싱 | 수정본 전체 | 파싱 오류 0, ASCII 외 바이트 0 |
| venv 비교 | 저장소 `.venv` vs `C:\stock\venv-dev` site-packages dist-info | 135 vs 134, 차이 `inflate64` 1개, 나머지 판본 동일 |
| 작업 저장소 접근 | 비승격 세션이 `C:\Windows\System32\Tasks` 정의를 열어 봄 + 09-27 봉인 대조 | §4.4 |
| 비승격 첫 부팅 | 설치본 `stockctl.exe` 사본 + 스크래치 상태 + 더미 자식, `stockctl start` 1회(2026-10-11 16:5x, 97 공지 뒤) | 3.7 초 거부, 봉인 불일치 1건(§4.4) |
| PID 대역 | 2026-10-11 15:0x `Get-Process` | §4.2 |
| 정본 인용 확인 | `strategies/`·`tests/` 에서 바꾼 정본 문장 인용 Grep | 0건(정정 커밋 5b390d07) |

### 6.2 사고 1건

정정 커밋 전 인용 확인을 처음에 저장소 루트 `grep -rn … .` 로 띄워, 120초 뒤 백그라운드로 넘어간 그 명령이 `data/`·`node_modules` 를 약 35 MB/s 로 읽으며 디스크를 포화시켰다(15:2x, 디스크 시간 115~196 %·페이징 5,400/s — 게이트 research_run 이 굶음, 97 이 원인 추적). bash 부모와 고아 grep 단계(pid 37084)까지 종료했다. 이후 저장소 검색은 Grep 도구(rg, .gitignore 존중)만 쓴다.
