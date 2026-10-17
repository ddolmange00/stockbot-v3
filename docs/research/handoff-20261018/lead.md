# 리드 a2 노트 (2026-10-18~, 리드 세션 stockbot-v3-a2)

> 실행 계획 = `plan/FINAL-FORM.md`(단위표 상태 열이 진행 표시). 이 파일은 리드만 들고 있는 상태(배정·병합 기록·열린 질문·T2 coder 작업)를 적는다. 빌드·설치 할 일 원장은 그대로 `docs/research/handoff-20261014/6e-lead.md` §2-9·§3·§0-000.

## 1. 편성 (10-18 05:5x)
- T1 매매 의미 = **stockbot-v3-b0** (xhigh) · T3 데스크 + T4.4 수집기 = **stockbot-v3-f1** (high) · T5 정리·문서·골든 = **stockbot-v3-82** (medium).
- T2 안전·실행 · T4.1–T4.3 데이터·리포트 = 리드 coder 에이전트(Opus) — 리드가 직접 지시·병합.
- 보고 = SendMessage `stockbot-v3-a2`. 트랙 인계 = `docs/research/handoff-20261018/t1.md`·`t3.md`·`t5.md`(각 세션이 단위마다 갱신), T2·T4 는 아래 §3.

## 2. 출발 상태
- 통합 머리 `wk/33-tonight-base` 6a14831de(미빌드). 10-18 판독·정리·CCO 반영 = 6e-lead §0-000.
- 커밋: dba6933dd(§0-000 판독) · 56ea5384a(정리·CCO) · 3c86e42a5(정민님 10-18 결정) · 이 계획 커밋.

## 3. T2 · T4 리드 직속 작업 기록
- (배정 뒤 여기에 단위·worktree·커밋·병합 해시를 적는다)
- 10-18 06:0x **T2.1 I1-A** → 리드 coder(Opus) 배정, `C:\t\6e-i1a` wk/6e-i1a. 결정: 'link down' 별도 규칙 없음 — 링크 열림 + room None = room 0 보류(R:9561-9564), execd 부재 중 쌓인 프레임은 실거래 execd 사전검사가 받을 때 다시 거름(근거 file:line 은 커밋 메시지) → manage 시험 하나로 고정. 할 일 = LiveRoom struct 개명(E0428) · 러너+실거래 링크 리그 시험 · rooms() 회귀 · 22fbed432 시험 · 레지스트리 문구. STAGE-BOUNDARIES:199 문구는 리드가 본 트리에 반영.
- 10-18 06:1x **T2.2 venue** → 리드 coder(Opus) 배정, `C:\t\6e-livex` wk/6e-livex: ec25865d7 MED(행 없을 때도 원장 대조) · reasons.v1.json 3코드 · LOW 3 · 빠진 시험 9 · cutover 키 상수. + T2.3(모의 DISABLED + 보유)·T2.4(live-execd 초기화 뒤 OFF 보호 매도·ORPHAN) 설계안만(코드는 리드 검토 뒤). manage.rs·runner.rs·tick.rs 는 T2.1 이 편집 중 — 건드리지 않게 지시.
- 10-18 06:4x **T2.5 설계 입력(리드 제안)**: 익절 지정가도 보호 지정가처럼 '가까울 때만' 건다(익절선 − arm 거리 안 = 걸고, 멀어지면 거둠, 나머지 시간은 토스 백업 손절이 수량을 가짐) — 정민님 결정 8(익절 지정가 다시 걸기)과 10-15 5차 HIGH-2(상주 전량 TP = 백업 손절 0) 동시 충족. 토스 조건주문의 매도 가능 수량 점유는 ON 실측 [U]. 두 손절선(TP1 절반·구조) 순서·백업 손절이 따르는 선 = T1.7(b0)·T2.5. C1·C2 필드 제안 = DESK-1018 §4.1·§4.2.
- 10-18 06:4x T3 착수: DESK-1018 d4e1081a9 승인, worktree `C:\t\ff-t3` wk/ff-t3(e34e69bda). 승인 걸린 것(d3-force·US 옵션 등 §6.2)만 G1 뒤.
- 10-18 06:30 **G1 리드 결정(정민님 위임 06:25)**: FLOW-1018(2049dc569) §G 13행 권고 채택 — TP1/TP2 위치 함수(ATR 창) · TP1 닿음 = LotSplit(L_a ⌊q/2⌋ 손절 TP1 − 0.3·ATR, L_b 구조) · TP2 = L_a 만, 닿을 때만 거는 지정가(take_profit.rs 일반화 = T1 소유, T2.5 는 그 위) · 불타기 = L_b, 가드 6 · 사이징 T-I 150/T-II 125/T-III 100 bp × 등급 × 섹터 선도 1.0/추종 0.5(경합 집합 안에서만, 모르면 1.0) · 잡주 J1–J8(모르면 통과 + 원인) · 1/3 축소 범주 · M15 트레일 = 진짜 본절 뒤 · 과열 조임 ON(분할 뒤) · 흡수 반등 추가 허용(G2 safety 필수) · 피보 X = 구조 · 스토리 맥락 4 × 항목 9. 백업 손절 규칙(리드): 토스가 종목당 조건주문 여럿이면 lot 마다, 아니면 하나로 전체 수량을 가장 낮은 손절(L_b)에 — 재난 손절 = 손실 한도. wait_better.rs 삭제 승인. LotSplit = T1 구현·G2 safety 필수, 브로커 합산·백업 = T2. DESK-1018 §6 = 리드 확정(초안 값, d3-force 승인, 유료 원천 안 함, 무료라도 약관 확인).
- 세션 배정 메시지 10-18 06:0x: b0 = T1.0 설계 · f1 = T3.0 설계(+T4.4 원천 사실 확인) · 82 = T5.1 판정표·T5.2 판단 문서 3개·T5.5 확인·T5.4 원장 초안.

## 4. 병합 기록 (wk/33-tonight-base)
- (머리 이동마다 한 줄: 해시 · 무엇 · lake KNOWN/NO_ROW_RULES 수)
- 10-18 06:1x **a99062857** · wk/84-desk 병합(9d7188afb company_news.v1 KR 분할, 6494d1ed4 네이버 KR 뉴스 수집기·작업) · lake 68/54(count_lake2 선언 = 실제).
- 10-18 06:3x 05b8a7cd5 · e34e69bda — scripts/ops/closing_auction_gaps.py(T4.9) · assemble_valuation_fixtures.py(T4.8) 리드 직접.
- 10-18 07:2x **35296920d** · wk/6e-i1a 병합(43948351b 기준 병합 + 96faff323 I1-A: 실거래 프레임 예산, LiveRoom struct → LiveFrameRoom, g4l 프레임 수 = 묶이거나 기다리면 0 · 취소 먼저면 취소+1 · 그 밖 1, 시험 = runner 리그 2·manage 1(22fbed432)·문서화 1) · lake 68/54. 빌드 확인 시험 줄 = 82 골든 목록. 'link down' = 별도 규칙 없음(전달 시각 preflight 재판정 — driver.rs:3109-3154·chain.rs:1037-1112, 대기 실거래 의도에 나이 컷 없음).

## 5. 열린 질문 · 정민님께 올릴 것
- G1: T1.0·T3.0 설계 요약(특히 TP1 거리 상한·TP1 뒤 손절·사이징 등급 값·잡주 규칙 목록).
- 설치 때: STATUS '결정 대기'.
- **정민님께 올릴 것(데이터 약관, 10-18 f1 판독 a77a8564c)**: 이미 설치된 `open_data us_cboe`(Cboe VIX 계열·P/C 아카이브)가 Cboe 약관('전자 검색 시스템에 저장 금지 — 사전 서면 동의')에 걸림 → 리드 결정 = 대체 원천(KIS 해외지수 등) 생기면 설치 때 끄고 대체. **이미 쌓인 Cboe 출처 데이터 삭제 여부 = 정민님 결정**(그 전엔 새 코드가 안 읽음). FRED 도 약관(p) 저장 금지라 새 수집 철회(연준 H.10·EIA 로 대체).
- 10-18 07:4x **T4.2 점수 이식** → 리드 coder(Opus), `C:\t\ff-t4s` wk/ff-t4s(e34e69bda). 5a-brief 의 P2 미추적 파일(score_formulas.rs·score_formulas/·scores_parity.rs·fixtures/scores)을 복사(내용 동일 확인) — 이 coder 가 커밋하면 5a-brief 쪽 미추적 사본은 지움. 5a-brief 에 남는 미커밋 = 8f 의 sec_filings.v1 스키마(T4.3).
- 10-18 07:4x 맥 = 리드 관리: f1 요청으로 wk/ff-t3 f31d8e198 check·test 실행 중(`~/orca/mac-slots/run-t3a.sh`, wt-n27·target-n27 재사용 — mac-run.sh 의 pgrep "cargo|rustc" 가 ollama-mcp PATH 의 .cargo 에 걸려 MAC_BUSY 오탐이라 정확한 프로세스 이름 검사판). reasons.v1.json 재생성은 G4 한 번.
- 10-18 08:0x **d732dc039** · 맥 check(wk/ff-t3 f31d8e198)가 찾은 통합 결함 2 수정: stock-analysis consensus.rs·sec_facts.rs·statements/mod.rs 의 arrow `Array` 트레이트 import 누락(E0599 ×6 — stock-analysis 를 쓰는 모든 crate 가 컴파일 안 되던 상태) · golden_manifest 가 analysis_universe.v4·instrument_reference.v3(RPT-FYE 7d1d32dce)를 모름. 이어서 통합 전체 `cargo check --workspace --all-targets --keep-going` 맥 실행(run-int1.sh, wt-n27·target-n27).
- 10-18 08:3x **6b6d553f9** · 맥 전체 check 1회차 오류 12 수정(stock-judge Machine::State 'static — 판단 층 crate 가 안 되던 것 · KR statements 시험 TreasuryRead import·one 가림 · stock-filings recursion_limit 256 · report_layout cell 수명). 2회차 = 오류 36·경고 19(stock-filings reqwest query 등 13, stock-host 다수) → **T0.1 전담 compile-fix coder**(Opus, `C:\t\ff-fix` wk/ff-fix, 맥 전용) — 커밋마다 리드가 통합에 병합. 맥 = 그 coder 전용(다른 트랙 요청은 리드 경유). stock-py(pyo3)는 맥 Python 환경 없음 → Windows 최종 빌드에서.
- 10-18 08:4x **c94ed3996** · wk/ff-t1 병합(T1.2 1단계 7dd7e658b: 새 셋업 쌍 5 C7·C8·D4·E5_EARLY_UPTREND_BOS(상승초입 — A11 에서 이름 바꿈, 반전 계열)·F4, 발견 규칙 15, 플레이북 판 playbook.2026-10-18.1 — 패키지 지문 이동, 태그 77) · lake 68/54. compile-fix coder 의 다음 회차가 이것도 같이 컴파일. b0 의 맥 시험 요청은 그 뒤.
- 10-18 09:0x **9fbe68f6c** · wk/ff-t3 병합(T4.4 공공 매크로 — UST 곡선·연준 H.10·EIA / investor_intraday.v1 / trade_prints_large.v1 / theme_etfs.v1 선언표 17테마 / T1.2 데스크 용어집·FIB 선) · lake **70/56**. 맥 대기열(compile-fix 뒤): b0 T1.2 시험 묶음 · f1 ui/desk vitest·svelte-check.
- 10-18 09:3x **a65900f5f**(ff-t1 fa20f4134 사유 20 등록) → **678757b41**(ff-t3: BotSection 한 곳·atlas turnover·공급/고객 3원천·large_prints 시험) → **2e0d1f60c**(ff-t1 T1.6 지지 확인 본절 0833865b5·43883629e) · lake 70/56. 맥 대기열: compile-fix → b0 T1.2+T1.6 시험 묶음 → f1 묶음(+ui/desk vitest·svelte-check). compile-fix 에 counterfactual.rs arm_playbook_stop 손대지 말라 지시(T1.6 이 다시 씀).
- 10-18 10:0x **306b91366** · wk/ff-fix 병합(T0.1 compile-fix 맥 6회: 통합 전체 check·clippy·test --no-run 맥 통과(counterfactual 은 T1.6 이 그 단언 없앰) · fe501724b human.rs STOP_RAISE·TP_LINE 이 catch-all 팔 아래라 늘 거부되던 것 고침(행위 변경) · 8a5c6d4db Judge::new 의 안 쓰던 gates 인자 삭제 · 7dd092614 죽은 코드 · 사유 레지스트리 LARGE_PRINT_ROW·INVESTOR_INTRADAY_ROW = name_exempt) → **c62f0d634** wk/ff-t3 dd04bae2b(테마 바구니 아틀라스 읽기 모델·트리맵·관계 포커스 d3-force 3.0.0·T1.6 용어집) → **b5b182425** wk/ff-t1 07a362d68(setup_priority 80 키 → playbook-pm.2026-10-18.1; 새 쌍 행은 S12–S14 커밋에서) → **1ab8e1dfd** 리드: themes.rs Resolver import·from_str::<Table>·no_producer 삭제 · lake 70/56.
- 10-18 10:0x 맥 정리: target-n27 40 GB 중 fix6 이전 작업공간 산출물·시험 바이너리 22.3 GB 삭제(외부 crate rlib 유지) → 여유 31 GiB. int3(b5b182425) 결과: stock-host lib 컴파일 실패(위 themes.rs) · T1 실패 8(golden_setup_packages 2·tables_gate 2(g13a·g13ea UNJUDGED)·zone 2·golden_policy_resolve 2) → b0 · 통과 = stock-strategy --lib playbook · stock-data screen::setups·golden_scan_setups · golden_candidate_tags · golden_invalidation_model. 로그 `C:\t\mac-slots\int3.log`. int4(1ab8e1dfd, --no-fail-fast — cargo test 는 첫 실패 바이너리에서 멈춤) 진행.
- 10-18 10:3x int4(1ab8e1dfd) 결과: 통합 전체 check **0 오류**. stock-host 시험 전부 한 원인 실패 → **4743d690b** catalogue `sell_working` under_not 근거(zone_resist r3 `NOT sell_working` 이 property 10 위반 → 모든 패키지 적재 거부). stock-reasons 텍스트 인자 순서 가나다순 → **3493151da** build.rs args 선언 순서(toml preserve_order 는 build-dep 만; reasons.v1.json·mapping CSV 낡음 = G4 재생성). 통과: human_control·runner_seam fe501724b 시험 4 · stock-host --lib surface_http::atlas 26 · tables_pm 2 · golden_setup_rules 11·candidate_tags 8·invalidation_model 20 · golden_manifest 13 · stock-stream 76+3 · stock-filings lib 72. 데스크: pnpm install 통과, vitest 파일 20 적재 실패(protocol.ts SectorFlowEnvelope·parseSectorFlow 중복 — briefing.ts·nport.ts) + 실패 4 · svelte-check 오류 12·경고 4 → f1. 로그 `C:\t\mac-slots\int4.log`.
- 10-18 10:4x **40779188f** · wk/ff-t4s 병합(T4.2 점수 공식 Rust) · lake 70/56. 5a-brief 미추적 사본 95개 삭제(92 동일·1 d04c65781 동일·1 줄바꿈만·score_formulas.rs = 옛 P2 판, 1.97 MiB; 남은 미커밋 = 8f sec_filings.v1 T4.3). T4.2b coder(Opus, 같은 worktree) 배정. int5(40779188f: stock-host 전체 재시험·stock-judge 전체·stock-analysis scores 시험·clippy) 진행.
