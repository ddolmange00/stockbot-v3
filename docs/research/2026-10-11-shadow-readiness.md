# Shadow 가동 준비도 — 자동매매 경로 점검과 DB 사본 리허설

작성: 2026-10-11, 세션 33(PM 97 배정 "Shadow 준비 엔지니어링"). 대상: `scripts/ops/deploy/deploy-20261006.ps1`의 Shadow 단계(`-Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart`)를 다음 설치본 위에서 실행하는 일. 처음 대상은 fd444624 였다. 2026-10-11 밤부터는 10-12 설치(게이트 통과 SHA, 스탬프 `20261012b`, runtime 세대 21·execution 8, STR-31 셋업 패키지 포함)다.

이 문서는 점검·리허설 기록이다. 러너 기동·예약작업 변경·운영 DB 쓰기·설치는 하지 않았다(PM 97·정민님 몫). 판정 = READY(증거로 확인) · BLOCKER(Shadow 시작 전에 닫아야 함) · OWNER(정민님 결정·키·승인 필요). 코드 존재·테스트 통과·실제 가동·경제성은 서로 대체하지 않는다.

> 상태(2026-10-11 16시 이후): 정민님 결정(결정 문서 f2d632d0) — **카탈로그 22종 + D3 를 러너 발굴·셋업별 시나리오·진입 방식·데스크 차트에 연결한 뒤 Shadow·모의 시작**(STR-31, 계약 = `plan/impl/STR-31-setups.md`). Shadow 는 1~2주 뒤로 간다. 그래서 DB 사본 전체 리허설(이관 시간·러너 메모리·재시작)은 셋업 반영 설치 뒤 Shadow 직전에 하고, 이 문서는 지금까지의 판정·결함 수정·절차로 확정한다. 리허설 스크립트는 준비만 됐다(§3, 미실행).

> 상태(2026-10-11 밤, PM 97 지시): §3.2~3.6 = **설치일(10-12) 순서 9단계**로 바꿨다.
>
> - 순서: 설치 → `[[paper]]` → IDENTITY_CHANGE → NAV v2 → edge stats US → DB 사본·step o 리허설 → 데스크 실측 → Shadow 시작.
> - 각 단계에 명령·합격·실패 시를 적었다. §5 는 스탬프 `20261012b` 기준이다.
> - 10-12 설치는 두 번이다.
>   - 1차: `20261012a` = 90193ac6, 02:14 끝. 이 위에서 3·3b(C0-1·2)·4 를 했다.
>   - 2차: **`20261012b` = 521799c5**, 07:57 끝. 셋업 규칙 `.5` 와 결정 c(S04 1.5.1·S10 1.0.1)가 들어갔다.
> - lake·토스 저장소에 쓴 3~4 의 결과는 재설치 뒤에도 그대로다.
> - Shadow·리허설은 2차 스탬프로 한다.
>
> step o 는 STR-31 세트를 한 리비전으로 활성한다(31dd830e·e59f1e3f·7932c75d):
>
> - S04 1.0.0 → 1.5.1 + 셋업 7개 ACTIVE(S10 은 1.0.1, 결정 c), ACC RETIRED.
> - deploy.toml 의 capability 표·주석·원장 라벨을 세트에 맞춘다.
> - 리허설은 같은 `package-set.ps1` 를 부른다.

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
| 운영자 파일 | `C:\stock\etc\deploy.toml` | 사본에서 install_dir·state_dir·authority_root·output_dir·pipe_namespace·log_dir 만 바꾸고 `[broker_view]` 를 지운다. 패키지 줄은 설치본 그대로(S04 1.0.0 + ACC) 복사한다. 그 뒤 `init -Edit set` 이 step o 와 같은 함수(`scripts/ops/deploy/package-set.ps1`)로 STR-31 세트·capability 표·HIDDEN_GEM.GRADE 주석을 고친다 | step o 의 편집과 레지스트리 순서를 사본에서 그대로 재현 |
| lake | 저장소 `data/lake/*` | 같은 lake 를 **읽기만** | 러너·deploy init 은 lake 를 쓰지 않는다(쓰는 쪽은 수집기) |
| 작업 저장소 스캔 | `%SystemRoot%\System32\Tasks` | 첫 시도는 그대로(§4.4 거부 확인), 이후는 이 세션이 읽을 수 있는 정의의 사본(`C:\t\33-shadow\tasks`, `legacy_task_store` 키) | 비승격 세션의 한계 — 운영 러너는 승격 실행이라 해당 없음. 리허설 전용 편차로 기록 |
| 구 데몬 실험 | — | `legacy_root` 를 `C:\t\33-shadow\legacy`(cmd.exe 를 `.venv\Scripts\python.exe` 로 복사)로 잠시 바꿔 실행 | 저장소 인터프리터를 띄우지 않는다(AGENTS.md §5, 2026-10-11) — `tests/cutover.rs` 와 같은 방식 |

스크립트 = `docs/research/2026-10-11-shadow-readiness/rehearse.ps1`(단계 prep·init[-Edit set]·shim·backup·firstboot·packages·retire·runner·legacy·stop·restart·restore·status·cleanup, 로그 `C:\t\33-shadow\logs\rehearsal.log`, 증거 사본 기본 `C:\t\33-shadow-evidence`). `init -Edit set`·`packages` 는 배포 스크립트 step o 와 같은 `package-set.ps1` 함수를 부른다(31dd830e). `retire` 는 예전 단일 패키지 경로용이라 세트 리허설에서는 쓰지 않는다. 모든 시작 전에 리허설 프로세스 0·배포 실행 중 아님·물리 여유 ≥ 3 GB 를 확인한다.

### 3.2~3.6 설치일 순서(2026-10-12) — 새 릴리스 설치부터 Shadow 시작 직전까지

- **기준.** 명령·플래그·경로는 2026-10-11 밤 코드에서 확인했다(본선 9ebe976c 와 그 위 31dd830e·e59f1e3f·7932c75d, 각 바이너리의 사용법 주석·소스·설치본 예약 작업 정의). 기억으로 채운 값은 없다.
- **키가 필요한 명령.** 여기에는 적기만 했다. 실행은 97 의 1회성 작업 또는 정민님이 한다. 세션은 `env\*.env` 를 열지 않는다.
- **스탬프 = `20261012b`.** 1회성 래퍼 이름(`oneoff-deploy-20261012b`)을 따른다. Shadow 단계(9)도 같은 스탬프로 돈다(§5.1-1).
- **커밋 금지 구간.** 본선 커밋 금지 = 05:00 ~ 설치 끝. 래퍼가 시작하는 순간의 HEAD 를 릴리스로 잡는다(메모리 '설치 중 커밋 금지').
- **진행 규칙.** 어느 단계든 합격 기준에 못 미치면 다음 단계로 가지 않는다.

| # | 단계 | 누가 · 언제 | 운영 쓰기 |
|---|---|---|---|
| 1 | 설치(설치 단계 a b c d e f g j k l, 러너 기동 없음) | 97 의 1회성 래퍼, 게이트 통과 시 05:10~08:00 | 바이너리·deploy 파일·휠·DB 백업 |
| 1b | 셋업 규칙이 바뀐 설치(`SETUP_RULE` 또는 `scan_setup` feature_version)면 setup_facts 를 곧바로 한 번: US = `\STOCK\STOCK Data setup_facts US` 작업 1회 실행, KR = `C:\stock\bin\data-job.cmd setup_facts --market KR` 1회(KR 은 따로 된 작업이 없고 KR 아침 체인 2단계가 돈다). 안 하면 lake·데스크가 다음 정기 실행까지 옛 규칙의 사실을 보인다 — KR 다음 날 08:15(재시도 09:20), US 다음 화~토 20:50. 근거: 10-12 규칙 .5 설치 뒤 US lake·데스크는 feature 1.0.0 행(10-10 20:50 실행)이었고 러너는 .5 — US 후보 1,397 을 대조할 수 없었고 그중 1,009 는 데스크에 보이지 않았다(02 `2026-10-12-system-audit-scan.md`, f6c35c70·a299a93a, 리드 46 결정 ④). setup_events(일요일 원장, `SETUP_RULE` 을 찍음)는 곧바로 돌리지 않아도 된다 — 러너·데스크가 읽지 않고(IMP-50-DATA §19 B), 다음 일요일 11:00 실행이 창 전체를 새 규칙으로 다시 쓴다(02 확인) | 97, 1 뒤(셋업 규칙이 바뀐 설치일 때만) | lake `analysis` setup_facts |
| 1c | 운영 버튼 등록 다시 하기: 관리자 PowerShell 에서 `powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\opsbuttons\register-ops-tasks.ps1`. 버튼은 `C:\stock\bin\ops` 의 고정 사본(배포 스크립트·설치된 감시기·단독 수집 스크립트·첫 1시간 점검)을 돌린다. 그래서 설치가 그 파일들이나 감시기를 바꾸면 다시 등록해야 새 동작이 된다(예: SB-39 감시기의 데스크 보류). 확인 = `C:\stock\bin\ops\manifest.json` 의 `repo_commit` 이 설치 커밋이다, 작업 7개가 Highest·트리거 없음이다(`scripts/ops/opsbuttons/README.md`, 리드 46 10-12) | 정민님(관리자), 1 뒤 | `C:\stock\bin\ops` 사본·작업 7개 |
| 1d | **SB-40 부팅 순서 점검(SB-40 (a) 수정이 없는 릴리스를 설치·재기동할 때 필수, lead 46 2026-10-12).** 설치(1)나 Shadow 재시작 바로 전에 `C:\stock\venv-dev\Scripts\python.exe -I -X utf8 C:\t\c2l2-scratch\sb40\predict_boot_order.py`(읽기 전용)를 돌려 KR·US 두 줄이 모두 `HISTORY 먼저 = OK`인지 본다. 재기동이면 restart rule, step o 첫 부팅·이관이면 fresh-boot rule이 그 판정이다. NG면 설치·재기동을 미룬다. NG의 뜻: 지난달 D1 파티션의 CURRENT 세대가 이번 달보다 나중에 커밋됐다(예: 10-12 04:06 C0-3/4의 US 2026-09 gen-97). 그대로 부팅하면 주간 롤업이 지난달 일봉을 정정 창 밖으로 거부(PARTIAL_BATCH)해 그 시장의 OHLCV.W1이 DEGRADED가 되고, W1을 필수로 하는 후보가 전부 DATA_NOT_READY가 된다(LAKE_D1 hysteresis_n = 2라 회복에 주간 봉 두 번이 필요). 이번 달 파티션이 새 세대로 커밋되면 다시 OK가 된다 | c2 작성 · 97/정민님 실행 직전 | 없음(읽기 전용) |
| 2 | 모의 선언 `[[paper]]` + `kis-paper-order` execd | 97, **설치 시작 전(05:10 전)** — 늦으면 다음 설치 | `C:\stock\etc\deploy.toml` |
| 3 | IDENTITY_CHANGE 9행 dry-run → `--apply` | 97, 1 뒤 | lake `break_verdicts` |
| 3b | C0 → [`2026-10-11-us-yf-extreme-rows.md`](2026-10-11-us-yf-extreme-rows.md) §4-4 (af 8047c770) · ABTC 는 이번 C0 에서 뺀다(97 결정) | 97 의 1회성 작업(키). C0-1·2 = 설치 전 가능(C0-1 은 10-11 22:44 시작), C0-3·4 = 1·3 뒤, 5 앞 | `data\state\ca_backfill` 원장 · lake US 기업행동·D1 |
| 4 | NAV v2 재계산 dry-run → `--apply` | 97, 1 뒤 | `data\state\toss_account.sqlite` |
| 5 | edge stats US 재실행 | 97, 3·3b(C0-4) 뒤 | lake `analysis\edge_*` |
| 6 | DB 사본 리허설(새 릴리스) | 33, 1·3·3b(C0-2) 뒤 | 없음(`C:\t\33-shadow`) |
| 7 | step o 리허설(6 안의 단계) | 33 | 없음 |
| 8 | 데스크 메모리·지연 실측 | 33, 6·7 뒤 | 없음 |
| 9 | Shadow 시작 | 정민님 관리자 PowerShell 한 줄(§5.2) | step o(레지스트리)·러너 기동 |

#### 1. 설치

- **명령.** 97 의 래퍼 `\STOCK\STOCK OneOff deploy 20261012b` 가 게이트 통과 뒤 05:10~08:00 사이에 한 번 돈다.
  - 05:10 인 이유: step c 가 수집기를 멈추는데, 미장 정규장이 05:00 KST 에 끝난다.
  - c2 의 E1′ 밤 실행과는 상태 파일(END/HOLD)로 맞물린다. 이 부분은 래퍼 소관이다.
  - 래퍼가 부르는 줄은 20261011c 래퍼(`C:\stock\bin\oneoff-deploy-20261011c.ps1:39`)와 같은 형식이다.

  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Commit <게이트 SHA> -Stamp 20261012b -StopDesk
  ```

  - 래퍼가 설치를 못 했으면 이 줄을 손으로 실행한다(비승격이어도 된다 — 설치 단계는 첫 부팅이 없다).
  - 수동 실행 조건: 게이트 green · cargo/rustc 0 · 물리 여유 ≥ 3 GB · 미장 정규장 끝(05:00 KST 뒤) · KR 장 전에 끝남(08:00 전). 시간이 넘으면 KR 마감 뒤(15:40~)에 한다.
- **합격.**
  - `C:\stock\logs\oneoff-deploy-20261012b.log` 마지막 줄이 `deploy exit=0`.
  - `C:\stock\logs\deploy-20261012b.log`:
    - `---- step a … l done` 이 모두 있다.
    - `==== summary` 가 있고 `ABORTED` 는 없다.
    - summary 에 `generations runtime 10 execution 5` (설치는 이관하지 않는다 — 이관은 9 의 step o 첫 부팅).
    - `stockcore C:\stock\venv-desk: the wheel` · `…venv-dev: the wheel`.
  - `C:\stock\tmp\deploy-20261012b\deploy-state.json` 에 `commit`(= 게이트 SHA) · `bundle` · `backup_manifest` 가 있다.
  - 데스크 `http://127.0.0.1:9120/api/v1/health` 가 200 을 준다(step j).
  - `C:\stock\logs\oneoff-deploy-20261012b.out` 에 단독 수집기·토스 읽기 `standalone … started` 가 있다(설치 끝에 새 바이너리로 재기동 — 4 의 전제).
- **실패 시.**
  - 래퍼 exit ≠ 0 이고 deploy 줄이 없으면 아무것도 설치되지 않은 것이다(게이트 실패, 게이트 밖 코드 등). 원인을 해소한 뒤 수동 줄을 실행한다.
  - deploy exit ≠ 0 이면 로그의 `ABORTED in step X` 를 본다. 고친 뒤 `-Step <X 부터의 글자> -Stamp 20261012b -StopDesk` 로 이어 간다.
  - 되돌리기:

    ```powershell
    powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Rollback -Stamp 20261012b -RollbackArchive C:\stock\bin\archive-20261012b -RollbackNoStart
    ```

    - DB 는 `C:\stock\backup\pre-deploy-20261012b` 로 복원된다.
    - 파일은 이번 보관본(`archive-20261012b`) = 1차 설치본 90193ac6 으로 돌아간다.
    - `-RollbackNoStart` 가 있으므로 러너를 띄우지 않는다.
  - 단독 둘이 꺼진 채 남으면 `C:\stock\bin\register-collector-standalone.ps1 -Child collector -Run` · `-Child broker_view -Run` 을 실행한다.

#### 2. 모의 선언 `[[paper]]` + `kis-paper-order` execd

- **순서 제약.**
  - 설치 스크립트는 **시작할 때** deploy.toml 을 보고 판단한다: 헤더 줄 `^\s*\[\[paper\]\]\s*$`(`deploy-20261006.ps1:275-277` `$PaperDeclared`, 7932c75d 기준).
  - 그 줄이 있을 때만 step a 가 `kis-paper-probe`(feature `net`)와 `stock-execd`(feature `kis-paper-order`)를 빌드한다.
  - 그래서 이 줄은 **05:10 전에** 넣어야 이번 설치에 들어간다.
  - 늦으면 이번 설치는 기본 execd 로 끝난다. 선언은 다음 설치에 들어간다(런북 §2 "선언 → 설치 → 프로브").
- **명령(97).** `C:\stock\etc\deploy.toml` 맨 끝(`[broker_view]` 표 뒤)에 런북 §3 블록을 그대로 붙인다.
  - 17키는 `PaperVenueDecl`(`rust/stock-host/src/shadow_config.rs:780-822`)과 대조했다.
  - 경로는 이 PC 의 실제 위치다.
  - 헤더 줄 같은 줄에 주석을 달지 않는다.
  - step f 의 deploy.toml 줄 편집 패턴(calendar·start·end·universe·…·corporate_action_revision)과 겹치는 키는 없다.
  - step o 편집(`package-set.ps1`)도 이 표를 건드리지 않는다.

  ```toml
  [[paper]]
  account_id = "KR-PAPER-1"
  venue = "KIS_PAPER"
  market = "KR"
  env_file = 'C:/Users/ddolm/orca/stockbot-v3/env/kis-paper.env'
  token_cache_dir = 'C:/stock/state/kis-paper'
  approved_by = "대표님"
  contest = "hantoo_mtb_2026"
  contest_lake_root = 'C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical'
  cost_schedule = "KR-KIS-PAPER-CONTEST-2026"
  cost_effective_from = "2026-10-12"
  submit_wait_ms = 5_000
  refresh_every_ms = 5_000
  cash_max_age_ms = 30_000
  cash_validity_ms = 60_000
  unknown_escalate_after_ms = 600_000
  notice_backoff_ms = 5_000
  buying_power_probe = ["005930", 262_000]
  ```

  - **키 파일(정민님 대기).**
    - `env\kis-paper.env.example` → `env\kis-paper.env`, 7키.
    - `KIS_PAPER_SUBMIT=0` 으로 시작한다(코드: 필수 키, `0`·`1` 만 허용 — `rust/stock-broker-kis/src/config.rs:56,350-353`).
    - 세션은 내용을 읽지 않는다. 97 이 `Test-Path` 로 존재만 본다.
- **합격(1 의 설치 뒤).**
  - `C:\stock\tmp\deploy-20261012b\cargo-build-paper-probe.log`·`cargo-build-execd-paper.log` 가 있다.
  - deploy 로그에 `deploy.toml declares no [[paper]]` 줄이 **없다**.
  - `C:\stock\bin\kis-paper-probe.exe` 가 있다.
  - `C:\stock\tmp\deploy-20261012b\deploy-init.txt` 에 예상된 WARNING 2줄이 있다:
    - `[[paper]] runs under 대표님's paper identity exemption …`
    - `[[paper]] declared: stock-execd.exe must be the kis-paper-order build …`
    - 출처: `deploy.rs:2466·2483`.
  - `C:\stock\deploy\shadow_config.json` 에 `"paper"` 키가 있다.
  - 설치 뒤에도 deploy.toml 에 블록이 그대로 있다.
- **키를 받은 뒤 — 키 필요, 적기만 함(97 1회성 작업, 주문 0).**

  ```powershell
  C:\stock\bin\kis-paper-probe.exe --env-file C:/Users/ddolm/orca/stockbot-v3/env/kis-paper.env --token-cache C:/stock/state/kis-paper --ws-seconds 30
  ```

  - 플래그 근거: `rust/stock-broker-kis/src/bin/kis-paper-probe.rs:4,52-59`.
  - 합격: 런북 §2 S4 — `orders_sent 0` · `submit_mode would_submit_only` · token·balance·buying_power·daily_ccld·notice `ok` · 보유 0.
- **실패 시.**
  - deploy init 이 `[[paper]]` 를 거부하면(런북 §4 조건) step f 에서 멈춘다. 블록을 고친 뒤 `-Step f,g,j,k,l -Stamp 20261012b -StopDesk` 로 이어 간다.
  - 블록을 빼고 이어 가도 된다. 그때는 모의 execd 빌드가 설치되지만 선언이 없으므로 모의 venue 를 열지 않는다.
  - 키가 없을 때 venue `DISABLED PAPER_ENV_MISSING` 이고 Shadow 는 READY 다. 이것은 설계대로이며 실패가 아니다.

#### 3. IDENTITY_CHANGE 9행 (af b732e9ec)

- **순서 제약.**
  - 1 뒤에 한다. 새 휠·새 데스크·새 러너만 새 판정 종류를 안다. b732e9ec: "an older runner or desk refuses an unknown verdict in the lake".
  - 그래서 `-StopDesk` 로 데스크를 내렸다가 step j 가 새 바이너리로 띄운 뒤에 적용한다.
  - 9 전에 한다. step o 가 deploy init 직전에 Shadow 시험의 원장 라벨 `[runner] corporate_action_revision` 을 지금 lake 로 다시 계산한다(7932c75d). 그러므로 9 전에 적용한 판정이 시험 기록에 들어간다.
- **명령(97, 저장소 루트).** job 머리말의 명령에 경로만 채웠다.
  - `--market`·`--csv`·`--lake-root`·`--apply` 출처: `python/stockbot_io/jobs/commit_break_verdicts.py:4-6,97-107`.
  - 환경은 `data-job.cmd` 와 같다(PYTHONPATH·PYTHONUTF8).
  - 인터프리터는 저장소 밖 venv-dev 다. 설치 step f 가 새 stockcore 휠을 넣는다. 10-11 밤에 import 경로를 확인했다: job = 저장소 `python\stockbot_io\jobs\…`, stockcore = venv-dev site-packages.

  ```powershell
  Set-Location C:\Users\ddolm\orca\stockbot-v3
  $env:PYTHONPATH = 'C:\Users\ddolm\orca\stockbot-v3\python;C:\Users\ddolm\orca\stockbot-v3'; $env:PYTHONUTF8 = '1'
  C:\stock\venv-dev\Scripts\python.exe -m stockbot_io.jobs.commit_break_verdicts --market US --csv docs/research/2026-10-11-us-lane-identity/identity_verdicts.csv --lake-root C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical
  # 보고서가 아래 기준이면 같은 줄 끝에 --apply
  ```

- **합격.**
  - dry-run exit 0. JSON 에서:
    - `dry_run: true` · `rows_read 9` · `resolved 9` · `unresolved []` · `by_verdict {"IDENTITY_CHANGE": 9}` · `unchanged 0`.
    - `added` 9행: `period=2016` AA, `period=2025` B·GOLD·WOLF, `period=2026` AKTS·ARIS·OBX·RNA·SHOT.
    - job 은 CSV 의 `expected_instrument_id` 를 검사하지 않는다(`commit_break_verdicts.py` 에 그 이름이 없다). 그래서 `added` 의 `verdict_id`(`US:<id>:<날>:r0`)에 든 id 를 손으로 대조한다: AA `US-000000001` · AKTS `US-000000234` · ARIS `US-000000422` · B `US-000000592` · GOLD `US-000002415` · OBX `US-000004046` · RNA `US-000004755` · SHOT `US-000005001` · WOLF `US-000005982` (CSV 의 `expected_instrument_id` 9개와 같다, 10-11 밤 대조).
  - stderr 에 `행 규칙 거부` 가 없다. dry-run 도 커밋과 같은 Rust 검증(`stockcore.lake_validate_rows`)을 거친다.
  - `--apply` exit 0.
  - 다시 dry-run 하면 `unchanged 9` · `added {}`(멱등).
  - 원장 라벨이 바뀐다. 아래 확인 명령은 **1(설치) 뒤에만** 돈다. `C:\stock\src` 에 `corporate_action_revision.py` 가 생기는 것은 설치 step a 가 새 릴리스를 checkout 한 뒤다(10-12 2차 설치 뒤 checkout = 521799c5, 스크립트 있음 — 08:3x 확인, 2a·33).

    ```powershell
    C:\stock\venv-desk\Scripts\python.exe -I C:\stock\src\scripts\ops\deploy\corporate_action_revision.py --lake-root C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical --repo C:\stock\src
    ```

    이 명령의 출력이 10-11 밤 값 `price-policy.2026-10-11.9|ledger-sha256:c266cbcbfebc97fe` 와 달라진다.
- **실패 시.**
  - dry-run 이 exit 2(입력)·3(lake)이거나 `unresolved` 가 있으면 적용하지 않고 af·5a 에 보고한다.
  - 적용한 행을 지우는 경로는 없다. 같은 레인·세션에 바로잡은 판정을 다시 커밋하면 다음 revision 이 그 행을 `supersedes` 한다(job 머리말 "커밋된 행은 고치지 않는다").

#### 3b. C0 (af 8047c770)

- **절차·명령·합격.** [`2026-10-11-us-yf-extreme-rows.md`](2026-10-11-us-yf-extreme-rows.md) §4-4 를 따른다. C0-1 원장 보강(키) → C0-2 원장 커밋 → C0-3 원가 표본 3종목(키) → C0-4 나머지다.
- **순서(97).** C0-1·2 = 설치 전 가능(지금 휠로 돈다 — af 6beda34d, C0-1 은 10-11 22:44 시작). C0-3·4 = 1·3 뒤, 5 앞.
  - C0-3·4 는 새 휠의 병합 예외가 필요하다(§4-4).
  - IDENTITY_CHANGE(3)와 lake 쓰기가 겹치지 않는다.
  - 5 의 edge stats 가 C0 로 바뀐 US 과거를 한 번에 읽는다(§4-4 '뒤').
  - C0-2 는 원장 라벨(`[runner] corporate_action_revision`)을 바꾸므로 9 전에 끝낸다.
- **ABTC 는 이번 C0 에서 뺀다(97 결정).**
  - §4-4 는 ABTC 를 원가 단계(C0-4, 60종목)에서 뺐다. 이관 행이 러너 창 안에 있어 매매 입력이 바뀌기 때문이다.
  - 원장 단계(C0-1)에서도 뺐다(af 6beda34d, `c0_symbols.txt` 60). C0-1 은 10-11 22:44 에 시작했다(1회성 작업 `\STOCK\STOCK OneOff C0-1 tiingo_actions ledger 20261011`).
- **키가 필요한 단계**(C0-1·C0-3·C0-4)는 97 의 1회성 작업으로 돈다. 세션은 `env\*.env` 를 열지 않는다.

#### 4. NAV v2 재계산 (2a 1ccbfb90, 런북 §7)

- **순서 제약.**
  - 1 뒤에 한다. 단독 토스 읽기는 1 의 step c 에서 멈췄다가 끝에 새 바이너리로 다시 떴다. 그러므로 오늘 표본은 v2 로 쓰인다.
  - 재기동 전에 재계산하면 오늘 행이 다음 주기에 v1 로 돌아간다(런북 §7).
- **명령(97, 키 불필요 — env 파일을 읽지 않는다).**
  - 저장소 기본값 = `<repo>/data/state/toss_account.sqlite`.
  - 사용법 출처: `rust/stock-broker-view/src/bin/stock-broker-view.rs:22-27`.

  ```powershell
  C:\stock\bin\stock-broker-view.exe recompute-capital --repo-root C:/Users/ddolm/orca/stockbot-v3
  # 보고서가 아래 기준이면 같은 줄 끝에 --apply
  ```

- **합격.**
  - dry-run exit 0, `mode DRY_RUN`.
  - `restated` 는 최대 11일(09-28~10-11).
  - `no_snapshot` 는 13일(09-15~09-27). 포지션 기록이 없어 v1 으로 남는다.
  - `inputs_disagree []` · `snapshot_unreadable []`.
  - 오늘(10-12)은 `current`.
  - `--apply` exit 0, `mode APPLIED`.
  - 다시 dry-run 하면 `restated []`.
- **실패 시.**
  - exit 1 = 값이 다른 날(`inputs_disagree`)만 남기고 나머지는 썼다. 목록을 보고한다. 재판정은 하지 않는다.
  - exit 2 = 쓰기 없음.
  - 되돌리는 명령은 없다. 각 표본 문서에 v1 값이 `restated.previous` 로 남는다.
  - 표시 전용이다(`combined.basis` `DISPLAY_ONLY`, 사이징 무관).
  - 재계산 뒤 원화 곡선은 09-28 에서 미장 보유분만큼 계단이 생긴다. 둘지 비울지는 97·정민님이 정한다.

#### 5. edge stats US 재실행

- **왜.**
  - 지금 US `edge_stats` 세대 7(10-11 02:56 커밋)의 manifest 에는 `price-basis:price-policy.2026-10-10.6:…` 가 기록돼 있다(10-11 밤 확인).
  - 새 릴리스의 규칙은 `price-policy.2026-10-11.9` 다(`rust/stock-data/src/adjust/view.rs:173`). .8 = 수령 배치 규칙(B), .9 = IDENTITY_CHANGE 절단.
  - 3·3b(C0-4) 뒤에 돌려야 9 레인 절단과 C0 로 바뀐 60 종목의 과거가 한 번에 반영된다.
- **명령(97).** 예약 작업을 한 번 실행한다. 작업 정의는 바꾸지 않는다.
  - 작업 = `C:\stock\bin\stock-analysis.exe edge --market US --data-root data --threads 2`, 작업 폴더 저장소, Limited, 제한 30분, 정해진 실행 = 화~토 08:40.
  - 같은 명령을 저장소 루트에서 직접 실행해도 된다.

  ```powershell
  schtasks /run /tn "\STOCK\STOCK Data edge stats US"
  ```

- **합격.**
  - `Get-ScheduledTaskInfo -TaskPath '\STOCK\' -TaskName 'STOCK Data edge stats US'` 의 `LastTaskResult` 0.
  - `data\lake\analysis\edge_stats\market=US\CURRENT` 가 7 → 8.
  - 새 manifest `source_revisions` 에 `price-basis:price-policy.2026-10-11.9:` 로 시작하는 줄이 있다.
  - `edge_events` 도 새 세대가 생긴다.
- **실패 시.**
  - lake 커밋은 원자적이라 실패하면 이전 세대가 CURRENT 로 남는다.
  - 표시·연구 전용이다(러너 판단 입력 아님). 원인을 보고한 뒤 다시 실행한다.

#### 6~7. DB 사본 리허설 + step o 리허설 (새 릴리스)

> **상태(10-12 10:01) — 재부팅 뒤 restore 부터.**
>
> 09:38~10:01 에 2차 설치(521799c5) 위에서 리허설을 돌렸다.
>
> - 6-1 prep: 24 s. 사본에 `[[paper]]` 없음.
> - 7-1 init(deploy init, STR-31 세트):
>   - exit 0, 264 s. 최대 작업집합 3,486 MB, private 3,766 MB. 그동안 호스트 최저 여유 1,259 MB.
>   - `rehearsal names the set` 8개(S04 1.5.1·S10 1.0.1)이고 ACC 없음. refus 0(걸린 2건은 `lane_refused:0` 필드 이름).
>   - 첫 시도는 리허설 스크립트의 Int32 카운터가 2 GB 에서 넘쳐 멈췄다. e4cbfc3f 로 고쳤다.
> - 6-2 backup: 30 s.
> - 6-3 봉인된 첫 부팅: 8 s 에 거부됐다. 사유는 ClickToDo 정의의 봉인 불일치다(§4.4 와 같음).
> - 6-4 shim + 첫 부팅: 322 s 에 SERVING, 세대 10→21 · 5→8. execd 단계별 host_migrate 31.7 s · host_integrity 14.1 s · host_recover 8.1 s.
> - 7-2 packages:
>   - handover 에서 S04 1.0.0 은 후보 145(OBSERVING 53 · ARMED 9 · WATCH 83), lot 0 이었다.
>   - register 8 → supersede 145(92건은 이미 만료 시각이 지남, `--by 1.5.1`) → activate 1→2.
>   - 결과: 8 ACTIVE + `ACC_HIDDEN_GEM@1.0.0=RETIRED`. 예상과 같다.
> - **6-5 runner: 멈춤.**
>   - 부팅 +243 s 에 stock-runtime 혼자 private 3.85 GB(최고 4.05 GB, 작업집합 최고 3.76 GB)였고, 아직 SERVING 전이었다.
>   - 호스트 여유가 533 MB 로 떨어져 HOST GUARD 가 스택을 내렸다(96.7 s, stop 5회째).
>   - 궤적: +33 s 443 MB → +99 s 1.3 GB → +132 s 2.46 GB → +231 s 3.17 GB.
>   - 러너 부팅 최대와 SERVING 까지 시간은 아직 모른다. 4 GB 보다 크다. → 재부팅 뒤 실측(아래 '13:20~13:54')으로 정했다.
> - **재부팅 뒤 13:20~13:54(97 이 띄움, all phases passed).**
>   - 단계: restore 9 s · runner-key · init 205 s · preview-check(0) · shim · firstboot · packages · uncache · runner 920 s · restart 191 s · legacy 386 s · restore 10 s. 모두 exit 0 이다.
>   - 러너 부팅 메모리(1초 샘플러 `sampler-20261012-132021`, `reduce-boot-mem.py`)
>     - runner(캐시 없음 = 운영 첫 부팅): SERVING 310 s, BOOTED +240 s.
>       - stock-runtime 최고 private 4,047 MB, 작업집합 3,775 MB. 같은 순간 스택 합 private 3,934 MB(+222 s).
>       - 호스트 여유 9,149 MB 에서 최저 3,520 MB(+165 s)로 내려갔다. 차이 5,629 MB.
>       - 단계별 private 증가: daily_backfill +677 MB(62.6 s) · restore +1,579 MB(110.5 s) · intraday_seed +1,042 MB(29.5 s).
>     - restart(캐시 있음 = 평시 재기동): SERVING 183 s.
>       - stock-runtime 최고 private 4,295 MB, 작업집합 4,002 MB.
>       - 호스트 여유 10,043 MB 에서 최저 5,921 MB 로 내려갔다. 차이 4,122 MB.
>       - 이 부팅에는 journal_replay 65 s 가 생겼다.
>     - legacy A(캐시 있음): stock-runtime 최고 private 4,303 MB, SERVING 178 s.
>     - execd 최고 private 82 MB.
>     - 900 MB 보호선에는 걸리지 않았다.
> - 재부팅 뒤 이어 하기:
>   - `restore` 로 6-2 백업에서 사본 DB 를 10/5 로 되돌린다. human.sqlite 에 남은 STOP 명령도 함께 지워진다.
>   - 그다음 이 순서로 한다: `runner-key` → `init` → `preview-check` → `shim` → `firstboot` → `packages` → `uncache` → `runner -RunMinutes 10` → `restart` → `legacy` → `restore` → `cleanup`.
>   - prep 은 다시 하지 않는다. 사본 바이너리가 521799c5 그대로다.
>   - init 은 다시 한다(약 4.4분, 97 10:2x).
>     - 97 이 10:19 에 운영 deploy.toml `[runner]` 에 `gate_preview_every_s = 0` 을 넣었다. 09:38 prep 이 복사한 사본에는 이 키가 없다.
>     - `runner-key` 가 운영 `[runner]` 표를 바이트 그대로 사본에 옮긴다. 10:19 기준 차이는 이 한 줄이고, 그 뒤에 바뀐 `[runner]` 줄도 함께 옮겨져 기록된다.
>       - prep 은 `[runner]` 를 고치지 않으므로 사본 고유 값은 잃지 않는다. `C:\stock` 경로가 든 줄이 있으면 옮기지 않고 멈춘다.
>       - tomllib 으로 양쪽이 0 으로 읽히는지 확인한다. 파일 전체의 나머지 차이는 `tools\op-drift-*.txt` 에 남는다.
>     - `init` 은 그 파일로 deploy init 을 다시 돌린다. `preview-check` 는 새 `shadow_config.json` 의 `runner.gate_preview_every_s` 가 0 인지 확인한다.
>     - 그래야 러너가 운영처럼 미리보기 없이 돈다. 0 이면 두 번째 시세 판독기를 열지 않는다(`shadow_config.rs` `gate_preview`). 이 판독기는 부팅이 끝난 뒤(`set_gate_preview`) 열리므로, 부팅 단계가 아니라 부팅 뒤 메모리에 걸린다.
>     - 새 deploy 파일에는 shim 이 없어서 `shim` 을 다시 한다.
>   - `uncache`(5a SB-19 10:2x)
>     - 러너 restore 단계는 `<state>\regular_sessions` 캐시가 있으면 읽는다. 운영 `C:\stock\state` 에는 아직 없으므로 첫 Shadow 부팅은 캐시 없는 부팅이다.
>     - 6-5 부팅이 09:57~09:58 에 사본 캐시를 썼고, DB restore 는 이 캐시를 지우지 않는다.
>     - 그래서 `uncache` 가 캐시를 `backup\regular_sessions-aside-*` 로 옮긴다(삭제 아님). 10-12 10:26 에 한 번 옮겨 두었다.
>     - 결과: `runner` 는 캐시 없는 부팅(운영 첫 부팅)이고, `restart`·`legacy` 는 캐시 있는 부팅(평시)이다.
>     - 스택을 띄울 때마다 rehearsal.log 에 `before <단계> - regular_sessions: …` 줄이 남는다.
>   - 한 줄로 돌린다(cleanup 제외): `pwsh -NoProfile -File C:\t\33-shadow-evidence\tools\resume-after-reboot.ps1`. 진행은 같은 폴더 `rh-progress.txt` 에 남는다.
>     - init·runner·restart·legacy 는 여유 8 GB 가 될 때까지 최대 20분 기다린 뒤 시작하고, 안 되면 부팅 없이 멈춘다(97 승인 10-12). init 도 같은 게이트다. deploy init 이 러너 부팅을 프로세스 안에서 돈다(3.77 GB private).
>     - 다른 단계는 2 GB 다. 09:55 부팅이 여유 4.35 GB 에서 시작해 보호선에 걸렸기 때문이다.
>     - 1초 메모리 샘플러(5a SB-19)가 함께 돈다. 출력은 `C:\t\33-shadow-evidence\sampler-*` 의 mem.csv·events.csv·procs.csv 다.
>     - cleanup 은 5a 가 사본이 필요 없다고 한 뒤에 한다.
>   - §5.1-9 값은 두 가지로 적는다. 하나는 시작 직전 여유 − 부팅 중 최저 여유, 다른 하나는 같은 순간 리허설 스택 프로세스 합이다. 리허설 스택에는 collector·broker_view·`[[paper]]` 가 없다. 그래서 실제 Shadow 스택 최대는 리허설 값 이상이다(97 10-12).
>     - Shadow 시작 조건에는 캐시 없는 `runner` 부팅의 값을 쓴다. 캐시 있는 `restart` 값은 평시 재기동 값으로 따로 적는다.
>     - 집계: `python -I C:\t\33-shadow-evidence\tools\reduce-boot-mem.py <sampler 폴더> C:\t\33-shadow\logs\rehearsal.log`.
>       - 부팅마다 캐시 상태, SERVING 까지 시간, 시작 직전·최저 여유, 같은 순간 합의 최대, 프로세스별 최대, runtime 단계별 시각과 private 증감을 낸다.
>       - 결과는 `boot-mem-summary.txt`·`boot-mem-stages.csv` 다. 09:55 로그로 만든 합성 표본으로 미리 시험했다.
> - 33 세션이 없으면 97 이 같은 줄로 돌린다.

- **언제·누가.**
  - 1·3·3b(C0-2) 뒤에 한다. IDENTITY_CHANGE 와 C0 원장이 들어간 lake 로 deploy init 리허설·러너 부팅을 재야 Shadow 와 원장이 같다.
  - C0-2 가 05:00 전에 끝나지 않으면 설치 뒤 C0-2 → 리허설 순서가 된다.
  - 9 전에 33 이 한다.
  - 설치·Shadow 실행과 겹치면 안 된다. 배포 스크립트 step c·o·h 는 이미지 **이름**으로 프로세스를 센다.
  - 키 0. 운영 DB·운영 `bin` 은 쓰지 않는다(§3.1).
- **명령.** `pwsh -File C:\Users\ddolm\orca\stockbot-v3\docs\research\2026-10-11-shadow-readiness\rehearse.ps1 -Phase <단계> …` 를 아래 순서로 실행한다.
  - 행마다 그 단계의 합격 기준이다.
  - `7` 표시 행이 step o 리허설이다. 순서는 운영 step o 와 같다: 운영자 편집·deploy init → 첫 부팅 → 레지스트리.

| 순서 | `-Phase …` | 합격(무엇을 보면 통과) |
|---|---|---|
| 6-1 | `prep -TaskStoreShim -Backup C:\stock\backup\pre-deploy-20261012b` | DB 3개 sha = 백업 manifest(runtime 10 · execution 5) · 바이너리 = 설치본 사본 · 리허설 운영자 파일에 운영 패키지 줄(S04 1.0.0 + ACC) · `[[paper]]` 표는 없다 — prep 이 지운다(1e8a47d5: 리허설 execd 가 정민님 키 파일과 운영 토큰 캐시 `C:/stock/state/kis-paper` 를 쓰지 않게) |
| 7-1 | `init -Edit set -Commit 521799c5`(10-12 2차 설치 릴리스, 스탬프 `20261012b`) — 시작 하한 `-MinFreeMb`(기본 3072 MB; 97 기준 2 GB 로 돌리면 `-MinFreeMb 2048`). `-TaskStoreShim` 은 붙이지 않는다(6-3 의 거부 확인 뒤 6-4 `shim` 이 붙인다) | 로그의 편집 보고 = 패키지 8줄 · 표 `+STRUCTURE.SETUPS` `−OHLCV.M30 −OHLCV.H1 −STRUCTURE.BREAKOUT −BENCHMARK.MA50_MA200 −CALENDAR.TRADING_DAYS −THESIS.INVALIDATION −ACCUMULATION.TRANCHE_DUE` · `HIDDEN_GEM.GRADE` 주석 갱신. deploy init exit 0 · `rehearsal: Runner::boot passed with` 줄에 8개 전부·ACC 없음(`rehearsal names the set`) · 출력에 `refus` 없음. 소요·최고 작업집합·최저 여유 메모리 기록 — 셋업 8개(전 유니버스 STRUCTURE.SETUPS)로 처음 재는 값. 편차 1: 원장 라벨 재계산(`Set-ShadowLedgerLabel`)은 배포 스크립트에만 있어 리허설 사본은 설치 때 라벨을 쓴다. deploy init 은 라벨이 비어 있지 않은지만 보므로 합격 판정에는 영향이 없다 |
| 6-2 | `backup` | step d 와 같은 `state_db.py backup` 성공(runtime 10 · execution 5 — 첫 부팅 전이어야 함) |
| 6-3 | `firstboot` | 비승격·봉인 그대로 → `legacy_scan_incomplete` 거부(§4.4 를 새 릴리스로 재확인 — 기대값이 거부). 관리자 셸에서 돌리면 작업 정의를 다 읽으므로 거부 없이 이관까지 간다 — 그때는 이 행이 6-4 의 측정을 대신하고 6-4 는 건너뛴다 |
| 6-4 | `shim` → `firstboot` | 이관 10→21 · 5→8 소요(`HOST_OPEN_STAGE`)와 SERVING 까지 시간 · 세대 21/8 |
| 7-2 | `packages` | `package-set.ps1` `Invoke-PackageSetRegistry`. handover S04 1.0.0 = 열린 후보 145 · lot 0 이 기대값(10-11 밤 실DB 읽기 전용 조사와 같음 — §5.1-5) → `register` 1회(8개) → `supersede S04_SWING_BREAKOUT@1.0.0 --by 1.5.1`(145 SUPERSEDED) → handover 재확인 clear → `activate` 1회 → list = 8 ACTIVE + `ACC_HIDDEN_GEM@1.0.0=RETIRED`. `work\packages.json` |
| 6-5 | `runner -RunMinutes 10` | 셋업 8개로 러너 SERVING · 부팅 단계별 시간 · 메모리 궤적·최고치(runtime·execd) · `sla.json` 측정 축 · `SHADOW_SLOW_STEP` 반복 여부 |
| 6-6 | `restart` | 데운 DB 재시작·복원·`host_migrate` 표지 |
| 6-7 | `legacy` | 스크래치 legacy_root 실험 A(서빙 중 READY 철회·회복) · B(manifest pid) · C(부팅 거부·재시작 예산) |
| 6-8 | `restore` | `state_db.py restore` 소요 · 세대 10/5 복귀(증거는 먼저 `C:\t\33-shadow-evidence`) |
| 6-9 | `cleanup` | 리허설 프로세스 0 · 지운 용량 보고 |

- **실패 시.** 리허설은 운영에 쓰지 않으므로 되돌릴 것이 없다. `stop` → `cleanup` 하면 된다. 실행 중 여유가 900 MB 미만이면 스크립트가 스택을 내리고 멈춘다(호스트 보호).
  - **7-1 거부**(`capabilities states what the deployment does not bind` · `is not stated` · 컴파일 거부 등) = 9 의 step o 가 같은 이유로 멈춘다는 뜻이다. Shadow 전에 `package-set.ps1` 를 고쳐 다시 커밋하고, 7-1 부터 다시 한다.
  - **7-2 에서 lot > 0** = drain(정민님 승인)이 먼저다. Shadow 를 보류한다.
  - **6-5 메모리**가 OPS-15 예산(512 MiB)을 넘으면 Shadow 는 시작할 수 있다. 다만 soak 시계 조건(§3.8)을 정민님이 정해야 한다.

#### 8. 데스크 메모리·지연 실측

- **언제·누가.** 1 이 새 데스크를 띄운 뒤(step j)에 33 이 한다. 6~7 이 끝난 뒤(메모리 경쟁 없이), 9 전에 한다.
- **명령.**
  - 메모리: 기동 +5분 · +30분 · 지연 측정 직후에 3회 읽는다(읽기 전용).

    ```powershell
    Get-Process stock-surface | Select-Object Id, StartTime, @{n='ws_mb';e={[int]($_.WorkingSet64/1MB)}}, @{n='peak_ws_mb';e={[int]($_.PeakWorkingSet64/1MB)}}, @{n='private_mb';e={[int]($_.PrivateMemorySize64/1MB)}}
    ```

  - 지연: plan/UI.md §11 예산을 `ui/desk/scripts/perf-gate.mjs` 로 잰다.
    - 자체 headless Chrome 프로필을 쓰고, 끝나면 그 프로필만 지운다.
    - node v24.19.0 · Chrome 설치를 10-11 밤 확인했다.

    ```powershell
    node C:\Users\ddolm\orca\stockbot-v3\ui\desk\scripts\perf-gate.mjs --base http://127.0.0.1:9120/ --out C:\t\33-perf --json
    ```

- **합격.**
  - perf-gate exit 0 = §11 예산 전부 통과: 첫 화면 차가운 3 s · 따뜻한 1.5 s · 전환 600/150 ms 등.
  - 다른 exit: 1 = 예산 실패(목록이 나옴) · 2 = 준비 안 됨 · 3 = 하네스 오류.
  - 메모리는 예산이 없다(§11 은 전송량·지연 예산뿐). 기준선과 비교해 기록한다:
    - 설치본 20261011c 데스크(16:45 기동, 10-11 22:2x 읽음): private 2,805 MB · WS 323 MB · WS 최고 1,686 MB.
    - 고치기 전 기록: 6.2 GB(35634ae9).
    - 30분 동안 private 가 계속 늘면 보고한다.
- **실패 시.** 측정만 하므로 되돌릴 것이 없다. `C:\t\33-perf` 는 결과를 문서에 옮긴 뒤 지운다. perf-gate 가 실패하면 화면 문제로 97·5a 에 보고한다. Shadow 를 막을지는 97 이 판단한다.

#### 9. Shadow 시작

§5.1 조건을 확인한 뒤 §5.2 의 한 줄을 실행한다(정민님 관리자 PowerShell, `-Stamp 20261012b`). 이 순서에서 운영 레지스트리를 바꾸는 것은 step o 가 처음이다. step o 가 하는 일:

1. 운영자 편집: 패키지 8줄 · 표 +1/−7 · HIDDEN_GEM.GRADE 주석 · 원장 라벨.
2. deploy init.
3. 첫 부팅 이관.
4. handover.
5. register.
6. supersede.
7. activate 1회.

계약 v1.5 §0 의 "1.5.0 활성화 때 1.4.0 = NO_NEW" 는 해당이 없다. 1.4.0 은 배포된 적이 없다(운영 레지스트리 = S04 1.0.0, 97). S04 는 1.0.0 → 1.5.1 재버전 경로(supersede → activate)를 탄다(결정 c: 1.5.1 = 1.5.0 에서 A4 를 뺀 판, S10 은 1.0.1 신규).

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

> 이 절의 명령은 정민님의 Shadow 승인 뒤 PM 97(또는 정민님)이 실행한다. 33 은 실행하지 않는다.
>
> - 스탬프 `20261012b`·보관본 `archive-20261012b`·백업 `pre-deploy-20261012b` 는 10-12 설치(§3.2~3.6 의 1) 기준이다. 그 설치가 다른 스탬프로 돌았으면 그것으로 바꿔 쓴다.
> - 승격 실행이 필요함은 §4.4 시험으로 확인했다(2026-10-11).
> - 소요 시간은 §3.2~3.6 의 6~7 리허설로 확정한다.

### 5.1 시작 전 조건(모두 확인 뒤 실행)

1. **설치 완료.**
   - 스탬프 `20261012b`, `C:\stock\tmp\deploy-20261012b\deploy-state.json` 에 `commit`·`bundle`·`backup_manifest` 가 있다(§3.2~3.6 의 1).
   - Shadow 단계는 반드시 **같은 `-Stamp 20261012b`** 로 돈다. o·h 가 이 파일의 릴리스·번들을 읽고, 롤백이 이 스탬프의 백업·보관본을 쓴다.
   - 새 릴리스 세대 = runtime 21 · execution 8(`rust/stock-domain/src/sqlite.rs` 본선 9ebe976c: `RUNTIME_SCHEMA_VERSION` 21 · `EXECUTION_SCHEMA_VERSION` 8). 운영 DB 는 아직 10/5 다(10-11 밤 확인, 설치는 이관하지 않음). 이관은 step o 의 첫 부팅이 한다.
2. **배포 스크립트(저장소 작업 트리 — Shadow 단계는 저장소의 스크립트를 실행한다).** 다음이 모두 들어 있어야 한다:
   - step o 세트: 31dd830e = STR-31 세트·capability 표·한 번의 activate · e59f1e3f = HIDDEN_GEM.GRADE 주석·freshness · 7932c75d = 원장 라벨 재계산.
   - step h 로그: e540cb2f·b604384b.
   - `-RollbackNoStart`.
3. **IDENTITY_CHANGE 적용됨**(§3.2~3.6 의 3). 다시 dry-run 하면 `unchanged 9` 다.
   - step o 가 그 원장으로 `[runner] corporate_action_revision` 을 다시 쓴다.
   - 로그 줄: 설치 뒤 원장이 바뀌었으면 `[runner] corporate_action_revision <설치 때 값> -> <지금 값>`, 아니면 `… <값> (unchanged)`. 10-12 실제 = `(unchanged)` — IDENTITY_CHANGE 가 2차 설치(07:5x) 전에 적용돼 설치 때 이미 그 값이었다(감사 `2026-10-12-system-audit-ops.md` D5).
4. **6~7 리허설 통과.** 새 릴리스로 사본에서 다음이 모두 통과했다:
   - step o 편집 + deploy init(세트 8, `refus` 없음).
   - 레지스트리 순서(8 ACTIVE + ACC RETIRED).
   - 러너 부팅.
   그리고 리허설 프로세스가 0 이다(`cleanup` 끝).
5. **레지스트리 예상(10-11 밤 운영 `runtime.sqlite` 읽기 전용 조사, `mode=ro`, 크기·수정 시각 불변).**
   - 열린 lot 0 · 진행 중 주문 0 · 살아 있는 자본 예약 0.
   - 열린 후보는 `S04_SWING_BREAKOUT` 1.0.0 의 145건뿐이다(OBSERVING 53 · SCENARIO_READY/ARMED 9 · SCENARIO_READY/WATCH 83). ACC 는 0건.
   - supersede 를 막는 진입 상태는 Triggered·OrderPending·Active 다(`packages.rs:1662`). 그러므로 step o = 145건 SUPERSEDED → activate 로 예상한다.
   - 최종 판정은 첫 부팅 이관 뒤의 handover 다. lot > 0 이면 step o 가 drain 안내를 찍고 레지스트리를 바꾸지 않은 채 멈춘다(drain = 정민님 승인).
6. **§2 판정표의 BLOCKER 처리.** 항목 7 준비도 탐침(KR·US) 결과 READY · 항목 8 은 97 판단 · OWNER 항목은 정민님 결정.
7. **§4.2.** cutover 생성 시각 대조(9c0c533c)는 2차 설치본 521799c5 에 들어 있다(`git merge-base --is-ancestor 9c0c533c 521799c5` exit 0, 10-12 08:0x). manifest 보관 이름 변경은 필요 없다. 1차 설치본 90193ac6 에도 있었다(본선 HEAD 에서 갈라짐) — 그 전 설치본 eb23c801·fd444624 에는 없었다.
8. **저장소 인터프리터 0.** 모든 세션이 `C:\stock\venv-dev\Scripts\python.exe` 를 쓰고 실행 중인 저장소 python 이 없어야 한다. 사전 점검(acc04a7c)이 o·h 직전에 다시 본다.
9. **메모리.**
   - cargo/rustc 없음 — 다른 프로젝트의 것도 센다(메모리는 기계 전체다. 10-12 08:29 crypto 의 `cargo test` 4프로세스로 여유 1.06 GB, 2a).
   - 물리 여유 ≥ (실측 최대 + 1 GB)(97 결정, 10-12). 최대는 deploy init 이 아니라 **러너 부팅**이 정한다.
     - 10-12 리허설 실측: step o 의 deploy init 은 작업집합 3,486 MB(private 3,766 MB, 264 s)였다.
     - 러너 부팅은 stock-runtime 혼자 private 4.05 GB 에서도 오르던 중(+243 s, SERVING 전) 호스트 보호로 멈췄다.
     - 그래서 하한은 5.1 GB 를 넘는다. 재부팅 뒤 리허설의 러너 부팅 최대로 이 줄을 확정한다.
     - **확정(10-12 13:54 리허설, 위 6~7 상태): 물리 여유 ≥ 6.6 GB.**
       - 근거 하나: 캐시 없는 첫 부팅에서 호스트 여유가 5,629 MB 줄었다. 여기에 1 GB 를 더했다.
       - 근거 둘: 스택 자체로 보면 stock-runtime 최고 private 이 4.30 GB 다(캐시 있는 재부팅 쪽이 더 크다). 1 GB 를 더하면 5.3 GB 다.
       - 둘 중 큰 값을 조건으로 둔다. 호스트 차이에는 같은 시각 다른 세션의 부하도 섞여 있다. 하지만 실제 Shadow 도 같은 기계 상태에서 시작하고, step o·h 에는 메모리 정지 장치가 없다.
       - 리허설 스택에는 collector·broker_view·`[[paper]]` 가 없다. 운영에서 그 둘은 수십 MB 다(10-12 실측 stream 34 MB·broker-view 21 MB 작업집합).
       - h 직후 §5.4-12(호스트)에서 여유를 다시 본다.
     - step o·h 에는 메모리 정지 장치가 없다. `Wait-FreeMemory`(1.5 GB)는 step a 에만 있다(`deploy-20261006.ps1:1210`).
     - OPS-15 예산 512 MiB 의 8배를 넘는다. soak 시계 조건(§3.8, MemoryPeak)은 정민님 결정이다. 러너 부팅 4 GB+ 의 원인 분해는 별도 과제로 제안했다(97).
   - 리허설 스택이 떠 있지 않음 — 이미지 이름으로 세므로 step c 가 거부한다.
10. **시점.** KR·US 장 밖. 10-12(월)이면 KR 마감 뒤(15:40~)부터 US 정규장(22:30 KST) 전이 맞다. 수집기 창은 KR 08:50부터다.
11. **모의.**
    - `[[paper]]` 가 설치에 들어갔고(§3.2~3.6 의 2) 키 파일이 아직 없으면, venue 는 `DISABLED PAPER_ENV_MISSING`, 계좌는 `EXCLUDED PAPER_ACCOUNT_NOT_OPENED`(`paper_account_status.json` — venue 가 브로커 현금을 보내지 않아서) 이고 Shadow 는 READY 다(설계, `a_paper_account_declared_before_its_key_is_off_and_shadow_is_ready`; 10-12 실제 두 코드 그대로).
    - `KIS_PAPER_SUBMIT=1` 은 별도 승인이다(런북 §2 S6).
12. **soak 를 셀 거라면**(§3.8): 시작 직전 재부팅 → w32time 동기 확인(관리자) → 시작. 기반 측정만이면 생략할 수 있다.

### 5.2 실행 명령

먼저 계획 미리보기를 한다(읽기 전용 — 상태를 바꾸는 줄은 `WHATIF:` 로만 찍힌다).

- 로그가 설치 로그에 섞이지 않게 다른 스탬프를 쓴다.
- 그 스탬프에는 `deploy-state.json` 이 없으므로 릴리스 확인(세대·패키지 diff)은 저장소 HEAD 기준으로 찍힌다. 미리보기에는 무해하다. 본 실행은 반드시 `-Stamp 20261012b` 다.
- 10-11 밤에 `-Step o` 만으로 미리보기했다. 결과: 패키지 8줄·표 +1/−7·HIDDEN_GEM.GRADE 주석 계획 로그 → first boot 지점에서 정지(운영 DB gen 10/5) → exit 0, deploy.toml 불변.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart -Stamp 20261012w -WhatIf
```

본 실행은 아래 한 줄을 **관리자 PowerShell** 에 그대로 붙여 넣는다.

- 비승격이면 step o 첫 부팅이 거부된다(§4.4 시험으로 확인).
- `-PackageSet` 은 쓰지 않는다. 기본값이 STR-31 세트이고, `-RetireStrategies` 기본값이 ACC_HIDDEN_GEM 이다.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Step b,c,g,o,h,i,j,k,m,n,l -StopDesk -ShadowStart -Stamp 20261012b
```

단계 의미(스크립트 머리말):

- **b** 감시기·desk_sections 를 끈다.
- **c** 단독 수집기·토스 읽기를 멈추고(끝에 재등록·기동, stockctl 에 양보) 데스크를 내린다.
- **g** DB 를 예열한다.
- **o** STR-31 세트를 활성한다:
  1. 운영자 편집: 패키지 8줄, capability 표 +STRUCTURE.SETUPS / −7, HIDDEN_GEM.GRADE 주석, 원장 라벨.
  2. deploy init 리허설.
  3. 첫 부팅(러너 없이) 이관 10→21 / 5→8.
  4. 전략별 handover.
  5. register 1회.
  6. supersede(S04 1.0.0 후보 145).
  7. activate 1회: 8 ACTIVE + ACC_HIDDEN_GEM RETIRED.
- **h** 러너를 띄운다(`schtasks /run "STOCK Rust runner"`, Highest) → SERVING → 세대 21/8 확인.
- **i** desk_sections 씨앗·예약.
- **j** 데스크.
- **k** 감시기.
- **m** runner_inputs 3작업을 켠다.
- **n** 로그온 러너 줄을 복원한다.
- **l** 요약.

실행 로그 = `C:\stock\logs\deploy-20261012b.log`, 스택 로그 = `C:\stock\logs\stack.log`.

중단되면:

- 스크립트가 "Resume with -Step <next>" 를 찍는다.
- **o 의 첫 부팅 정지는 최대 4분 걸릴 수 있다(10-12 실측, SB-27).** `execution.sqlite` 에 대조 이력이 있으면 execd 가 브로커 증거를 기다리며 감사 stop 으로 내려가지 않고, stockctl 이 STOP 뒤 120 s 에 FAILED, 다시 120 s 뒤 execd 를 강제 종료한다. 이것은 멈춤이 아니다 — 스크립트(`Stop-FirstBoot`, 리드 46 승인 10-12)는 STOP 을 한 번만 보내고 `2 × stop_timeout_ms + 60 s`(지금 300 s)까지 기다리며 보류 사유와 강제 종료를 로그에 남긴다. 그 뒤 h 의 execd 는 `dirty_restart=true`(거부 아님). 그 시간이 지나도 남아 있으면 o 가 멈추고, 그때만 손으로 끈 뒤 `-Step o,h,i,j,k,m,n,l -ShadowStart -Stamp <stamp>` 로 다시 한다(세대가 이미 맞으면 첫 부팅을 건너뛴다).
- o 가 supersede 뒤에 멈췄으면 `NOT ACTIVATED AFTER THE SUPERSESSION - DO NOT START THE RUNNER` 가 찍힌다. 그때는 h 로 가지 말고 원인을 고친 뒤 `-Step o,h,i,j,k,m,n,l -ShadowStart -Stamp 20261012b` 로 o 부터 다시 한다(supersede·register 는 멱등).
- h 가 SERVING 뒤 표지 확인에서 멈췄으면 러너는 돌고 있다. `-Step i,j,k,m,n,l -ShadowStart -Stamp 20261012b` 로 이어 간다.
- 단독 둘은 중단 시 꺼진 채 남는다. 롤백이 아니면 `C:\stock\bin\register-collector-standalone.ps1 -Child collector -Run` / `-Child broker_view -Run`.

### 5.3 되돌리기 — 두 단계

**(A) Shadow 멈춤(데이터·릴리스 유지)** — 운영 문제(데이터 이상·과부하·판단 보류)일 때. DB 는 세대 21 로 남고 다음 시작은 h 부터.

```powershell
schtasks /change /tn "\STOCK\STOCK Stack watchdog" /disable
C:\stock\bin\stockctl.exe stop C:/stock/state --namespace stockbot-shadow --runtime-sid S-1-5-21-1367474777-677569335-3138092759-1001 --account KR-SHADOW-1 --config C:/stock/deploy/stockctl.toml
```
(`human IPC timeout` 이면 15초 뒤 같은 명령 재시도 — 스크립트 `Stop-Stack` 과 같은 방식.) 그 뒤: runner_inputs 3작업 끄기(`STOCK Data symbol_features kr_status_hot`, `STOCK Data runner_inputs disclosures_kr`, `… disclosures_us`) · 로그온 러너 줄 다시 보류(`C:\stock\tmp\deploy-20261012b\stack-boot.cmd.held` → `C:\stock\bin\stack-boot.cmd`) · 감시기 켜기(러너 STOPPED 는 건드리지 않음). 단독 수집기·토스 읽기는 stockctl 이 사라지면 스스로 넘겨받는다(최대 15분, 즉시 원하면 `-Run`).

**(B) 전체 롤백(세대 10/5 DB + 직전 릴리스 = 1차 설치본 90193ac6)** — 릴리스 결함일 때.

- **`-RollbackArchive` 를 반드시 이번 설치의 보관본으로** 준다(기본값 archive-20261005 는 09-29 릴리스).
- **`-RollbackNoStart` 를 반드시** 붙인다. 90193ac6 은 Shadow 를 서빙한 적이 없다 — 붙이지 않으면 h 이후 롤백이 그 러너를 자동 기동한다. `-RollbackNoStart` 는 본선 스크립트에 e540cb2f 부터 있다 — 그 전 스크립트로 실행하면 알 수 없는 매개변수로 **아무것도 하지 않고** 멈춘다:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1 -Rollback -Stamp 20261012b -RollbackArchive C:\stock\bin\archive-20261012b -RollbackNoStart
```
하는 일: 감시기·desk_sections 끔 → 데스크 정지 → 감사 stop(15초마다 재시도, 5분) → DB 복원(`backup\pre-deploy-20261012b`, 운영 파일은 `post-deploy-<시각>` 으로 보존) → 보관본 파일 복원 → 작업 상태 복원 → m·n 되돌림 → 데스크 → 감시기. Shadow 동안 쌓인 기록은 보존 폴더에만 남는다. LIVE-12 기업행동이 lot 에 적용된 뒤에는 바이너리만 되돌리는 롤백이 불가(머리말 "NO BINARY-ONLY ROLLBACK") — 이 (B) 경로만 쓴다.

**step o 의 레지스트리 변경은 (B)로만 되돌린다.**

- RETIRED 는 끝 상태다. ACC_HIDDEN_GEM 을 RETIRED 로 둔 리비전 뒤에는 `stockctl packages rollback` 으로 앞 리비전(ACC ACTIVE)으로 갈 수 없다(`packages.rs` `membership`: 한 번이라도 RETIRED 로 배포된 패키지는 다시 ACTIVE·NO_NEW 불가 — `RetiredTerminal`).
- supersede 로 닫힌 S04 1.0.0 후보 145건도 다시 열 수 없다.
- (B) 의 DB 복원만이 step o 이전 레지스트리(백업 `pre-deploy-20261012b` 안)를 되돌린다.
- deploy.toml 은 (B) 가 보관본의 것으로 되돌린다. 보관본 = 설치 step e 때의 파일 = 패키지 S04 1.0.0 + ACC.

**셋업 사다리 로트가 한 번이라도 열린 뒤에는 이전 릴리스로 되돌리지 않는다**(WP-D a004e688, 근거 2a 보고). `LadderMemory` 에 `setup` 필드가 생겼다(`manage.rs:2327-2336`). 이 구조체는 `deny_unknown_fields` 이고, `setup` 필드는 셋업 사다리 로트에만 기록된다. 그래서 옛 바이너리는 `setup:true` 사이드카를 복원하지 못한다. 이전 릴리스로 되돌리기는 **셋업 사다리 로트가 처음 열리기 전까지만 안전**하다. 그 뒤에는 롤백 대신 kill + 보호 청산을 먼저 하고 되돌린다.

### 5.4 첫 1시간 확인 항목

**한 번에 돌리기(2a, 8818c8fa).** 아래 표와 '행별 읽기 명령과 합격 기준'의 0~12 를 같은 기준으로 판정해 표로 낸다. 읽기 전용이다. 결과 사본은 `C:\stock\tmp\shadow-first-hour` 에 남고, exit 1 이면 불합격 행이 하나 이상 있다.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\Users\ddolm\orca\stockbot-v3\scripts\ops\shadow_first_hour.ps1 -Stamp 20261012b
```

- h 전에 돌리면 러너 쪽 행은 '미기동'으로 나온다. 정상이다.
- 스크립트가 정한 규칙 두 가지(97 확인):
  - 미리보기 스위치: h 뒤에 두 파일(deploy.toml·shadow_config.json)이 다를 때만 불합격이다. h 전에 다른 것은 step o 의 deploy init 이 shadow_config.json 을 다시 쓰기 때문이다.
  - SLOW_STEP: runner_tick 1초 초과 줄 수 ÷ loop.runner_tick 관측 수가 0.5 이상이면 불합격이다.
  - 1b execd 주행(46 2026-10-13): 지금 `driver_stall.stalled` 이거나 h 뒤 `SHADOW_DRIVER_STALLED` 줄이 있으면 불합격, 실패 중이나 멈춤 전이면 미확인.
  - 1c execd 수명 상태(SB-48 D-6, 설치 뒤 첫 세션부터): READY 합격. DEGRADED 는 위 '스택 상태' 행의 세 조건을 모두 만족할 때만 합격(30초 두 번 읽어 UNKNOWN 수를 비교한다). READY 전(RECOVERING·STARTING)은 기동 뒤 15분 안이면 미확인, 지나면 불합격.
- sla.json 은 v4 이상을 받는다. v5 부터는 stages 에 max_ns 가 있다(SB-11, 본선 반영 10-12 17시, 다음 설치부터 — 칸 상한이라 1 s 근처에서 크게 나오는 쪽으로 틀린다, 아래 11).
- 표의 어느 행이든 판정이 '미확인'이면 사람이 아래 행별 명령으로 읽는다.

| 시점 | 확인 | 명령·위치 | 기대 |
|---|---|---|---|
| h 직후 | 스택 상태 | `C:\stock\bin\stockctl.exe health C:/stock/state --config C:/stock/deploy/stockctl.toml` | stockctl SERVING · runtime/execd `host_safety_verified=true`·`execution_connected=true`·fault 없음 · runtime `READY` · execd `READY`(**설치 뒤 첫 세션부터**, SB-48 D-6: Shadow venue 가 열리며 `EXECUTION_MODE_LOADED` 를 진술한다 — 그 전 릴리스는 `RECOVERING` 이 설계였다; 첫 부팅이 강제 종료로 끝났으면 `dirty_restart=true`, 거부 아님). READY 뒤 `DEGRADED` 는 스크립트 1c 의 세 조건(① 못 채운 조건이 RECONCILE 하나이고 불일치가 전부 `UNKNOWN_RECOVERY` 주문 ② 열린 UNKNOWN 수가 30초 사이 줄거나 execd 기동 뒤 15분 안 ③ 다른 사유 없음)을 모두 만족할 때만 합격, 아니면 불합격 · execd `driver_stall` 없음(1b, 연속 20틱/60초 실패 = 멈춤 = 불합격) · collector IDLE/STREAMING · broker_view SYNCED |
| h 직후 | 부팅 기록 | `C:\stock\logs\stack.log` | `HOST_OPEN_STAGE`(runtime·execd) · `SHADOW_RUNNER_BOOTED` · `SHADOW_BOOT_REFUSED`/`HOST_COMPOSITION_REFUSED`/`old Python daemon` 없음 |
| h 직후 | 세대·패키지 | 요약(l) 줄 · `stockctl packages list C:/stock/state` · deploy 로그 o 절 | runtime 21 · execution 8 · `S04_SWING_BREAKOUT@1.5.1=ACTIVE` · `S04_SWING_RETEST@1.0.0` · `S03S_SWING_PULLBACK_BUY@1.0.0` · `S06_SWING_TREND_FOLLOW@1.0.0` · `S07_EVENT_GAP_FILL@1.0.0` · `S08_EVENT_CONTINUATION@1.0.0` · `S09_VALUE_PULLBACK_BUY@1.0.0` · `S10_WYCKOFF_SPRING@1.0.1` 모두 `=ACTIVE` · `ACC_HIDDEN_GEM@1.0.0=RETIRED` · o 로그에 `supersede: 145 open candidate(s) of S04_SWING_BREAKOUT@1.0.0 …`(첫 부팅 뒤 수와 같아야 함)·`activate: revision N -> N+1` · deploy.toml `corporate_action_revision` = 3 뒤 값 |
| h 직후 | 모의 venue | 설치일 2단계의 합격 기준 · `stack.log` `PAPER_VENUE_STATUS`·`PAPER_ACCOUNT_STATUS` · `C:\stock\state\paper_account_status.json` | 리허설로 보지 않는다(prep 이 `[[paper]]` 를 지운다, 1e8a47d5) · `deploy-init.txt` WARNING 2줄 · `shadow_config.json` 에 `"paper"` · 키 파일이 없으면 venue `DISABLED`·`PAPER_ENV_MISSING`, 계좌 `EXCLUDED`·`PAPER_ACCOUNT_NOT_OPENED` 이고 Shadow 는 READY(설계) |
| h 직후 | 프로세스 | 작업 관리자/CIM | `stock-stream.exe` 1개·`stock-broker-view.exe` 1개(단독 감독은 `collector-standalone.log` 에 양보 줄) · 저장소 `.venv` python 0 |
| 첫 10분 | 틱·지연 | `stack.log` `SHADOW_RUNNER_TICK`·`SHADOW_SLOW_STEP` | 거부(`refused`) 없음 · 1초 넘는 단계가 매 틱 반복되지 않음(과거 09-27~10-04: SLOW_STEP 41,301줄) |
| 첫 10분 | SLA | `C:\stock\state\health\sla.json` | 측정 축 목록(여섯 계수 축) · RSS/private vs 512 MiB · host step p95/p99 vs 10/25 ms |
| 첫 30분 | 데이터 판정 | 틱 기록의 거절 사유·데스크 시스템 › 데이터 상태 | 장 밖이면 신규 진입 없음이 정상. 개장 뒤 `DATA_NOT_READY` 사유가 필수 8종의 어느 것인지(SESSION.ACTIVITY 는 첫 체결 전 `live_tape_only`, af) |
| 첫 30분 | 입력 작업 | `Get-ScheduledTaskInfo` 3작업 | 켜짐·첫 실행 결과 0 · KR `kr_status` 는 매 거래일 07:40 작업이 단일 의존(af) |
| 첫 1시간 | 데스크(5a) | 데스크 | ① 상단 배지(러너 가동·모드) ② 자동 KR/US 레인 대기·관찰 수와 첫 미진입 사유 ③ 추적 종목 계획 블록 `RUNNER_CANDIDATE`·`PIN_NOT_ACTIVE`/`PACKAGE_UNAVAILABLE` 없음 ④ 시나리오 요청 화면 ⑤ 첫 결정의 결정 서랍(`CAPITAL_DECISION` 축·`budget_1r`) ⑥ 시스템 › 데이터 상태 러너 원천 READY ⑦ 후보·보유 실시간 호가(WS 계층) ⑧ 보유 일정(runtime 원천) |
| 첫 1시간 | 게이트 미리보기 스위치(5a·97) | `C:\stock\etc\deploy.toml` `[runner]` · `C:\stock\deploy\shadow_config.json` `runner.gate_preview_every_s` | 시작 값 0(꺼짐 — 10-12 release 실측 최악 259 ms > 250 ms, 97). 두 파일 모두 0 · `sla.json` `stages` 에 `tick.preview` 관측 없음(미리보기가 돈 틱에만 찍힌다, `runner.rs`). 장중 `tick.preview` 실측 뒤 켠다(아래 11) |
| 첫 1시간 | 호스트 | `Get-Counter '\Memory\Pool Nonpaged Bytes'`·물리 여유 | 누수 추세 기록 시작(§3.8), 여유 3 GB 이상 |

#### 행별 읽기 명령과 합격 기준

모두 읽기 전용이다. 숫자는 시점마다 적어 결정 보고에 남긴다.

- `stockctl packages list` 는 `runtime.sqlite` 를 `SQLITE_OPEN_READ_ONLY` 로 연다(`packages.rs` `inspect`).
- sqlite 는 `C:\stock\venv-dev\Scripts\python.exe`(SQLite 3.49)를 `mode=ro` 로 쓴다. 이 PC 에는 `sqlite3.exe` 가 없다.
- python 블록은 작은따옴표 here-string 을 표준 입력으로 넘긴다. 그래서 `$` 가 풀리지 않고, 따옴표가 Windows PowerShell 5.1 의 명령행 인자 처리에 걸리지 않는다. `'@` 는 줄 맨 앞에 둔다.

**0. 공통 — h 뒤의 스택 로그.**

- 스택 로그 줄에는 시각이 없다(자식의 stderr 그대로, `supervisor/log_capture.rs`). 그래서 길이(offset)로 자른다.
- step h 는 시작 직전 길이를 deploy 로그에 적는다: `stack log: … (offset N)`(`deploy-20261006.ps1:1885`). 그 뒤만 읽는다.

```powershell
$m = Select-String -Path C:\stock\logs\deploy-20261012b.log -Pattern 'stack log: (?<p>\S+) \(offset (?<o>\d+)\)' | Select-Object -Last 1
$path = $m.Matches[0].Groups['p'].Value; $offset = [int64]$m.Matches[0].Groups['o'].Value
$fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
try { [void]$fs.Seek($offset, 'Begin'); $since = [IO.StreamReader]::new($fs).ReadToEnd() } finally { $fs.Dispose() }
$lines = $since -split "`r?`n"
```

- h 뒤에 로그가 회전됐으면(자정·크기) 같은 폴더의 `stack.<YYYYMMDD-HHMMSS>.log` 를 같은 offset 으로 먼저 읽는다.

**1. 스택 상태(h 직후).**

```powershell
C:\stock\bin\stockctl.exe health C:/stock/state --config C:/stock/deploy/stockctl.toml; "exit $LASTEXITCODE"
foreach ($s in 'stock-runtime', 'stock-execd', 'stock-stream', 'stock-broker-view') {
  $d = (Get-Content "C:\stock\state\health\$s.json" -Raw | ConvertFrom-Json).snapshot
  '{0}: {1} connected={2} safety={3} collector={4} broker={5}' -f $s, $d.lifecycle_state, $d.execution_connected, $d.host_safety_verified, $d.collector_state, $d.broker_state
}
```

- 합격:
  - exit 0 이고 마지막 줄이 `ok = true` 다. 하나라도 서빙이 아니면 exit 1 이다(`stockctl.rs` `report_health`).
  - runtime·execd 는 `connected=True`·`safety=True` 다.
  - collector 는 `IDLE`/`STREAMING`, broker_view 는 `SYNCED` 다(서빙 판정 = `supervisor/health.rs` `child_serving`).

**2. 부팅 기록(h 직후).**

```powershell
$lines | Select-String 'HOST_OPEN_STAGE|SHADOW_RUNNER_BOOTED|SHADOW_BOOT_REFUSED|HOST_COMPOSITION_REFUSED|old Python daemon' | Select-Object -ExpandProperty Line
```

- 합격:
  - `HOST_OPEN_STAGE` 줄의 `"service"` 에 runtime 과 execd 가 둘 다 있다.
  - `SHADOW_RUNNER_BOOTED` 가 1줄이다. 그 줄의 `release_identity`·`config_sha256` 을 적는다.
  - 나머지 세 패턴은 0줄이다.

**3. 세대·패키지(h 직후).** 기대값은 표 그대로다(33).

```powershell
C:\stock\bin\stockctl.exe packages list C:/stock/state; "exit $LASTEXITCODE"
@'
import sqlite3
for name in ("runtime.sqlite", "execution.sqlite"):
    db = sqlite3.connect(f"file:C:/stock/state/{name}?mode=ro", uri=True)
    print(name, db.execute("PRAGMA user_version").fetchone()[0])
'@ | & C:\stock\venv-dev\Scripts\python.exe -I -
Select-String -Path C:\stock\logs\deploy-20261012b.log -Pattern 'supersede: |activate: revision|corporate_action_revision'
Select-String -Path C:\stock\etc\deploy.toml -Pattern '^corporate_action_revision'
```

- 합격:
  - `packages list` 가 exit 0 이고, 출력에 표의 9개 멤버와 각 상태가 나온다.
  - `packages list` 는 세대가 이 빌드의 것(21)이 아니면 읽기를 거부한다(`SchemaGeneration`). 그래서 exit 0 이면 그것만으로 runtime 21 이다.
  - python 출력이 `runtime.sqlite 21` · `execution.sqlite 8` 이다.

**4. 모의 venue(h 직후).** 리허설로 보지 않는다. prep 이 리허설 사본에서 `[[paper]]` 를 지운다(1e8a47d5). 실설치 뒤 설치일 2단계의 합격 기준으로 본다.

```powershell
Select-String -Path C:\stock\tmp\deploy-20261012b\deploy-init.txt -Pattern '\[\[paper\]\]'
(Select-String -Path C:\stock\deploy\shadow_config.json -Pattern '"paper"' -SimpleMatch).Count
$lines | Select-String '"event":"PAPER_VENUE_STATUS"|"event":"PAPER_ACCOUNT_STATUS"' | Select-Object -Last 2 -ExpandProperty Line
Get-Content C:\stock\state\paper_account_status.json -Raw
```

- 합격:
  - WARNING 2줄이 2단계 표와 같은 문장이다.
  - `"paper"` 가 1곳 이상 있다.
  - 키 파일이 없으면 `PAPER_VENUE_STATUS` 의 `state` 가 `DISABLED`, `reason_code` 가 `PAPER_ENV_MISSING` 이고 Shadow 는 READY 다. 이것은 설계이며 실패가 아니다.
  - 키가 있으면 `ENABLED` 이고, `degraded` 에 대회 목록 `NOT_READY` 가 없어야 한다(대회 목록 경로, 런북 §3).
  - `paper_account_status.json` 은 러너가 돈 뒤에 생긴다. h 직후에 없으면 첫 틱 뒤에 다시 읽는다(2a).
  - `KIS_PAPER_SUBMIT=1` 은 별도 승인이다.

**5. 프로세스(h 직후).**

```powershell
Get-CimInstance Win32_Process |
  Where-Object { ($_.Name -in @('stock-stream.exe', 'stock-broker-view.exe')) -or ($_.Name -eq 'python.exe' -and $_.ExecutablePath -like 'C:\Users\ddolm\orca\stockbot-v3\.venv\*') } |
  Group-Object Name | Select-Object Name, Count
```

- 합격: `stock-stream.exe 1` · `stock-broker-view.exe 1` · `python.exe` 행 없음. 양보 줄 확인은 표 그대로(`collector-standalone.log`).

**6. 틱·지연(첫 10분).**

```powershell
$ticks = $lines | Where-Object { $_ -like '*"event":"SHADOW_RUNNER_TICK"*' } | ForEach-Object { $_ | ConvertFrom-Json }
'logged {0}, refused {1}' -f @($ticks).Count, @($ticks | Where-Object { $_.refused }).Count
$lines | Where-Object { $_ -like '*"event":"SHADOW_SLOW_STEP"*' } | ForEach-Object { ($_ | ConvertFrom-Json).stage } |
  Group-Object | Sort-Object Count -Descending | Select-Object Name, Count
```

- `SHADOW_RUNNER_TICK` 은 조작자가 볼 일이 있는 틱에만 찍힌다(`shadow_config.rs` `runner_log`). 해당하는 일은 거절·생산자 거절·에스컬레이션·후보 닫힘·봉인·시험 등록·바닥값이다.
- 틱의 단계 시간은 이 줄에 없다. 단계 시간은 7·11 의 `sla.json` 에 있다.
- 합격: refused 0 이다. `SHADOW_SLOW_STEP` 의 stage 별 줄 수를 적는다. 기준은 표 그대로다.

**7. SLA(첫 10분).**

```powershell
$sla = Get-Content C:\stock\state\health\sla.json -Raw | ConvertFrom-Json
'{0} samples={1}' -f $sla.schema, $sla.samples
$sla.verdicts | Select-Object axis, metric, status, observed, budget, gap | Format-Table -AutoSize
```

- 합격:
  - 스키마가 `sla_report.v4` 이상이다. 옛 러너가 쓴 표본은 `v3` 이고 `stages` 가 없다(10-11 밤, 10-12 12:11 에 읽어 봄). `v4` 이상이면 새 릴리스의 표본기다. 다음 설치부터는 `v5` 다(SB-11, stages 에 max_ns — 본선 반영 10-12 17시, 지금 설치본 521799c5 는 `v4`).
  - h 전에 읽은 `sla.json` 은 옛 릴리스의 것이다. h 뒤 새 러너의 첫 표본이 쓰인 뒤에 읽는다(2a).
  - `samples` ≥ 1 이다.
  - FAIL 행이 있으면 metric·observed·budget 을 그대로 적어 보고한다.
  - NOT_MEASURED 행에는 `gap` 이름이 있다.
  - 나머지는 표 그대로다.

**8. 데이터 판정(첫 30분).** 최근 30분 무거래 기록의 사유:

```powershell
@'
import sqlite3, time
db = sqlite3.connect("file:C:/stock/state/runtime.sqlite?mode=ro", uri=True)
since = time.time_ns() - 30 * 60 * 10**9
for row in db.execute(
    "SELECT json_extract(record_json, '$.reasons[0]'), substr(json_extract(record_json, '$.missing_condition'), 1, 90), count(*) "
    "FROM no_trade_record WHERE decided_at_ns > ? GROUP BY 1, 2 ORDER BY 3 DESC LIMIT 20", (since,)):
    print(*row, sep=" | ")
'@ | & C:\stock\venv-dev\Scripts\python.exe -I -
```

- 읽는 법:
  - `blocked required capabilities: <id>=<QUALITY>` 는 그 패키지의 필수 데이터가 막힌 것이다. 어느 capability 인지 적는다.
  - `undecidable inputs: …` 는 가드 입력이 빠진 것이다.
  - `market event …ns old, new risk stops at …` 는 **그 종목만** 15분 무체결로 보류된 것이다. §8 의 종목별 규칙이고, 다른 종목은 막지 않는다(`plan.rs` `event_age`). 소형주에서 흔하다.
  - `TRUTH_LAPSED` 는 브로커 진실이 10분 지나 만료된 것이다.
- 합격: 표 그대로다(장 밖이면 신규 진입 없음이 정상).

**9. 입력 작업(첫 30분).**

```powershell
'STOCK Data symbol_features kr_status_hot', 'STOCK Data runner_inputs disclosures_kr', 'STOCK Data runner_inputs disclosures_us' | ForEach-Object {
  $t = Get-ScheduledTask -TaskPath '\STOCK\' -TaskName $_; $i = $t | Get-ScheduledTaskInfo
  '{0}: {1} last={2} result={3} next={4}' -f $_, $t.State, $i.LastRunTime, $i.LastTaskResult, $i.NextRunTime
}
```

- 합격:
  - 셋 다 `Ready` 또는 `Running` 이다. m 전에는 `Disabled` 다(10-11 밤에 읽어 봄).
  - 돈 뒤에는 `result=0` 이다.
  - 아직 안 돌았으면 `result=267011`(아직 실행 안 됨)이고 `next` 가 있다.

**10. 데스크(첫 1시간, 5a).** 데스크 `http://127.0.0.1:9120` 에서 표의 ①~⑧ 을 본다. 게이트 미리보기의 원천은 `GET http://127.0.0.1:9120/api/v1/runtime/gates?market=KR`(`ui.runtime_gates.v1` 의 `preview.items`·`counts`)이다.

**11. 게이트 미리보기 비용(첫 1시간, 5a·97).**

- 10-12 시작 값은 0(꺼짐)이다.
  - 근거: 5a 의 release 실측 최악값 259 ms 가 기준 250 ms 를 넘었다. 97 이 10:19 에 운영 deploy.toml `[runner]` 에 `gate_preview_every_s = 0` 을 넣었다(백업 `deploy.toml.bak-preview-20261012`).
  - step o 의 편집(`Edit-PackageSetOperatorText`·`Set-ShadowLedgerLabel`)은 이 줄을 바꾸지 않는다. 운영 파일을 메모리에서 두 편집에 넣어 PowerShell 5.1·7 양쪽으로 확인했다(10-12 10:2x, 파일 쓰기 없음). `[runner]` 에서 바뀌는 줄은 `corporate_action_revision` 하나다.
  - 설치 릴리스 521799c5 는 스위치 커밋 0cfaeecd 를 포함한다.
  - 장중 `tick.preview` 를 실측한 뒤 켠다. 켜는 순서는 아래 '끄는 법'과 같고, 1 단계만 다르다: 키를 지우거나 15 로 둔다.

- 측정 대상은 러너 OPS-15 단계 `tick.preview` 다. 미리보기가 돈 틱에만 있다(15초마다, 한 번에 최대 128).
- 이 값은 `sla.json` 의 `stages` 에만 있다(`SHADOW_RUNNER_TICK` 줄에는 단계 시간이 없다).
- 창 전체를 합친 p95·p99 다. 최대값은 `sla_report.v5`(SB-11, 다음 설치부터)부터 `max_ns` 로 게시된다.
  - `max_ns` 는 p95·p99 와 같은 규칙으로 잰다: 표본이 든 가장 높은 칸의 상한이다(`soak.rs` `LatencyHistogram::max_ns`). 실제 최대보다 1/16 미만 크고, 작게 나오는 일은 없다.
  - 1 s 를 걸치는 칸은 [973,078,528, 1,006,632,959] ns 다. 그래서 실제 최대가 0.973~1.0 s 여도 `max_ns` 는 1 s 를 넘게 나온다. 끄는 쪽으로 틀리는, 안전한 쪽 오차다.

```powershell
$sla = Get-Content C:\stock\state\health\sla.json -Raw | ConvertFrom-Json
$sla.stages | Where-Object { $_.stage -in @('tick.preview', 'tick.commit', 'loop.runner_tick') } |
  Select-Object stage, observations, @{ n = 'p95_ms'; e = { $_.p95_ns / 1e6 } }, @{ n = 'p99_ms'; e = { $_.p99_ns / 1e6 } }, @{ n = 'max_ms'; e = { if ($null -ne $_.max_ns) { $_.max_ns / 1e6 } } } | Format-Table -AutoSize
$sla.verdicts | Where-Object { $_.axis -eq 'REACTION' } | Select-Object metric, status, observed, budget
```

- 판정: `tick.preview` 의 p95 > 250 ms 이면 끈다. 꼬리값은 `v5` 면 최대(`max_ms` > 1,000 이면 끈다 — 5a 의 기준 '최대 > 1 s' 그대로), `v4`(지금 설치본)면 게시되는 꼬리값인 p99 > 1 s 로 본다. 2a 의 점검 스크립트(`scripts/ops/shadow_first_hour.ps1` 11번)도 `max_ns` 가 있으면 그것을 쓴다.
- 같이 적을 값:
  - 같은 창의 `tick.commit` p95 · REACTION p95 · `loop.runner_tick` p99.
  - 미리보기는 커밋 뒤에 돌므로 REACTION 에는 들지 않고 다음 틱만 늦춘다.
  - 그 지연은 따로 게시되지 않는다. `loop.runner_tick` 과 `SHADOW_SLOW_STEP` 의 `runner_tick` 줄(6)로 본다.
- 끄는 법: 스위치는 본선 0cfaeecd(5a b54b253c 반영)다. 설치 릴리스에 들어 있는지 먼저 본다:

```powershell
git -C C:\Users\ddolm\orca\stockbot-v3 merge-base --is-ancestor 0cfaeecd <deploy-state.json 의 commit>; $LASTEXITCODE
```

- 0 이면 다음 순서로 끈다. 재기동은 정민님이 관리자 PowerShell 로 한다.
  1. `C:\stock\etc\deploy.toml` 의 `[runner]` 표에 `gate_preview_every_s = 0` 을 넣는다. 키가 없으면 15초, `0` 이면 끔이고, 0..=3600 밖은 거부된다.
  2. §5.3 (A) 로 멈춘다.
  3. `C:\stock\bin\stockctl.exe deploy init C:/stock/etc/deploy.toml` 을 돌린다(설치 step f 와 같은 명령). `release_bundle` 은 운영자 파일 `[paths]` 에서 오므로(`deploy.rs`) 번들은 그대로이고, h 의 번들 확인을 통과한다.
  4. 러너를 다시 띄운다(§5.3 (A) 의 '다음 시작은 h 부터').
- 1 이면 키를 넣지 않는다. `[runner]` 는 모르는 키를 거부하므로(`deploy.rs` `RunnerDecl` `deny_unknown_fields`) deploy init 이 멈춘다. 그 릴리스의 미리보기는 15초 고정이고, 끄려면 새 릴리스가 필요하다.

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
| step o 운영자 편집(밤) | `package-set.ps1` `Edit-PackageSetOperatorText` 를 `C:\stock\etc\deploy.toml` 읽기 전용 사본 위에서 Windows PowerShell 5.1·pwsh 7 로 실행 | 설치본(S04 1.0.0 + ACC)에 적용하면 표 계산이 지금 표 16개와 같다(차이는 관리 주석뿐). STR-31: 패키지 8줄 · `+STRUCTURE.SETUPS` · −7 표 · HIDDEN_GEM.GRADE 주석이 S04 1.5.0 optional CONFIRMATORY 로 바뀐다 · CRLF 보존. 두 번째 실행은 변경 0. 단일 경로·`-NoCapabilityReconcile`·max_staleness 불일치는 거부. 사본 끝에 §3.2~3.6-2 의 `[[paper]]` 블록(env_file 은 자리표시 경로)을 붙여도 결과가 같고, 블록은 바이트 그대로 남는다(파일 diff) |
| step o 레지스트리 순서(밤) | `Invoke-PackageSetRegistry` 를 가짜 `stockctl packages`(JSON 상태 파일, packages.rs 관문 재현)에 두 셸로 실행 | 8개 시나리오가 설계대로다: 정상 · 재실행 쓰기 0 · S04 lot · ACC lot · supersede 뒤 activate 거부 → `DO NOT START THE RUNNER` · supersede 거부 · 다른 버전 후보 · 빈 레지스트리 |
| step o WhatIf(밤) | `-Step o -ShadowStart -WhatIf -Stamp 20261011wo` 를 운영 설치본에서 3회 | 계획이 로그에 찍히고 first boot 지점에서 멈춤(운영 DB gen 10/5), exit 0, deploy.toml sha 불변. 생긴 로그는 지웠다 |
| 원장 라벨(밤) | `Set-ShadowLedgerLabel` 을 AST 로 떼어 저장소 checkout 으로 실행, `corporate_action_revision.py` 를 venv-desk `-I` 로 읽기 전용 실행 | 지금 라벨은 `price-policy.2026-10-11.9\|ledger-sha256:c266cbcbfebc97fe`. 사본에서 1줄이 바뀌고 두 번째 실행은 변경 0 |
| 운영 레지스트리 조사(밤) | `C:\stock\state\runtime.sqlite` `mode=ro`(venv-dev `-I`), 크기·수정 시각 전후 동일 | user_version 10. 열린 lot 0 · 진행 중 주문 0 · 예약 0. 열린 후보는 S04 1.0.0 145건(OBSERVING 53 · ARMED 9 · WATCH 83) |
| 데스크 기준선(밤) | `Get-Process` 읽기 | 설치본 20261011c 데스크: private 2,805 MB · WS 323 MB · WS 최고 1,686 MB |
| US edge 세대(밤) | `data\lake\analysis\edge_stats\market=US` manifest 읽기 | CURRENT 7, `price-policy.2026-10-10.6` 로 계산됨 |

### 6.2 사고 1건

정정 커밋 전 인용 확인을 처음에 저장소 루트 `grep -rn … .` 로 띄워, 120초 뒤 백그라운드로 넘어간 그 명령이 `data/`·`node_modules` 를 약 35 MB/s 로 읽으며 디스크를 포화시켰다(15:2x, 디스크 시간 115~196 %·페이징 5,400/s — 게이트 research_run 이 굶음, 97 이 원인 추적). bash 부모와 고아 grep 단계(pid 37084)까지 종료했다. 이후 저장소 검색은 Grep 도구(rg, .gitignore 존중)만 쓴다.
