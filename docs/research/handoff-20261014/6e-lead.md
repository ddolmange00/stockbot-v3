# 리드 6e 노트 (2026-10-14 01:3x~, 정민님 임명)

> 46-lead.md 를 이어받은 리드. 커서 = `aibrain/state/STATUS.md`. 이 파일은 리드가 들고 있는 상태(통합·슬롯·배정·설치 때 할 일)만 적는다.

## 0. 08:2x 현재 — 구조 단순화 트랙 (정민님 07:4x·08:1x 전권 위임)
- 설계: `docs/research/2026-10-14-architecture-simplification.md`(§2-4 다차원·§4-0 실행·§4-1 기능 보존) · 기준 태그 `pre-restructure-20261014` = 96f3731d4 · 중간 빌드 없음, 마지막 한 번.
- de = 판단 층 `stock-judge`(설계 wk/de-codemap `docs/research/2026-10-14-judgment-layer-design.md`; 의도된 변경 I1 손절 > 강한 존 익절 · I2 실패 돌파 > ⑥ 부분 익절 · I3 실패 돌파도 일하는 익절 취소 후 보호 사슬; 보호 관문 사슬 5벌 → 하나; stock-strategy eval Lane 일반화도 de; 열린 Shadow lot 4 → 설치 때 사이드카 1회 변환).
- 8f = 리포트 계약 → 데스크 공백 G4·G6·G7·G9·G11·G12·G15 → 특징 층(레지스트리·텐서, eval Lane 소비).
- 84 = 사유 코드 레지스트리(키 = (소유 기계, 코드), 별칭, 조립 코드 가족; 전수 약 260 core) → 데스크 정비(명세 https://claude.ai/artifact/Aqcuoq1DoXeXvPEicfKmS8 — 계정 전환으로 옛 UpbAF6z6nDkY8Xj8bUehT2 대신, D1–D5 결정 이어받음 + 주문 팝업·실거래 ON 명세, D6–D8 정민님 선택 대기, 대응표 70여 행) + 공백 G2·G5·G8·G10·G14; de 몫 G1·G13.
- 리드: 경계 문서 `plan/impl/STAGE-BOUNDARIES.md`(세 설계에서 모음) · 병합 트리 C:\t\6e-int · 정적 대조.
- 세션 이름(07:0x 재시작 뒤): 리드 = '이미지 속 진행상황', de = stockbot-v3-0d, 84 = stockbot-v3-c7, 8f = stockbot-v3-80.

## 0-1. 재생 비교(S7) — 리드 트랙 (10-14 오후)
- 설계 = wk/6e-replay eeaf3fc9b `docs/research/2026-10-14-replay-compare-design.md`(C:\t\6e-replay). 기존 `tests/shadow_replay.rs` 확장 + `scripts/research/replay_compare.py`(fingerprint·prepare·extract·compare·determinism) + intended/manual toml + PS 5.1 래퍼. 구현 = 리드 coder 서브에이전트(빌드 없음, py_compile 만). 태그 쪽은 같은 하네스를 커밋 없이 덮어 빌드(태그 코드 0 줄).
- 판: **P** = `C:\stock\backup\pre-deploy-20261012b` 사본(gen 10 → migrate_rehearsal 필수) → 10-12·10-13 KR. **L** = live `C:\stock\state` 정지 시점 사본(state_db.py backup, 읽기 전용) → 다음 KR 일, 열린 lot 4 + 사이드카 변환. **L 사본 리드 승인(전권 위임 범위 — 실주문·live·토스·킬·비밀 아님)**: 목적 = 재생 L 판, 만료 = 그 팔 extract 직후 삭제(설계 §7-5). 결과물만 `data/research/replay-compare/<run>/<arm>/` 에 남김.
- 실행 조건: 최종 게이트 통과 뒤, cargo 0, 여유 ≥ 6 GB, 한 팔씩, 첫 팔 30분 시험 구간. 결정성 = 새×새2 Parquet 바이트 + 표 digest 동일.
- 비교기 라벨 id = STAGE-BOUNDARIES §7 첫 열(463f12292 에서 줄당 id 하나로 정리), `--boundaries <main 트리 경로>`.
- **도구 완료**(wk/6e-replay 88e884495·40a7187b2·ba1f393c5·1459b8d76·9f9caec71 → 병합 fd0b5230a, 미빌드): 실행 = `scripts\research\run_replay_compare.ps1 -Run P -From 2026-10-12T08:00:00+09:00 -Until 2026-10-13T20:10:00+09:00 -OutRoot <dir> -WorkRoot C:\stock\tmp\replay-compare -TagTree C:\t\replay-tag -NewTree <최종 트리> -TagExe <태그 shadow_replay exe> -NewExe <새 exe> -NewStockctl <새 stockctl> -Base C:\stock\backup\pre-deploy-20261012b -RehearsalTargetDir <dir> -Retire S04_SWING_BREAKOUT -Arms tag -PilotMinutes 30` → 시험 뒤 -Arms·-PilotMinutes 빼고 전체. L = `-Run L -From 2026-10-14T07:30:00+09:00 -Until 2026-10-14T20:10:00+09:00 -LiveState C:\stock\state -LiveCopyApproved`(-Base 없음, 스택 정지 상태). 태그 exe = `git worktree add --detach C:\t\replay-tag 96f3731d4` + 최종 shadow_replay.rs 덮기(커밋 없음) + 자기 target 으로 `cargo test --release -p stock-host --test shadow_replay --no-run`. 종료 0 = 설명 안 된 차이 0 ∧ new = new2. 결정성은 arm 열 뺀 행 대조(설계 §5-2(a) 정정). 미결: migrate-memory `--at-ns`(de 승인, 메모리 단위에서 생김 — prepare 가 --help 로 감지, 없으면 사본 시각 되돌림), intended.toml 철자 = 첫 대조에서 확인. **설정에 없는 계좌(KR-PAPER-1)**: 부팅은 올리지만 그 lot 이 닿는 manage 호출 전체가 ACCOUNT_GATES_MISSING 으로 거부(Shadow lot 까지) → prepare 가 두 팔 사본에서 그 계좌 행을 DDL 기준으로 삭제(ef87c1d24·f9bc2a98c, 표별 수 run_meta.json). 시험 구간에서 볼 것: 남겨 둔 그 계좌 decision_run 행이 부팅을 막는지, 정지 시점 IPC outbox 미확인 프레임 유무.
- de 에 요청(10-14): 하네스가 부르는 표면(Runner::boot·HostService open·ShadowExecd::new·initialize_accounts·place_instruments·틱/pump) S6 동안 고정, Q1 setup_priority 매칭 축·shadow_config 새 키, Q2 사이드카 변환 설치 진입점(없으면 stockctl 하위 명령 하나 — 설치와 재생 L 이 같은 명령). 결정성 정적 검수(HashMap 순회 → 출력) 리드가 돌리는 중.

## 0-2. 실거래·수동 주문 트랙 (정민님 14:5x, STAGE-BOUNDARIES §9)
- 짓기만, 켜기는 정민님(ON = 계좌별 LIVE_ENABLE 승인 이벤트). 근거 = 토스 Open API 공식 스펙 `docs/research/2026-10-14-toss-openapi/`(b7bf93ca2).
- 배정: 리드 서브에이전트 ① `stock-broker-toss` crate(C:\t\6e-toss, wk/6e-toss — broker-view 의 토스 OAuth·요율을 이 crate 로 모음, 주문은 feature `order-submit`) ② execd 통합(C:\t\6e-livex, wk/6e-livex — venue 일반화·승인 증거 소비·집행 세대 8→9·토스 BrokerAdapter·별도 실거래 execd 인스턴스·`[[live]]`·브로커 백업 손절) · de = 사람 명령 evaluate(NEW_ENTRY·ADD·REDUCE·EXIT·LIVE_ENABLE·LIVE_DISABLE)·사람 lot(V4 축·stop_line·HUMAN_TP)·승인 이벤트 생산자 · 84 = 주문 팝업(종목분석 화면 위 접고 펴는 창, 차트 선)·명령 표면 확장·자동매매 페이지 ON 패널.
- 마지막 빌드 전: safety-auditor 검수(주문 권한·킬·멱등·UNKNOWN·보호 매도 불간섭) 필수.
- **안전 검수 1차(10-14 18:xx, 통합 트리 읽기 전용)**: 지금은 fail-closed(실거래 의도 생성 불가·승인 기록자 없음·기본 빌드 토스 클라이언트 없음). 켜면 위험한 것 — CRIT 4: ① 백업 손절이 메모리에만 → 재시작 뒤 중복·고아 조건주문(30일 살아 정민님 주식까지 팔 수 있음) ② 10분 창 안 재요청이 401 등을 '첫 결과'로 오인 → 살아 있을 수 있는 주문을 REJECTED 로 → 이중 매매 ③ 창 안 재요청이 킬·OFF·사전검사를 안 거침 ④ 같은 종목 매수 대기 중 보호 매도 409 거절이 조용히 영구 거절 — HIGH 3: 격리 계정이 선언뿐(SID 검사·토큰 교체 없음) · 10분 창을 결정 시점에 판정(송신 시점 아님) · 일 신규 위험 합계가 메모리 — MED 5·LOW 5. 전부 집행 서브에이전트가 수정 중(wk/6e-livex). 수정 뒤 같은 검수 재실행.
- 집행 쪽 완료(wk/6e-livex 14커밋 → 병합 5387ba495, 미빌드): 런타임 하나 + execd 둘(기본 + `stock-execd-live.exe`, 런타임 두 번째 링크 `--live-pipe`, 채널 EXECUTION_LIVE, runtime gen 26→27 — de 의 26 자리 표지), 사람 명령 문·human pipe·human.sqlite 는 하나(실거래 계좌도 받음), 상태 파일 `live_venue_status.json`, supervisor `[live_execd]`, 배포 a·f·정지·롤백 반영, TIF OPG/CLS. **설치 때 정민님 결정 필요**: 지금 모든 설치에 10-05 모의 예외(paper identity exemption)가 있어 `[[live]]` 를 넣으면 거부됨 → 그 줄을 지우고 `isolated_service_identity = true` 로 하면 **모의 execd 도 격리 계정으로 옮겨짐**. stockctl 이 실거래 execd 를 그 계정으로 띄움(run-as), live_execd_sid 필수. 토스 env 는 그 계정만 읽기, 토큰 캐시 ACL 공유, runtime·human.sqlite 읽기 권한, stock-human 이 human.sqlite 를 먼저 열어 gen 4 로. 남은 것: 공유 행위 정산의 실거래 계좌, 사유 코드 등록(84).
- 설치 때 정민님 몫: `[[live]]` 계좌 선언(시드·주문당 명목 상한·일 신규 위험 상한) · 실거래 execd 격리 Windows 계정(safety.rs 계약 유지) · ON.
- 토스 crate 완료(wk/6e-toss 3f6beaa3e·b81c095a9·a68aa3798·582e33961·9110d825b·760fe5257 → 병합 a404792c2): 토큰 공유 = `<repo>/data/state/toss_token/toss_token.<fp16>.json` + `.lock`(std File::try_lock), 401 expired/revoked/invalid → 재판독 → 잠금 아래서만 재발급. 설치·리허설 확인: ① 두 실제 프로세스(브로커 뷰·실거래 execd, 다른 Windows 계정)가 같은 폴더에서 잠금·rename 동작 ② 격리 계정에 그 폴더 읽기·쓰기·생성 권한 ③ 이 client id 로 토큰을 따로 발급하는 것이 없음(옛 파이썬 폴러·수동 broker-view --once 다른 --repo-root 금지) ④ token-revoked 회복 실측. 빌드: stock-broker-toss 3구성(기본·net·order-submit) · broker-view --all-targets · stock-host ± toss-live-order. 후속: 브로커 뷰 health 에 토큰 카운터 표시.

## 1. 편성
- 작업 세션 3개(정민님이 메모리 때문에 3개만 띄움): **de = b6 + c2**(주문·안전·보유관리), **84 = ec + 02**(데스크·발굴·수집), **8f = 5a + af**(기업 리포트·측정·데이터·레벨). 각 세션은 cargo 를 돌리지 않고 리드에게 머리 해시·시험 줄을 보낸다. 세션 안 coder 서브에이전트는 파일이 겹치지 않을 때만.
- 리드 = 통합(04:4x 부터 병합 작업 트리 = `C:\t\6e-int`, 브랜치 **wk/33-tonight-base** 가 통합 머리; `C:\t\33-int` 는 빌드 전용 트리로 detached — 회차 사이에만 `git checkout --detach <통합 머리>` 로 옮긴다. 회차 중 빌드 트리 파일을 바꾸지 않기 위함. 회차에서 재생성한 골든은 33-int 에서 detached 커밋으로 만든 뒤 6e-int 에서 merge), Windows 슬롯(1회성 예약 작업, `scratchpad\lead\start-slot.ps1 -Name wN`), 맥 레인(`~/orca/mac-slots/mac-run.sh`, 번들 = 맥에 있는 커밋..wk/33-tonight-base, target 은 회차마다 이름만 옮겨 재사용).
- 결정(정민님 10-14): §19 해석 4건 확정(01:3x 위임), 리포트 엔진 = Sonnet 5.5 · effort xhigh(01:5x). LLM 키 파일은 정민님이 만들었고 동작 확인(HTTP 200).

## 2. 통합 진행 (02:5x 기준 머리 5ffceaf70)
- 들어간 것: SB-63(Windows deploy 통과), human_command·semantic·sector_flow 기준값(키 단위로 *_blank_reason 추가만 확인), b6 n13 4건·SB-48 3(b)·c2 L2 진단, 02 system 구획 자기 시각·desk-collect 1부·tokenized 축, ec SB-52 22/n·measure 사유 계약·§16 측정 화면 1/2, 5a 리포트 R1 전체(+②③, Sonnet 엔진, #7 1단계), clippy 일괄 정리(24건), stock-data/stock-stream/stock-domain 린트 수정, Cargo.lock(stock-filings).
- 맥 n15(767c6d127) 플랫폼 무관 빨강 4: golden_level_engine_real(af, Windows 실 lake 필요), no_vague_blank(report/engine.rs "미상" → 8f), runner truth hold :2617(de), runner_setups an_x_broken :2705(de, 진단 블록 전달). Windows 전용(cutover·process_service·surface_command·broker-view)은 Windows 에서 통과.
- svelte-check 오류 1(CommandPalette.svelte:140, ec 5d57fccac) → 84.

## 3. 설치 때 할 일 (release-integration §10 에 더할 것)
- report-worker 를 띄우는 예약 작업/래퍼는 desk serve 와 같은 `--runtime-state <dir>` · `--shadow-config <file>` 를 넘긴다(없으면 chart 입력 = DESK_PATTERN_NOT_CONFIGURED).
- 첫 실제 API 호출 때 확인(8f): ① 스트림 유휴 180 s — 긴 thinking 중 ping 이 그보다 잦은지(중간 '응답 스트림 시간 초과'면 이 값이 원인, 그냥 재시도하지 말 것) ② 대체 모델이 응답한 첫 호출의 message_delta.usage 원문 1건(키 없음) 보관 — usage.iterations 의 model 필드로 시도별 과금 귀속 확인.
- 모의(KR 전용, 정민님 10-13): 연장 세션 주문은 KIS 모의가 받지 않음 → de 가 AccountGates.extended_orders(모의=거짓) 구현 중. US 모의 매도 TR 은 출처 충돌(VTTT1001U vs 샘플 VTTT1006U) — US 모의를 켤 때 첫 응답으로 확인.

- **US 8-K(D5) 운영 선행 조건(8f)**: SEC 수신 영수증이 지금 3일치뿐 → US 신규 진입·불타기가 A11 DATA_NOT_READY 로 막힘. ① 1회 백필 `poll_adverse_disclosures --market US --universe <US 유니버스> --us-since <설치일−91일>`(SEC 호출 ≈ 종목 수, 하루 20,000 한도 안) ② 일일 universe 실행에 `--us-since-days 91`.
- **af 매물대 생산자**: 래퍼 minute-kr-daily.cmd·minute-us.cmd 가 C:\stock\bin 에 배포·예약되는지(저장소에 작업 정의 없음).
- **mover_capture 예약**(8f 제안): KR 19:10 · US 08:10 KST, `scripts/ops/data_jobs/mover_capture.py`(최근 정산 3세션 --mode commit).
- **KR 업종지수 일봉 예약**: scripts/ops/bin/kr-sector-indexes.cmd 평일 18:30 뒤 + 1회 --history-sessions 300(이미 체크리스트 §10 에 있음 — 확인).

- **리드 몫(84 대조에서)**: 신용잔고(stock-stream --credit-daily) 예약 작업 없음 + 호출량 실측(키 실행) · STRUCTURE.SETUPS_M15 가 operator.example 에 없어 장중 셋업이 꺼짐(설치 설정) · KOSDAQ 지수 D1 레인 존재 확인(ingest_daily.py 605-625, 8f).
- **결정(06:1x)**: 260 warmup → 패키지 새 판(D1 60) de 가 A1 판과 합쳐서 · --tape-keys 2 = 84 · US 소켓 밖 M1 = 메움(MINUTE_LANE_MARKETS 에 US, REST, 보유·주문 우선) 84 · 아침 유니버스 staging 생산자 = 84 · 러너 setup floor = 데스크·lake 와 같게 84 · 촉매 행 핫셋 밖 판정 = 8f · S7-7 개정 거절 = 지지 개정 1회 → 닫기 · §14 경고 일손실 −3 %·낙폭 −10 % [U] 표시만(정민님 보고).

- **⚠ 오늘 저녁 18:30 KST 뒤 데이터 작업(리드 1회성 작업, 키 실행)**: 운영 lake KR D1 전 기간에 **KOSDAQ 지수 행이 0** → KOSDAQ 종목 국면·RS·사이징 축 전부 not ready. `python -m stockbot_io.jobs.ingest_benchmarks --market KR --board KOSDAQ --history-sessions 1000 --to <마감일> --lake-root data/lake/canonical --token-cache-dir data/state`(KIS 업종 1001, 시세 키). 그 뒤 af 데이터 단계(job-af-1014.ps1). 8f 가 한 스크립트로 묶음 = `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\f8213422-ed53-446d-92ab-13eca92c7b43\scratchpad\af-data\job-af-1014.ps1 -Wheel <휠 폴더> -Src <같은 커밋 체크아웃>`(리드 06:2x 전문 검토 승인). 15:40 뒤 Windows 회차로 통합 머리 휠 빌드 → `C:\t\6e-data` worktree(같은 커밋) → 18:35 시작 1회성 작업 등록(끝나면 해제). 결과 vol_target_kosdaq/kospi.json 은 그 폴더 → 8f 에 알림. 적재 뒤 8f 가 KOSDAQ vol target 측정.

- **패키지 판 전환(설치 step o, de 07:0x)**: D1 warmup 260→60·W1 20→12 새 판 = S04 1.6.2 · S04R 1.1.1 · S03S 1.2.1 · S07/S08/S10 1.1.1 · S06/S09 1.2.0(A1 과 같은 판). 열린 후보·lot 이 있으면 옛 판 NO_NEW 로 넘김(packages handover).
- **촉매 영수증(8f)**: 새 휠 전에는 catalyst_today 가 전부 DISCLOSURE_DAY_UNREAD — 휠·설치 뒤 dart_list_receipts.v1 이 써져야 채워짐.

- **84 설치 항목**: `git show wk/02-final:docs/research/handoff-20261014/02.md` §6 — 스크립트 6개 교체(그 작업이 돌지 않는 시각에)·universe-stage.ps1(아침 체인 8단계, 메모리 부족이면 7 로 건너뜀 — 리허설 정점 실측해 -NeedMB 기본 6,600 고치기)·tape_keys 기본 2·held lane·US M1 레인·bars_nxt·collector_standalone 교체.

## 2-9. 마지막 빌드 때 할 일 목록 (세션들이 넘긴 것)
- 골든 재생성: 84 개요·뉴스 골든(9f983ed5c 공시 kernel 칸) · 84 symbol_plan_none·사유 있는 symbol_plan 골든(e2e5b7c4e, 코드 머리 빠짐) · 84 surface_command commands 골든 전부(1953c54f6·b6b7ee8aa order_accounts 칸) + 데스크 vitest(orderTicket·live·commands) · 84·8f 1단 없는 심층(1867c91fc·24b515e63) instrument_overview·financials·symbol_quick kr/us(valuation null + VALUATION_STAGE1_MISSING) + 그 골든을 읽는 데스크 TS 시험 · 84 ③(e99086187·527f6b384) discover·candidate_row·candidates·screener·runtime_candidate·briefing 골든 + ui 픽스처 runtime_candidate_kr.json(옛 KR 스캔 구획·candidate_detail 삭제) · 84 데스크 chart 골든 5(overlay 규칙 판·period_returns) · atlas US(market_map_us·sector_tree·field_us_semis 등)·미장 분석 overview(G10) · 8f 밸류 fixture(rust/stock-analysis/tests/fixtures/valuation_input_cases.json 등 — SB6_NATIVE_VALUATION_FIXTURE_DIR 로 pipeline 시험 돌려 다시 뽑기) · 레벨 엔진 level_engine_real_golden(띠 서로소 수정 f5128e8a4).
- 생성물: `STOCK_REASONS_UPDATE=1 cargo test -p stock-reasons`(데스크 사전 ui/desk/src/lib/generated/reasons.v1.json·대응표 — 84 새 reasons 시험이 필요로 함) → 같은 시험으로 대조 → vitest(registry.setup.ts).
- 데이터: US 재무 재적재(G9 v3 영수증) + 같은 때 1단 재계산(G4 새 PER 을 lake 에) · KOSDAQ 지수 1,000세션 · af 데이터 단계(job-af-1014.ps1) · SEC 영수증 91일 백필.
- ~~84 표면: overview.rs PBR·BPS 빈칸 문구~~ — 완료(84 6f9f21860·1c57811cd·4ecd69c70: KIS 참고 행은 자기 원인만, pbr_source self = '재무 기준 산출', 자기 가림 없음).
- svelte-check --fail-on-warnings 경고 정리 한 바퀴 가능성(84).
- ~~rustfmt: composition/discovery.rs:1199~~ — de efccbe3ba 에서 정렬됨.
- 설치 때 예약 전환(84 desk_sections → Rust 완료, 커밋 3b5b93701·6776c845b·adafd52f7(stock-standalone.exe)·63997f0dd·31640db38+cce503406 — **마지막 둘은 함께** 병합, cce503406 만 들이면 지운 모듈을 import):
  ① 새 작업 `\STOCK\STOCK Data desk_collect` 매 1분 IgnoreNew: `C:\stock\bin\stock-surface.exe desk-collect --observe-dir <repo>\data\observe --state-dir <repo>\data\state --config-dir <repo>\config --producer-env-file <repo>/env/trade.env --env-file <repo>/env/trade.env --token-cache-dir <repo>/data/state --analysis-root <repo>\data\lake\analysis` — **84 kr_earnings 통합(66b9ac8c4·11e66a765) 뒤 `--runtime-state`·`--shadow-config` 는 삭제됨(넘기면 오류), desk_collect 는 runtime.sqlite 를 읽지 않음**; 이 인자는 저장소 desk-collect.cmd·deploy 스크립트에 이미 반영. **producer env = trade.env(리드 결정)**, 허용 이름 4개(NAVER 둘·FINNHUB·FRED — DART 빠짐). kr_earnings_calendar.v2(전 KR 종목 by_symbol + unavailable 원인)는 설치 → KIS 마스터 → 유니버스(RPT-FYE 결산월) 뒤에야 값이 참 — 그 전엔 COLLECT_FISCAL_MONTH_MISSING. `STOCK Sem calendar` 작업(저장소 밖 손 등록)은 LLM 작업 복귀 때 `--runtime-state C:\stock\state --shadow-config C:\stock\deploy\shadow_config.json` 를 넘겨야 KR 실적 행이 나옴. ② 파이썬 `\STOCK\STOCK Data desk_sections` 2분 → 15분. ③ deploy-20261006.ps1 b(정지)·i(등록)·rollback 에 desk_collect 추가(`$Exes` 에는 이미 stock-standalone). ④ 설치 뒤 standalone 작업 2개 재시작(새 .cmd 가 stock-standalone.exe 호출).
  - **⚠ 지금 운영 desk_sections 작업에 `--env-file` 없음**(리드 실측 11:4x: 실행 C:\stock\bin\stock-launch.exe, 마지막 11:44 rc=0) → 키가 필요한 파이썬 축은 지금 키 없이 돈다. → deploy-20261006.ps1:340 에 이미 반영(84 794d32dfc: `--env-file $Repo\env\trade.env` + runtime·shadow 쌍) — 설치로 해소.
  - 실측(설치·리허설): desk_sections 파이썬 정점 전/후 · Rust desk-collect RSS·시간 · standalone RSS · 미빌드 Rust 약 5,600 줄 첫 컴파일. 알려진 한계: public_figures Atom 은 녹화 피드 없어 미확인(kr_earnings ZIP 리더는 통합으로 삭제).
- 원장: RPT-N1(재무 전 계정·Q4·지배 순이익·지배 자본), RPT-N3–N8(리포트 생산자) — 8f.
- **리포트 생산자 RPT-N3–N8(8f 설계 e7ae22ccc)**: 설치 때 네트워크·키 실행 목록 = `docs/research/2026-10-14-report-gaps-design.md` 'RPT-N3–N8' 절 끝(KIS 의견·추정실적 실응답 1건으로 열 매핑 확정, inquire-price 외국인 소진율 필드 실응답 확인 등). 결정: N7 기존 일일 호출 재사용 · N5 요청 종목 + 러너 관심 집합 매일(KR/US 같게) · N6 증권신고서 투자위험요소 우선 · N8 kr-relations(C:	\krrel) 8f 가 이어받아 Rust 마무리.
- **US 재무(8f fb5aebcce)**: env 파일에 `SEC_USER_AGENT`(연락처 포함) 있는지 이름으로만 확인 → `stock-filings sec-facts --data-root <data> --env-file <env> --dry-run` → 실행(처음 ≈5.4k 요청, 10–15분, SEC 합계 초당 10 이하·403/429 정지) → `stock-analysis statements --market US --mode commit` → 1단 재계산. 매일 예약 = KST 오전(SEC 일별 form index 뒤). NVDA·MSFT 실응답 fixture 는 그때 1회성으로 받아 8f 에. 참고: live lake 에 sec_fetch_receipts 데이터셋 없음(새 휠 설치 전) — 'SEC 영수증 91일 백필'과 같은 설치 단계.
- **dart-statements 받기(8f 46a220b1b)**: 새 예약 작업 매일 19:30 `stock-filings dart-statements --max-calls 5000`(ir-notices·폴링 몫 남김, 과거분 ≈ 열흘), **첫 실행 전 `--dry-run` 으로 계획 호출 수 확인**. 240 s 타임아웃·재시도 2·020/800 이면 정지·DAILY_LIMIT 20,000.
- **IR 공시 생산자(8f RPT-G7-L2 afafb9cb7·d0b488698·5c76325b4)**: 새 예약 작업 매일 08:00·19:00 KST `stock-filings ir-notices --data-root <repo>\data --env-file <repo>\env\trade.env --days 7 --max-calls 200`(exit 0 완료·2 일부 원천 실패·3 lake 거부). 첫 실가동 확인 = unread(DEGRADED) 원인 분포. 설치 전 남은 것: EUC-KR 디코드(encoding_rs =0.8.35 승인) · 실물 document.xml fixture(리드 1회성 키 작업으로 4건 받기).
- **bars_rest_coverage(84 6f537b59c·c74393e7a)**: 0거래량 꼬리일 때만 행. 리허설 실측 한 줄 = live 레인 lake 쓰기량·coverage 파티션 크기(KR 하루).
- **새 외부 의존성(리드 승인, 전권 위임 범위)**: quick-xml 0.41.0(84 desk_collect RSS/Atom) · **encoding_rs =0.8.35**(8f DART EUC-KR, 의존 cfg-if 만) · **zip =6.0.0**(8f RPT-G7-L2 DART document.xml, default-features=false, features=["deflate-flate2-zlib-rs"]) — 새 패키지 zip·arbitrary·derive_arbitrary·crc32fast, 모두 로컬 cargo 캐시에서 오프라인 해석 확인(10-14, 컴파일 없음). 병합 때 `cargo metadata --offline` 로 lock 갱신, 그 밖의 새 패키지가 끼면 거부.
- **관심 집합 하나(84 04fb24d98)**: 설치 인자 — `STOCK Sem calendar`·`STOCK Data open_data us_av_est` 에 `--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json` 추가, 수동 run_weekly_review.py 도 같은 쌍(--observe-dir 삭제), `STOCK Ingest M1 KR/US` 에 `--hot-demand C:\stock\state\hot_demand.v1.json`(선택). desk_sections·company_analysis KR/US·Brief 9개는 이미 쌍을 넘김. pytest 34 실패 중 33 = venv-dev 휠(10-12) 원인 → 최종 휠로 재확인.
- **core_screen US → Rust(84 ddfbad7af)**: `core_screen.py --market US` 가 `--compute-bin`(기본 C:\stock\bin\stock-analysis.exe)을 부름 → 같은 릴리스로 exe 와 src 동시 배포. 종료 코드 입력 없음 2·쓰기 실패 3(옛 EXIT_SOURCE → EXIT_WRITE). 실측: 약 5,600 종목 속도·메모리, us_core_screen_parity 시험. pytest 7 실패 = venv-dev 휠(10-12)에 features_snapshot_commit 없음 → 최종 휠로 재확인.
- **사이드카 변환(de, 10-14)**: 설치 단계 = 러너 정지 → 세대 올림(21→26) → **`stockctl lots migrate-memory --runtime C:\stock\state\runtime.sqlite`**(한 트랜잭션, 왕복 불일치면 전체 거부, legacy 보관, lot 별 JSON 보고 보관) → 첫 부팅. 새 빌드 부팅은 옛 모양 사이드카를 거부(조용한 변환 없음). 리허설·재생 L 이 같은 명령. setup_priority = 새 빌드는 `strategies/capital/setup_priority.v2.json`(표에서 pm_axis 로 생성, 배포 설정 생성기·package-set·step o 기본값·l2_candidates 키 함께 v2).
- **설치 데이터 순서(합본, 10-14)**: KIS 마스터 갱신(두 시장) → 유니버스 작업 → sec-facts(무키 ≈10분) · dart-statements 첫 묶음(키, 1회성) → `stock-analysis statements --market KR|US` → 1단 재계산 → (KOSDAQ 지수·af 단계·SEC 영수증 91일 백필은 앞 목록대로). dart-statements 나머지(2019 까지 ≈38k 호출)는 일 한도 안 커서 예약 작업으로 며칠(8f RPT-N1 1e3a03985).
- **RPT-FYE(8f 7d1d32dce·935129bef·283bb5435, done)**: 설치 데이터 순서 = KIS 마스터 갱신(코스피·코스닥 **둘 다** 받아져야 채택 — 한쪽 실패면 다음 전부 성공 때까지 KR 결산월 빈칸 + 원인) → 유니버스 작업 → 1단 재계산(analysis_universe.v4). KR kis_value_master 참조 행은 첫 유니버스 실행에서 한 번 개정(결산월이 revision 다이제스트에 들어감). US 결산월 = SEC 연간 종료월 최빈값(lake 5,153/5,379).
- 실측: `/api/v1/instrument/report-data?section=valuation` 지연·RSS(8f G15 — 상주 캐시 없음, 무거우면 그때 결정).
- 설치 때: 공시 요지 정지 표지 — `scripts\ops\llm_jobs.ps1 -Mark -Since 2026-10-05T02:10:04Z -Why '개발 기간 정지(정민님 2026-10-05)' -RepoRoot <데스크 --repo-root>`(8f G11; 지금 설치본 데스크는 표지를 안 읽으므로 새 빌드 설치 때 실행). 개발 종료 때 `-Resume` 하나로 LLM 작업 14개와 표지 함께 복귀.

## 3-0. 07:0x Windows 업데이트 재시작
- 06:44 MoUsoCoreWorker(업데이트 예약 재시작) → 06:47·06:48 TrustedInstaller 재시작 2번. 사용 시간 = 10:00–03:00 이라 03–10시가 재시작 허용 구간. 업데이트 KB5127690·KB5127648·KB5127647(10-13). 새벽 TiWorker 1.3 GB 메모리 압박도 이것.
- 손실 없음(모든 worktree 미커밋 0). 러너 안 뜸(STOCK Rust runner Ready). 수집기·브로커 뷰·데스크·desk_sections 는 로그온 자동시작으로 복귀. 맥 무관.
- 세션 새 이름: 리드 = stockbot-v3-08, de = stockbot-v3-0d, 84 = stockbot-v3-c7, 8f = stockbot-v3-80(모두 대화 살아 있음). 정민님께 업데이트 일시 중지(1–2주) 권고 — 답 대기.

## 3-1. 주간 사용 한도 (04:3x)
- de 의 감사 서브에이전트 4개 중 2개가 **계정 주간 사용 한도(리셋 10-17 08:00)** 로 출력 없이 멈췄다. 리드·작업 세션도 언제든 멈출 수 있다 → 단위마다 바로 커밋.
- 04:3x 에 새 서브에이전트를 금지했다가 04:5x 정민님 지시("sonnet 이던 opus 던 역할 잡다한 거 분배해서 빨리")로 해제: 조사·감사·기계적 수정 = sonnet, 설계·안전·전략·핵심 구현 = opus. 429 면 다른 모델로 재위임. 세션당 동시 2–3개, 같은 파일 동시 수정·서브에이전트 cargo 금지.
- 멈추면: 통합 머리 = wk/33-tonight-base(04:3x 기준 329724895), 작업 브랜치 = wk/2a-ext7·wk/c2-n15(de), wk/02-final·wk/ec-sb52(84), wk/5a-report·wk/af-intraday(8f). 회차 로그 = 이 세션 scratchpad\lead\ (w6 = Windows 휠·pytest·clippy -D·Windows 전용, n20 = 맥 전체 시험).

## 3-2. de CODEMAP 재대조 결과 (wk/de-codemap 1b666707a, §8·§9·§12·§13·§17 만 — §7·§10·§11·§14 는 미재대조)
- 남은 구현(결정 불필요): A1 S06/S09 1.1.0 entry_hold 가 발화를 안 막음(새 판 1.2.0 + 컴파일러 검사) · A2 존 돌파 불타기가 돌파 바에 못 나감 · A3 강한 거부 익절이 게이트에 보류되면 재시도 없음 · A4 ④ 감시 표지가 why_not 에 덮임/DROPPED 누락 · A5 존 사건 테이프 링크·CONFLUENCE id·개정 사슬·이중 접두 · A6 재시험 판정이 다음 존 감시에 가려짐 · A7 트리거·스타터 따로 중재 · A8 호가 30 s 보류 재판정 · A9 Verdict.records 미전달 · A10 PB-MOM H = 그날 구조 저점 · A11 M1 레인 없는 종목 원인 표지 · A12 on_bar 통합 시험 · A13 --tape-keys 2 · A14 재보정 실행부(측정 뒤) · A15 문서 정정.
- 리드 결정: D1 거부는 터치 먼저(①정정, owner-decisions) · D2 존 기계 시작 = 다리 다 참 ∨ res1 돌파 · D3 보유 중 개정 = 새 E·새 다리 · D4 플레이북별 구조선 [U] · D6 모의 연장 이탈 → 개장 첫 정규 가격 재판정 · D8 BRK-PB 상한 (E+0.5 ATR)×1.03 [U] · D9 스타터 칸 띠 안 T2 [U] · D10 정정 = 코드 유지(등급 = 점수, §18-1 #24 가 §19 ④ 로 승인됨), 명세 문구만 고침.
- **정민님께 올림**: D5 US 8-K 항목 보유 청산(새 청산 규칙 — 지금은 catalyst_today 만 KR 과 같은 정의) · D7 KR NXT 연장 세션 이탈(NXT 분봉 수집이 필요해 범위 큼, 지금은 NXT_NOT_SUPPORTED 원인 표기).

## 4. 슬롯
- Windows: 09:00–11:30 crypto-9c 슬롯(국장 장중이라 정지선 1.5 GB 로 올림 — 수집기·데스크 보호). stockbot 은 장중 무거운 cargo 없음(맥 사용). 15:40 뒤 af 데이터 작업(job-af-1014.ps1, 8f 준비, 리드가 검토 후 등록).
- Windows: 02:2x~04:25 crypto-9c 에 빌려줌(그 세션이 C:/pt/hier_ab/cargo_slot 에 끝 시각). 그동안 맥만 사용. 이후 필요한 Windows 일: 전체 clippy -D(경고 일괄 정리 검증), af D 골든(실 lake), 5a report-bundle 실 lake 1회, Windows 전용 시험 재확인, 최종 게이트.
- 정리한 것: clippy 서브에이전트 worktree `C:\t\6e-clippy`·브랜치 삭제. de 가 b6/c2 worktree 9개·target 3개 정리(+22 GB).
