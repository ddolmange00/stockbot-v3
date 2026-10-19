# G4 빌드·설치 런북 — 통합 머리 f5a4f8b02 기준 (2026-10-19 01:xx 작성)

> 이 파일 하나로 G4 를 끝까지 돈다. `docs/research/handoff-20261014/build-checklist.md`(10-15, 6e-lead 10-15 판에서 기계 추출)를 대체한다 — 그 파일의 항목은 아래에 '그대로 / 바뀜 / 끝남 / 낡음'으로 다시 판정했다.
> 기준 = `C:\t\6e-int` `wk/33-tonight-base` **f5a4f8b02**(10-19 01:xx, 미빌드). 이 머리 뒤에 G3(8차 A-1·A-2)·G2-T3·G2-T4 수정과 T1.10 문서·데스크 병합이 더 들어올 수 있다(lead.md:85). 그래서 커밋 이름 둘을 쓴다: **`<B>` = 빌드 머리**(PIN + G3 수정 + fmt·의존성 커밋 — §2 에서 빌드하는 것) · **`<R>` = 릴리스 커밋**(`<B>` + §4 골든 커밋 + 본 트리 문서 병합 — §8-0 에서 본 트리로 가져가 DPS 가 설치하는 것). PIN 에서 센 숫자(1-2·1-4)는 `<B>` 와 `<R>` 에서 다시 센다.
> 이 런북은 읽기 전용 조사로 썼다(cargo·빌드·data 쓰기·프로세스·예약 작업 손대기 0). '확인함(PIN)' = `git show f5a4f8b02:<path>` 로 이번에 직접 읽은 사실, 그 밖은 원장 인용이다.

## 표기

- **[정민님]** 정민님 손 또는 승인이 필요한 단계 · **[키]** 키가 필요한 단계 = 리드 1회성 예약 작업(Windows PowerShell 5.1 · `Process.Start` + `cmd /c … > log 2>&1` · WorkingDirectory 지정 · 키 값 안 읽음 · 끝나면 해제) · **[data/]** `data/`(또는 `C:\stock\state`)에 쓰는 단계 — 먼저 dry-run, dry-run 이 없는 도구는 그렇다고 적음 · **[관리자]** 관리자 PowerShell · **[리드]** 리드 위임 범위(정민님 포괄 위임) 안의 판단.
- 출처 약어: **FF** = `plan/FINAL-FORM.md` · **BC** = `handoff-20261014/build-checklist.md` · **6E:n** = `handoff-20261014/6e-lead.md` n번째 줄(본 트리 71b56582c) · **LD:n** = `handoff-20261018/lead.md` · **GL** = `handoff-20261018/t5-golden-list.md` · **T1:n** = `handoff-20261018/t1.md`(@f5a4f8b02) · **T3:n** = `handoff-20261018/t3.md`(본 트리 ca720dafb) · **FL** = `plan/impl/FLOW-1018.md`(@f5a4f8b02) · **ST** = `aibrain/state/STATUS.md` · **SSR** = `docs/research/2026-10-14-system-status-report.md` · **DPS** = `scripts/ops/deploy/deploy-20261006.ps1`(@f5a4f8b02) · **PKS** = `scripts/ops/deploy/package-set.ps1`(@f5a4f8b02).
- 트리: 통합 = `C:\t\6e-int` · 빌드 = `C:\t\33-int`(detached, 지금 9284119cb, 자기 `rust\target` 있음 — 6e-int 의 node_modules 정션 대상이라 지우지 말 것, FF:17) · 본 트리 = `C:\Users\ddolm\orca\stockbot-v3`(s2a-stockbot). 무거운 cargo 는 한 번에 하나, 시작·끝 공지.

---

## 0. 먼저 풀어야 하는 차단 6 (이 순서대로 결정 → 그다음 §1)

**0-1 → 해결(정민님 10-19 05:2x, owner-decisions c0a7b109e): 옛 Shadow 상태를 지우고 새로 시작 = `deploy-20261006.ps1 -FreshState`(T2 afb66d379, 통합 617be9c2e). 백업 없음 · 옛 상태로 되돌리기 없음.** runtime.sqlite·execution.sqlite(+ -wal/-shm, state·paper-execd)·regular_sessions\·runner_observations\·hot_demand.v1.json·paper_*_status.json 을 **삭제**(영수증 `C:\stock\tmp\deploy-<Stamp>\fresh_state_receipt.json` — 이름·크기·세대·시각만) → 열린 lot 4·후보가 사라지므로 step o 관문이 막지 않음, 첫 부팅이 runtime 28·execution 9 를 만듦. 남는 것: legacy_attestation · approvals\ · kis-paper\ · human.sqlite · health\·ops\ · live_view · 설정·잠금(human.sqlite 등은 step d 의 기존 백업 그대로). **거부 조건(그대로 둠)**: 킬·종목 킬·일시정지가 걸려 있음(지우면 승인 없는 킬 해제가 됨) · 모의 보유·걸린 주문(paper-holding.ps1 — 모의 포지션은 증권사 쪽이라 지워지지 않음) · state\live-execd 있음 · 이 스탬프의 step h 가 이미 러너를 띄움. 모의 KR-PAPER-1 행 0·KIS 보유 0 확인(10-19 조사). `-Rollback` = 영수증이 있으면 아무것도 건드리기 전에 거부('상태 복원 불가 — 새로 설치로'). 첫 부팅 기동 순서(execd --shared-state 가 runtime.sqlite 생성 전에 떠도 되는지)는 설치 o 단계에서 바로 봄. 아래 원래 0-1 내용은 기록용.

**(기록) 0-1 열린 Shadow lot 4 ↔ 패키지 판 교체 관문 — 설치 차단 가능성 높음 [정민님]**
- 사실(확인함 PIN): `package-set.ps1` 은 설치 집합의 전략이 **배포된 옛 판에 열린 lot 을 가진 채 새 판으로 바뀌면 쓰기 전에 멈춘다**("a lot stays on the version it entered under, so the drain comes first", PKS:534-539 · 문서 PKS:503-512). `stockctl packages` 도 같은 관문(`OpenOwners`, `rust/stock-host/src/packages.rs` 모듈 문서 25-43). '옛 판 NO_NEW + 새 판 ACTIVE 를 한 집합에' 는 **짓지 않았고 정민님 결정 거리**로 적혀 있다(packages.rs:76-80).
- 열린 lot 4 의 핀(SSR §2-5, 10-14 읽기 전용 실측, 그 뒤 Shadow 정지라 그대로일 것): 005830 **S06** · 011780 **S09** · 048410 **S04R** · 090430 **S03S** — 설치본 판 = S06/S09/S04R/S03S **1.0.0**(SSR:78). 이번 집합은 넷 다 새 판(S06 1.3.0 · S09 1.3.0 · S04R 1.2.0 · S03S 1.3.0)으로 바꾼다 → step o 가 멈춘다. 원장의 '열린 lot 4(V1 공장)는 영향 없음'(6E:222, FL:76)은 **지문 이야기**이고 이 관문과는 다르다.
- 열린 후보: 10-13 기준 SCENARIO_READY 1,266 · OBSERVING 100(SSR §2-5). 후보는 `supersede` 로 닫히지만 **진입이 트리거를 지났거나 걸린 주문이 있으면 거부**(PKS:507, packages.rs:62-73).
- 확인(§7 리허설 사본에서, 읽기 전용): `<빌드 target>\release\stockctl.exe packages handover <이주된 사본 state> S06_SWING_TREND_FOLLOW@1.3.0` → `open_lots 1` 이면 사실 확정. S03S·S04R·S09 도 같은 줄. (설치 전 `C:\stock\bin\stockctl.exe` 는 옛 빌드 — 새 빌드 stockctl 은 이 빌드 세대 파일만 읽으므로(SchemaGeneration) 사본을 먼저 이주.)
- 고를 것(정민님): (가) 설치 전 그 4 lot 을 사람 명령으로 닫는다(러너 기동 = 승인) · (나) S03S·S04R·S06·S09 는 1.0.0 에 두고 NO_NEW 로 비울 때까지 새 판 보류(그 넷은 V6·유형 표가 늦어짐) · (다) 'NO_NEW 옆 ACTIVE' 계약을 새로 짓는다(코드 변경 = G4 전 단위 + 감사). 리드 권고 없음 — 판단 자료만.

**0-2 설치 원본 트리 = 본 트리 → 릴리스 커밋을 본 트리로 가져와야 함 [정민님: 병합·커밋]**
- 사실(확인함): `C:\stock\bin\data-job.cmd` 는 `REPO=C:\Users\ddolm\orca\stockbot-v3`(본 트리)의 Python 을 돌린다. `py-module.cmd`·`desk-collect.cmd`·`owner-requests.cmd`(PIN 판)도 같은 REPO. `deploy-20261006.ps1 -Repo` 기본 = 본 트리, `-Commit` 없으면 **본 트리 HEAD, rust/·ui/desk/ 깨끗해야 함**(DPS:187-189). `C:\stock\tools\k1-purge\daily.ps1` 의 `$data` 도 본 트리 data.
- 지금 본 트리 HEAD 71b56582c 에는 **f5a4f8b02 가 없다**(본 트리에 없는 통합 커밋 2,634 · 통합에 없는 본 트리 커밋 544 — 문서·리드 노트). 예: 본 트리에 `scripts/ops/k1_purge_files.py` 없음.
- 할 일(**§8-0, 골든 커밋 뒤 — 그 전에 하면 본 트리가 골든 전 머리에 남아 DPS 가 엉뚱한 릴리스를 짓거나 거부**): 통합에서 `git merge s2a-stockbot`(문서만, 충돌 예상 작음) → 그 머리 = `<R>` → 본 트리 s2a-stockbot 을 `<R>` 로 빨리감기. 그 전 단계(§5-A·§6)는 빌드 트리 + 절대 경로로 돈다. 본 트리 미추적 data/·env/ 는 그대로. 병합·커밋은 정민님 승인(AGENTS §2). 설치 래퍼가 시작 순간 HEAD 를 릴리스로 잡으므로 **설치 중 커밋 금지**(메모 install-head-freeze).

**0-3 `stock-filings.exe` 가 설치 목록에 없음 [리드]**
- 사실(확인함 PIN): DPS `$Exes`(stockctl·stock-runtime·stock-execd·stock-surface·stock-human·stock-stream·stock-broker-view·stock-analysis·stock-migrate·release_bundle·stock-launch·us-universe·stock-research·stock-standalone, + `[[paper]]` 면 kis-paper-probe, + `[[live]]` 면 stock-execd-live)와 `$CargoPackages`(stock-host·stock-stream·stock-broker-view·stock-analysis·stock-migrate)에 **stock-filings 없음**(DPS:341-344). 그런데 Python 작업 6개가 `C:\stock\bin\stock-filings.exe` 를 기본으로 부른다(open_data.py:157 · ownership.py:52 · statements.py:35 · finnhub.py:43 · business_reports.py:40 · company_analysis.py:118). `C:\stock\bin` 에 지금 없음(확인함). 6E:161 ①·6E:62 도 '설치 필수'.
- 고를 것: (가) G4 전에 DPS `$Exes`·`$CargoPackages` 에 stock-filings 추가(주인 = 리드 — 설치·보관·해시·롤백까지 같이 다뤄짐) · (나) §8-4 에서 손 복사(보관·롤백 밖 — 롤백 때 남음). 조용히 고르지 말 것. 권고 = (가).

**0-4 낡은 스크립트 기본값 4 — 그대로 돌리면 틀린 결과 [리드]**
- DPS `-PackageSet` 기본 = 10-14 집합(S04 1.6.2 …, DPS:280-283) → **반드시 명시**: `S03S_SWING_PULLBACK_BUY@1.3.0,S04_SWING_BREAKOUT@1.7.0,S04_SWING_RETEST@1.2.0,S06_SWING_TREND_FOLLOW@1.3.0,S07_EVENT_GAP_FILL@1.2.0,S08_EVENT_CONTINUATION@1.2.0,S09_VALUE_PULLBACK_BUY@1.3.0,S10_WYCKOFF_SPRING@1.2.0,S11_INTRADAY_MOMENTUM@1.1.0,S12_STRUCTURE_PULLBACK@1.0.0,S13_EARLY_UPTREND@1.0.0,S14_ADVERSE_ABSORB@1.0.0,HUMAN_MANUAL@1.0.0`(6E:222, T1:61 — 디렉터리 존재 확인함 PIN). `-PackageSet` 은 쉼표 목록을 스스로 나눈다(DPS:452). `-RetireStrategies` = ACC_HIDDEN_GEM(기본 그대로).
- DPS `-WheelVenvs` 기본 = venv-desk · venv-dev · **`<Repo>\.venv`**(DPS:339) → 휠을 저장소 `.venv` 에 설치·import(그 인터프리터 실행). AGENTS §5 는 저장소 인터프리터 실행 금지(러너 컷오버 가드가 구 데몬으로 셈). `.venv` 는 지금 있음(확인함). → `-WheelVenvs 'C:\stock\venv-desk','C:\stock\venv-dev'` 명시. 이 인자는 쉼표 분할이 없으니 `-File` 이 아니라 `-Command "& '<ps1>' -WheelVenvs 'C:\stock\venv-desk','C:\stock\venv-dev' …"` 로.
- DPS `-Stamp` 기본 '20261006' → 백업 `pre-deploy-<Stamp>`·상태 `C:\stock\tmp\deploy-<Stamp>\deploy-state.json` 이 이어받기 열쇠. G4 는 **새 값**(예 `20261019a`)을 정해 모든 단계에 같은 값.
- `scripts/ops/shadow_first_hour.ps1` 기본 = `-ExpectActive` 10-13 집합 · `-ExpectRuntimeGen 22` · `-ExpectExecGen 8` · `-Stamp 20261012b` → 그대로면 행 3 이 거짓 불합격. §11 의 인자로.

**0-5 순서 충돌: T4.9(KR 분봉 종가 단일가) 는 재생 비교 앞 [리드]**
- FF §5 는 '골든 → 재생 비교 → 데이터 적재' 순인데, 6E:132 는 T4.9 a–e 를 **재생 비교 P·L·Shadow 재가동 전에 끝내라**(두 빌드가 같은 lake M1 을 읽음) 하고 d 는 새 휠 + 21:30 뒤 키 작업이다. 그래서 이 런북은 §5-A(T4.9) 를 §6(재생 비교) 앞에 둔다. 나머지 데이터 적재(§5-B)는 설치 뒤(새 exe·휠이 `C:\stock` 에 있어야 도는 것들).

**0-6 PIN 이 움직일 수 있음 [리드]**
- G3 8차 A-1·A-2, G2-T3 code-reviewer, G2-T4 quant-reviewer 가 PIN f5a4f8b02 에서 진행 중(LD:85). 수정 병합 뒤 `<B>` 에서 §1-2(lake 수)·§1-4(의존성)·사유 코드 수를 다시 센다. "남은 병합은 실행 경로를 안 건드림 — G4 전에 PIN..머리 diff 로 확인"(LD:85): `git -C C:\t\6e-int diff --stat f5a4f8b02 <B> -- rust/ strategies/ scripts/ops/` 를 읽고 실행 경로 변경이 있으면 그 단위의 시험 줄을 §3 에 더한다.

**0-7 리드 커밋이 필요한 항목은 전부 `<B>` 확정 전에 [리드]**
- 이 런북이 저장소 수정을 요구하는 것: §0-3 (가) DPS `$Exes`·`$CargoPackages` 에 stock-filings · §8-4 kr-morning-chain.cmd 의 `4b options_chain` 줄(저장소 판으로 하기로 하면) · §1-5 yfinance(pyproject·uv.lock) · §1-6 `cargo fmt --all` · §0-6 G3 수정. 전부 `<B>` 앞에 커밋 — `<B>`..`<R>` 사이는 골든·문서만, §8-0 뒤로는 설치 끝까지 커밋 금지.

---

## 1. 정적 점검 + `cargo fmt --all` (빌드 전)

1-1. **mr 정적 점검(rev 바꿔 재실행)** — FF §5-5, 6E:49
   - 사실(확인함): 스크립트들이 HEAD 를 하드코딩한다 — `ca94b15ee`(callfilter2·calls·cargo_check·defdiff·docs·dups·literals·matches·removedfn·scan·traits·traitsig·usecheck), BASE `96f3731d4` 는 그대로. 인자를 받는 건 `reasons_check.py` 하나. 출력은 스크립트 폴더의 `<이름>.txt`.
   - 명령(bash, 사본 폴더에서 — 원본 out10 기록 보존):
     ```
     cp -r /c/Users/ddolm/.claude/jobs/3b6636ec/tmp/mr /c/Users/ddolm/.claude/jobs/3b6636ec/tmp/mr-g4
     cd /c/Users/ddolm/.claude/jobs/3b6636ec/tmp/mr-g4 && sed -i 's/ca94b15ee/<B>/g' *.py
     for s in defdiff literals matches usecheck traits traitsig dups cargo_check docs removedfn calls callfilter2; do
       echo "### $s"; C:/stock/venv-dev/Scripts/python.exe -X utf8 $s.py > out11_$s.txt 2>&1; echo rc=$?; done > run11.log
     C:/stock/venv-dev/Scripts/python.exe -X utf8 reasons_check.py <B> > out11_reasons.txt
     ```
     순서 = run10.log 와 같음(callfilter2 는 앞 단계 산출물을 읽음). 합격 = 새 확실 오류 0(9개는 ec8a6a9f7 에서 고침, 6E:49). 원본 = `C:\tmp\researcher-mergereview`(지우지 말 것, 6E:32).
1-2. **lake 데이터셋 배열 길이** — 6E:23·36, LD:4·67
   - `C:\stock\venv-dev\Scripts\python.exe -X utf8 C:\Users\ddolm\.claude\jobs\3b6636ec\tmp\count_lake2.py <B>`(§8-0 에서 `<R>` 로 한 번 더)
   - **PIN 값 = KNOWN 76/76 · NO_ROW_RULES 60/60**(확인함). 74/60(cdc986e10) 뒤 `session_deltas.v1`·`options_chain.v1` 이 KNOWN 에만 더해짐. BC 의 59/46 · 6E 의 72/58·74/60 은 낡음. NO_ROW_RULES 에 두 데이터셋이 없는 것이 맞는지는 `cargo test -p stock-lake --test golden_manifest`(every_known_dataset_declares_its_row_rules)가 §3 에서 판정.
1-3. **판단 표·레지스트리 문장 거울** — GL §7 P1·P4
   - 통합 트리 루트에서 `C:\stock\venv-dev\Scripts\python.exe -X utf8 scripts\ops\judge_props.py .` → 0 findings · `… scripts\ops\registry_text_check.py .` → 0 findings(둘 다 PIN 에 있음, 확인함).
1-4. **외부 의존성(오프라인)** — BC §1-3, 6E:210
   - `git -C C:\t\6e-int diff 96f3731d4 <B> -- rust/Cargo.lock | grep '^+name = '`
   - **PIN 값(확인함)**: 새 외부 패키지 = quick-xml 0.41.0 · encoding_rs 0.8.35 · zip 6.0.0 · arbitrary 1.5.0 · derive_arbitrary 1.5.0 · crc32fast 1.5.2 — 승인 목록과 정확히 같음, 그 밖 0. 새 워크스페이스 crate 4(stock-broker-toss·stock-features·stock-judge·stock-reasons). 태그 대비 Cargo.lock +136줄. 데스크 = `d3-force` 3.0.0 정확 핀(package.json:15, pnpm-lock, 승인 LD:45). `<B>` 에서 다른 이름이 끼면 멈춤.
1-5. **Python 의존성 정리** [정민님 — 의존성 변경, '설치 승인 범위' 6E:153·163]
   - yfinance: PIN 에 import 0(확인함) · `pyproject.toml:29` `"yfinance>=0.2"`·`:143` mypy 무시 줄 · `uv.lock`(:1112·1161·1300) 남음 → 통합에서 두 줄 삭제 + `uv lock` 재생성(리드 커밋) → 확인 `git grep -n yfinance -- '*.py' pyproject.toml uv.lock` 이 docs/research 의 연구 스크립트 외 0. venv 제거는 §8-7.
   - pyarrow: `pyproject.toml:65` 에 `pyarrow>=25.0` 이미 있음(확인함) → 남은 것 = venv-desk 에 `pyarrow==25.0.1`(§8-7).
1-6. **`cargo fmt --all`(리드 한 커밋, 마지막 병합 직후)** — FF §5-5, 6E:182, GL §7 P3
   - 통합 트리에서 `cargo fmt --all` → `cargo fmt --all -- --check` 0 → 커밋. 알려진 흐트러짐(GL P3·FF T0.1): runner_setups.rs 776·2740·3164 · company_us/*.rs · tests/company_us_golden.rs · company_us/identity.rs · toss_venue.rs:3822 · toss_venue/api.rs 479·1210 · toss_venue/tests.rs:108 · local.rs:1265 · stock-py analysis_io.rs:337. BC §1-1 의 10-14 목록(local.rs:1171 등)은 이 한 번이 덮음.
   - 다른 세션이 같은 파일을 편집 중이면 공백 충돌 — 모든 병합 끝난 뒤에만.
1-7. **빌드 머리 `<B>` 확정** — fmt·의존성 커밋까지 들어간 통합 머리. 본 트리 반영은 여기서 하지 않는다(§8-0, 골든 커밋 뒤). §1-6 뒤에 G3 수정이 더 들어오면 `cargo fmt --all -- --check` 를 다시.
1-8. (선택) 맥 `cargo check --workspace --all-targets`(FF §5-5) — 맥 여유 ≥ 10 GiB 확인 뒤, `target-n27` 재사용(FF §7).

---

## 2. Windows 빌드 1회

2-1. **어느 트리·target** [리드]
   - 시험·골든·재생 하네스 = 빌드 트리: `git -C C:\t\33-int checkout --detach <B>` → `C:\t\33-int\rust\target`(이미 있음). 회차 중 이 트리 파일을 바꾸지 않음, 골든은 detached 커밋으로 만든 뒤 6e-int 에서 merge(6E:91).
   - 릴리스 바이너리·휠 = DPS step a 가 `-Repo`(본 트리)에서 `cargo build --release`(CARGO_BUILD_JOBS=2, target = `<Repo>\rust\target`)로 다시 만든다(DPS:13-17). 즉 워크스페이스 컴파일은 시험 프로필 1 + 릴리스 1. 하나로 줄이려면 `-Repo C:\t\33-int -TargetDir C:\t\33-int\rust\target`(그러면 `-AnalysisLake`·`-FeaturesLake`·`-UsUniverseDir` 는 본 트리 절대 경로 기본값 그대로라 무관, `-WheelVenvs` 는 §0-4 대로 명시) — 리드 판단. 어느 쪽이든 Python 작업은 본 트리를 돌므로 §8-0 은 필수.
2-2. **만들 것**
   - 바이너리: DPS `$Exes` 14 + 조건부 kis-paper-probe(`[[paper]]`)·stock-execd-live(`[[live]]` — stock-execd 빌드에 `kis-paper-order`·`toss-live-order` feature 를 켠 바이트 사본, DPS:352-360) + **stock-filings**(§0-3). 옆 도구 `kis-paper-one-name` 은 **설치된 릴리스 커밋에서** 빌드해야 session revision 핀이 맞음(메모 side-tool-pin).
   - 휠: stockcore(rust/stock-py, maturin) — 시험용 `<B>` 휠(빌드 트리) + 설치 때 DPS step a 가 `C:\stock\wheels\<R>\stockcore-*.whl`(stock-py 입력이 `<B>` 와 같으면 재사용, DPS:13-15). stock-py 는 Windows 에서만(맥 pyo3 불가 — FF T0.1).
   - 데스크: `ui\desk` dist(DPS step a 의 staging). 시험용 `pnpm install --frozen-lockfile`.
   - 재생 하네스(새 팔): `cargo test --release -p stock-host --test shadow_replay --no-run`(빌드 트리) → `rust\target\release\deps\shadow_replay-<hash>.exe`.
   - feature 조합(BC §2, 6E:87): stock-broker-toss 기본·`--features net`·`--features order-submit` · `cargo test -p stock-broker-view --all-targets` · stock-host 기본 + `--features toss-live`(GL B26 의 cutover 시험은 feature 빌드에서만).
2-3. **clippy(Windows 가 최종 판정)** — FF T0.1, GL §10 끝
   - `cargo clippy --workspace --all-targets -- -D warnings`(stock-py 포함 — 맥에서 못 본 것) · 알려진 위험 `scenario_board.rs:252` sort_by_key(f1). 맥의 cfg(windows) 죽은 코드 경고는 여기서 사라져야 함.

---

## 3. 시험 — Windows 전용 38 + 새 휠 Python + 빌드 확인 줄

3-1. **Windows 전용 38**(GL §10, t2r5 998379938 — 맥은 플랫폼 거부) — 무변수로 통과해야 함, 실패는 원인 판독 뒤 주인에게(플랫폼 탓 금지)
   ```
   cargo test -p stock-host --test cutover            # 9 (이름 = GL §10 첫 줄)
   cargo test -p stock-host --test process_service    # 9
   cargo test -p stock-host --test surface_command    # 19 (H5 골든 3 도 이 바이너리)
   cargo test -p stock-host --lib supervisor::config::tests::an_execd_task_is_adopted_in_the_live_execds_shape -- --exact   # 1
   cargo test -p stock-host --test surface_analysis_request a_foreign_malformed_or_excess_post_writes_nothing -- --exact     # 흔들림 1(39번째)
   ```
   - BC/6E:81 의 'Windows 전용 시험 2개(icacls env · stock-ipc 파이프 상대)' = 이름 추정: `cargo test -p stock-ipc --test acl_identities`(installed_dacl_contains_only_explicit_runtime_and_execd_identities) · `cargo test -p stock-host --lib live_config::tests::an_env_file_readable_by_others_is_refused -- --exact`(live_config.rs:2503). 38 에 안 들어 있으니 같은 회차에 따로.
3-2. **crate 전체 + 빌드 확인 줄** — GL §6 B1–B34(트랙이 넘긴 줄), T1:60(T1 G2·V6 회차 줄), BC §2
   - 덮는 방법: `cargo test --workspace --exclude stock-py --no-fail-fast`(첫 실패 바이너리에서 멈추지 않게) 한 번 → 실패 목록을 GL §2(골든 예상)·§10(Windows)과 대조 → 표 밖 실패 = 멈춤, 주인 트랙. B 줄 중 feature·exact 이름이 필요한 것(B9 human_control/runner_seam 4, B26 `--features toss-live` cutover, B25 manage 3 이름)은 따로.
   - G4 전 판정이 남은 것(원장): B9 fe501724b 행위 변경 4 시험이 '수정 전에도 통과로 기록된 경위' 첫 빌드에서 판정(GL B9) · runner_setups `a_missing_m1` 제외(BC §2) · int16 '새 1'(held support 후보 순서) = int18 통과로 닫힘(GL §8).
3-3. **Python — 새 휠로 한 번 전체**(GL §7 P2)
   - 휠을 풀어 PYTHONPATH 앞에: `$env:PYTHONPATH = '<휠 푼 폴더>;python;.'` → `C:\stock\venv-dev\Scripts\python.exe -m pytest tests/unit -qq --basetemp C:\t\pt-g4`(짧은 basetemp — 메모 pytest-windows-basetemp; 저장소 `.venv` 금지). 실패 0 목표, 남는 실패는 줄마다 원인(휠 탓으로 넘기지 말 것 — 메모 wheel-blamed-test-failure, GL B15).
   - 새 바인딩이 필요해 지금 실패하는 것으로 알려진 파일(확인함 PIN 존재): `test_backfill_minute_bars.py` · `test_commit_snapshot.py` · `test_company_analysis_store.py` · `test_merge_snapshot_commit.py` · `test_rows_snapshot_commit.py` · `test_stockbot_io_dart_fundamentals.py`(이상 stockcore 새 함수 직접 호출) · `test_stockbot_io_symbol_features.py`(features_snapshot_commit) · `test_reference_data_jobs.py` · `test_stockcore_conformance.py`(test_c, 계약 항목 48 arrow.segments) · `test_stockbot_io_daily_ingest.py`·`test_data_jobs.py`·`test_stockbot_io_adverse_disclosure_poll.py`(B15·B17) · `test_kis_master_index.py`·`test_contest_universe.py`·`test_analysis_refresh_universe.py`(B29 — skip 1 이 통과로) · `test_archive_us_identity.py`·`test_owner_requests.py`(B30) · `test_company_us_golden.py`·`test_company_kr_golden.py`(A2) · `test_valuation_inputs.py`·`test_reference_valuation_metadata.py`(P1) · `test_data_job_ownership.py`·`test_data_job_business_reports.py`·`test_stockbot_io_ownership.py` · `test_k1_purge_files.py` · `test_move_closing_auction.py` · `test_us_reference_parity.py` · `test_d1_rebuild_parity.py`·`test_rebuild_us_d1.py` · `test_session_deltas.py` · `test_options_chain_job.py`.
   - BC 의 이름 중 PIN 에 없는 것: `test_analysis_requests_answer` · `test_produce_us_company_analysis`·`test_analyze_stock_script`(T4.1-B 단계 6 이 Python US 생산자 삭제, LD:81) · pytest `business_reports`·`ownership`(→ 위 test_data_job_* 이름). `us_core_screen_parity` 는 Rust(`cargo test -p stock-analysis --test us_core_screen_parity`, GL B28).
3-4. **데스크** — GL H 줄들, LD:73·81
   - `pnpm -C ui\desk vitest run` · `pnpm -C ui\desk exec svelte-check`(맥 int33 = 0/0). 알려진 실패 5 = R1(reasons.v1.json) 2 + surface_command Windows 골든 3 → §4 뒤 0 이어야 함. `--fail-on-warnings` 한 바퀴(6E:180)는 선택.

---

## 4. 골든 재생성 (빌드 직후, 재생 비교 전) — GL §0·§1 규칙

규칙(GL §0): 변수는 값과 무관하게 켜지므로 **시험 이름 + `--exact`** 로 한정. 재생성 뒤 ① `git diff --ignore-cr-at-eol --quiet -- <파일>` 이 0 이면 `git checkout -- <파일>`(줄바꿈만 바뀐 것 되돌림, 메모 golden-regen) ② 예상 목록 밖 파일이 바뀌면 멈춤 ③ 숫자(가격·수량·R·시각) 변화 = ★ 사람 검토 ④ 변수 없이 다시 통과 → 그 골든을 읽는 vitest·pytest. 커밋 = 빌드 트리 detached 커밋 → 6e-int merge(BC 머리말).

4-1. **순서**(GL §1 + A4 위험)
   1. **R1 생성물**: `$env:STOCK_REASONS_UPDATE='1'; cargo test -p stock-reasons; Remove-Item Env:STOCK_REASONS_UPDATE` → `ui/desk/src/lib/generated/reasons.v1.json` · `docs/research/2026-10-14-reason-code-mapping.csv`(inventory.csv 는 입력 — 안 바뀜) → 무변수 `cargo test -p stock-reasons` → vitest 전체(registry.setup.ts). **PIN 실측(확인함)**: 레지스트리 코드 2,184 중 433 이 생성본에 없음 → 큰 재생성 한 번. 생성본에 들어갔는지 셀 것(GL R1): LIVE_OUTBOX_FULL(I1-A 문구) · BACKUP_STOP_REBASED/_UNKNOWN/_UNCHECKED · PAPER_HOLDINGS_UNPROTECTED · LIVE_HOLDING_UNPROVEN · LIVE_MONEY_SCALE_MISMATCH · INVESTOR_INTRADAY_ROW · PLAN_GATE_DEFECT · NPORT_NOT_COLLECTED · ADVERSE_REDUCE · PM_PERSON_CANCELLED_TAKE_PROFIT · PM_TP1_LINE_SELL_RETRY · LADDER_DAY_PROFILE_WITHDRAWS_LEGS · DESK_LOT_ENTRY_FEE_UNREAD · DESK_ORDER_MODIFY_NOT_LIMIT · NAV_STALE · JUNK_PENNY_RECORDED · fa20f4134 의 20(TRENDLINE_BROKEN·NO_LINE_PIVOT 포함). Cargo.lock 무변화.
   2. **탐지**: §3-2 회차의 실패 메시지 `golden <name> differs` / `missing golden` 모음 → 아래 표와 대조, 표 밖 = 멈춤.
   3. **A4 refdata(H2 보다 먼저)**: `C:\stock\venv-dev\Scripts\python.exe rust/stock-host/tests/fixtures/refdata/gen_refdata.py --stock-analysis <빌드한 release stock-analysis.exe>`(새 휠 PYTHONPATH — `analysis_deep_put`·`analysis_scores_all` 필요) → `company_analysis_scores/*.json`(바이트 고정 `-text`) diff 판정. 가치평가 칸이 빠지는 변화면 멈춤(GL A4 ★T4·리드).
   4. 아래 표의 재생성 → 확인 → 커밋.
4-2. **Windows 에서만 재생성 가능(또는 아직 아무도 재생성 안 함)**

| # | 명령(빌드 트리, PowerShell) | 바뀔 파일 · 확인 |
|---|---|---|
| H5 | `$env:STOCK_HOST_UPDATE_GOLDEN='1'; cargo test -p stock-host --test surface_command the_desk_is_told_what_the_runtime_allows_and_why_not -- --exact` + 같은 꼴로 `a_kill_is_released_and_new_risk_resumed_only_by_current_revision_manual_commands` · `a_brake_is_forwarded_whatever_the_health_says_and_a_shutdown_needs_the_supervisor` · `a_brake_on_a_moved_revision_passes_and_the_waiver_is_on_the_receipt` · `a_post_from_a_process_that_is_not_the_operators_is_refused` · `after_a_restart_an_unanswered_command_is_unknown_not_unsent` · `rows_the_runtime_cannot_read_are_shown_unreadable_never_open` | `commands/golden/human_command_*.json`(9) · `runtime_auto_kr_unreadable.json` — `_ready`·`_killed`·`_unreadable` 은 Windows 만. ★리드(T2 안전): order_accounts·명령 목록·거부 사유. `human_command_not_running` 은 맥 5f5965d98 에서 이미. vitest `commands.test`(int7 실패 4 → 0)·`live.test`·`orderTicket.test` |
| H1 | `… --test surface_account_system stack_health_is_200_only_while_every_child_serves -- --exact` | `stage6/golden/stack_health_cases.json` ★리드: 실거래 execd 단독 미가동 = 200 + live_execd, 다른 행 장애 = 503 |
| H3 | `… --test surface_analysis daily_first_page_is_unchanged_by_paging` · `chart_of_a_lane_no_ledger_row_reaches_is_unchanged` · `minute_chart_of_a_lane_no_ledger_row_reaches_is_unchanged`(각 `--exact`) | 칸 추가만(overlay·period_returns·cvd 441e840a2). 봉 값이 바뀌면 멈춤 |
| H8·S3 | `… --test surface_runtime golden_runner_models_for_both_markets -- --exact` · `… --test surface_review golden_portfolio_and_review_for_both_markets`·`golden_measure_for_both_markets` · `… --test surface_review_attribution` · `… --test review_attribution_kernel` | tp1_guard·management 칸(8146d89b0 이 맥에서 이미 일부). **runtime_auto_kr·runtime_position_kr 는 b0 손 편집 = 생성기와 같아야**(GL H8) — 다르면 덮지 말고 b0 |
| H9·H10 | 탐지에서 실패할 때만: `surface_review` 위 둘 · `… --test surface_holding_events golden_holding_events_serving_and_stopped -- --exact` | 수치 바뀌면 ★T4 |
| D1 | `$env:STOCK_DATA_UPDATE_GOLDEN='1'; cargo test -p stock-data --test golden_level_engine_real real_chart_bands_in_both_width_modes_are_the_reviewed_ones -- --exact` | `level_engine_real_golden.json`(9284119cb 은 f5128e8a4 띠 서로소 수정 전) ★T4: SINGLE == PER_TF(일 앵커 5종목) · TSLA 3.6 → 0.47 D1-ATR. `real_chart_bands_never_overlap_nest_or_reach_into_the_price_band` 무변수 통과. 맥/Windows 출력 차이면 Windows 판정(LD:57) |
| A1 | `$env:STOCK_ANALYSIS_UPDATE_GOLDEN='report_layout'; cargo test -p stock-analysis --test report_layout the_layout_document_is_its_golden -- --exact` | 탐지 실패 때만 · LAYOUT_REVISION ≥ report-layout.2026-10-15.2 · 데스크 사본 동기 |
| A3 | `git worktree add --detach C:\t\t4s-regen 2014631f7` → 새 stockcore PYTHONPATH → `python -c "import stockcore; assert hasattr(stockcore,'analysis_merged')"` → `rust/stock-analysis/tests/fixtures/scores/gen_expected.py --refresh-real` → `real_kr_005930.json`·`real_us_aapl.json` 만 빌드 트리로 복사 → 빌드 트리(`<B>`)에서 `rust/stock-analysis/tests/fixtures/contract/gen_contract_cases.py` → `git worktree remove C:\t\t4s-regen` | 점수 칸 변화만인지 ★T4 (6E:160) |
| P1 | 빈 폴더 `%TEMP%\g4-valuation` 만들고 `$env:SB6_NATIVE_VALUATION_FIXTURE_DIR=<그 폴더>; cargo test -p stock-analysis --test pipeline -- --exact valuation_pins_annual_income_quarter_equity_and_actual_share_reference_separately native_currency_conflict_and_scaled_denominator_overflow_are_not_normal_values original_sec_share_metadata_survives_staging_schema_upgrade_and_native_valuation` → `C:\stock\venv-dev\Scripts\python.exe -X utf8 -I scripts/ops/assemble_valuation_fixtures.py --export-dir <그 폴더> --fixtures rust/stock-analysis/tests/fixtures --check` → `--check` 빼고 | `valuation_input_cases.json`·`reference_metadata_documents.json`. VALUE 는 PER/PBR 그대로, 나머지 셋은 null + NOT_READY 사유 → pytest P1 두 파일(FF T4.8 — 스크립트는 PIN 에 있음, drafts/ 초안은 쓰지 않음) |

4-3. **맥에서 이미 재생성 — Windows 에선 무변수 통과만 확인**(실패하면 맥/Windows 차이 = 원인 판독)
   - GL 에 적힌 것: H2·H6·H7·H11·H14(a93d7ce8f) · H4 symbol_plan(bed466404 → 4665b0030) · H13(70279063f) · H15(019d87393) · F1 N-PORT(a61ca797b → 1583a4933) · A2 company_us(a61ca797b → 85487a8ad → 31fc003c7) · H8 일부(e923ccfc3).
   - **GL 이후(GL §8 은 int21 에서 끝남 — 이 런북이 더함, `git log 9284119cb..f5a4f8b02 --grep='^goldens'` 확인함)**: 3db135899(int24, 13) · d5d1c246a(int26, 18 — 세대 28·sell_slot) · 441e840a2(int37 차트 cvd) · 0f14af16f(int33 alert_feed) · 1cd0e677e(int46 company_kr 005930) · 38c1a17da(int47 alert_feed_kr HELD_NEWS_TONE) · 7277a6d6d(int52 네이버 기사 합성) · 8146d89b0(int60 position management 칸) · b696feb8f(int62 junk_filter 줄).
   - **T1·T3 가 G4 로 넘긴 것 중 파일 재생성이 아닌 것(시험 안 기대값 — 무변수 통과)**: V6 회차 12판 지문·package_hash(`golden_setup_packages`·`--test deploy`·`--test stockctl_packages`) · `setup_priority.v1.json` sha256(shadow config 핀) · gate.2026-10-19.1 표 해시 · 정책 목록 `SWING_PM_V6` · `golden_wait_better` 삭제(T1:58-59) · 축이 어긋나면 `scripts/research/priority_rekey.py check`(T1:60).
4-4. **다시 돌리지 말 것**(GL §3): `stock-filings/tests/fixtures/sec_nport/expected.json`(파이썬 오라클 없음, 동결) · `desk_projection/expected.json`(실패할 때만, venv-dev 로) · `rust/*/tests/golden_*.rs` 의 시험 안 기대값.

---

## 5. 데이터 적재 · 1회성 키 작업

### 5-A. 재생 비교 전에 — T4.9 KR 분봉 종가 단일가 이동 + 재백필(6E:124-149, FF T4.9)
조건: `<B>` 의 stockcore 휠(venv-dev 설치 휠은 10-12 판 — 휠을 푼 폴더를 PYTHONPATH 앞에) · 스크립트는 빌드 트리(`<B>`, 본 트리는 아직 옛 머리)에서 돌리고 `--lake-root`·`--state-dir` 는 **본 트리 절대 경로**(`C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical`·`…/data/state` — 아래 상대 경로 `data/…` 는 그 뜻) · Shadow 정지 · KR D1 18:30 적재 뒤 · KR 매일 분봉 작업(20:00–20:35)과 겹치지 않게(CAS 충돌 = exit 3) · `<전날>` = 새 빌드의 매일 분봉 작업이 처음 받는 날의 전날.
5-A1. a 기초 보정 [data/]: `scripts/ops/repair_minute_basis.py --lake-root data/lake/canonical --state-dir data/state --from 2026-10-13 --to <전날> --dry-run --scratch-root %TEMP%\sb43-basis-dry` → 고칠 것 0 이면 끝, 있으면 `--dry-run` 빼고.
5-A2. b 15:32 이동 [data/]: `scripts/ops/move_closing_auction.py --lake-root data/lake/canonical --state-dir data/state --from 2026-08-20 --to <전날> --dry-run --scratch-root %TEMP%\sb43b-move-dry` → `data/state/logs/move_closing_auction/KR-<utc>-dry.json` moved·skipped·post 확인 → 실행(≈ 2 × 날짜 수 세대, 거래량 합 실패 = exit 5).
5-A3. c 재백필 목록(읽기 전용, 결과 파일만): `scripts/ops/closing_auction_gaps.py --lake-root data/lake/canonical --from 2026-08-20 --to <전날> --out data/state/logs/closing_auction_gaps/KR-<utc>.json`.
5-A4. d 재백필 [키][data/] — **21:30 뒤 1회성 작업**(17:40 credit·18:10 kis-consensus·18:40 kis-etf-holdings·short_flow 와 안 겹치게): c 의 `commands` 를 날짜마다 `scripts/ops/backfill_minute_bars.py --market KR --lake-root data/lake/canonical --state-dir data/state --env-file <시세 env> --to <날> --sessions 1 --symbols <목록> --revise` — 먼저 한 날만 `--dry-run`. ≈ 15–18k 콜·세대 80–150.
   - 작업 동작은 **`C:\stock\bin\py-module.cmd` 를 쓰지 않는다**(본 트리 + venv-desk 의 10-12 휠을 묶음 → 새 바인딩 AttributeError, 6E:169 ①). 1회성 작업의 cmd 가 `set PYTHONPATH=<<B> 휠 푼 폴더>;C:\t\33-int\python;C:\t\33-int` · `set PYTHONUTF8=1` · WorkingDirectory `C:\t\33-int` 에서 `C:\stock\venv-dev\Scripts\python.exe -X utf8 scripts\ops\backfill_minute_bars.py … --lake-root C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical --state-dir C:/Users/ddolm/orca/stockbot-v3/data/state …`. a·b·c 도 같은 꼴(키 없음, 손으로 실행 가능).
5-A5. e 확인: c 재실행(refetch 감소·move 0) · 표본 날 `bars_ext` 15:32 거래량 0 · `bars` 15:30 봉 · `stockcore.bars_minute_volume` 하루 합 = 정규 + 장후.
5-A6. (같은 시간대 제약이 없는 읽기) T4.9 범위를 정하려면 c 의 결과로 충분 — af '15:30 누락 재집계'는 c 재실행이 대신(6E:149).

### 5-B. 설치(§8) 뒤 — 새 exe·휠이 `C:\stock` 에 있어야 도는 것(순서 제약 포함)
SEC 는 합계 초당 10 이하·403/429 정지 공유, DART 키 하루 20,000 공유, KIS 시세 키 20/s 공유 — 같은 원천 작업은 시각을 겹치지 않는다(6E:189·195).

| # | 무엇 | 명령 · 순서 제약 | 표지 · 출처 |
|---|---|---|---|
| D1 | N-PORT 분기 이관 | ① `C:\stock\bin\stock-filings.exe nport-quarters migrate --data-root data --dry-run` → 기대 2,983,689 행(2025q2 1,155,928 · q3 43 · q4 41 · 2026q1 410,726 · q2 62,971 · q3 1,353,980), 0 일 때만 실행 ② ①=0 일 때만 `… nport-quarters retire --data-root data` ③ 1시간 뒤 `C:\stock\bin\stock-stream.exe --lake-gc --retired --lake-root data\lake\canonical --dataset relations --runtime-db <runtime.sqlite>`(먼저 `--apply` 없이) → `--apply` ④ ①·② 뒤 `… sec-nport --data-root data --received --force-merge --max-quarters 6`(6분기 zip ~460 MB 각, SEC_USER_AGENT 는 자식 환경으로) · 일요일 05:00 정기 N-PORT 와 안 겹치게 | [data/] 연도 파티션 362 MB 퇴역 = 정민님 승인됨(10-15, 6E:61) · 6E:62 |
| D2 | 마스터 → 유니버스 → 재무 → 1단 | KIS 마스터 갱신(코스피·코스닥 **둘 다** 성공해야 결산월 채택) → 유니버스 작업 → `stock-filings sec-facts --data-root <data> --env-file <SEC_USER_AGENT env> --dry-run` → 실행(≈5.4k 요청) · dart-statements 첫 묶음 [키] → `stock-analysis statements --market KR\|US --mode commit` → 1단 재계산(analysis_universe.v4) | [data/][키] env 는 이름으로만 확인 · 6E:206·214·215 |
| D3 | SEC 공시·서식 백필 | `C:\stock\bin\stock-launch.exe C:\stock\bin\data-job.cmd runner_inputs --phase sec_filings_us --universe data\state\us_universe --us-since-days 731`(≈2,500 콜) → 그 filer 를 덮은 **뒤에만** `stock-filings.exe sec-documents … --symbols-file <data>\state\ownership\scope_US.txt --max-calls 80000 --max-mb 40000 --deadline-ns <now+6h>`(env = ownership US 와 같은 SEC env, **trade.env 금지**) | [data/] 6E:161 ⑤·6E:168 ③. 6E:104 의 '91일 백필'은 이 731일 줄로 대체됨 |
| D4 | T4.12 SEC 참조 백필 | `stock-filings.exe sec-filings --data-root <data> --env-file <repo>\env\trade.env --days 731` · `… sec-facts … --max-calls 6000`(완료까지 반복) → `scripts\ops\us_reference_parity.py --data-root <data> --out <state>\logs\us_reference_parity\<utc>.json --gate`(exit 0 = CLEAN) | [data/] 6E:163 ②④. **전환(cherry-pick 0b9499d1a ad1db93c7 + 빌드·설치 + deploy init)은 이번 설치가 아니라 다음 회차** — 관문 CLEAN 이 설치 뒤 백필에 달림, 기한 2026-12-18(LD:103) |
| D5 | US 일봉 재구축(T4.11) | `scripts\ops\bin\oneoff-rebuild-us-d1.cmd`(probe 1콜 → plan → fetch → stage → parity → confirm, **미장 장 밖**, ≥77,236 페이지 2.3–5.7 h) → `data\state\us_d1_rebuild\parity\<stamp>\summary.json` 판독(분할 후보 CSV = 리드 검토 → `commit_fact_check_actions` dry run → 적용) → `oneoff-rebuild-us-d1-switch.cmd`(인자 없음 = dry run) → `write` → fetch\·stage\ 정리 | [키][data/] 6E:162 |
| D6 | KOSDAQ 지수 1,000세션 + af 단계 | **먼저 실행 여부 확인**(10-14 18:35 1회성 작업이 돌았는지 원장에 없음): lake KR D1 의 KOSDAQ 지수(KIS 업종 1001) 행 수 읽기. 없으면 `python -m stockbot_io.jobs.ingest_benchmarks --market KR --board KOSDAQ --history-sessions 1000 --to <마감일> --lake-root data/lake/canonical --token-cache-dir data/state --dry-run`(dry-run 있음, 확인함) → 실행 → `C:\Users\ddolm\AppData\Local\Temp\claude\C--Users-ddolm-orca-stockbot-v3\f8213422-ed53-446d-92ab-13eca92c7b43\scratchpad\af-data\job-af-1014.ps1 -Wheel <휠 폴더> -Src <같은 커밋 체크아웃>`(파일 있음 10-14 06:17, 확인함 — 끝난 세션 scratchpad 라 지워질 수 있음: 쓰기 전에 저장소로 옮길지 리드 판단) | [키][data/] 6E:117 |
| D7 | KR short_flow 180일 · kr_ssts/kr_loan 180일 | `C:\stock\venv-desk\Scripts\python.exe scripts\ops\data_jobs\symbol_features.py --phase kr_short --history-sessions 120 --env-file <시세 env>`(21:30 뒤, 20:50–21:10 kr_short 와 안 겹치게, 정규장엔 거부) · kr_ssts·kr_loan = end-date 페이지 180일(T4.1-KR 결정, LD:55·75 — 명령은 그 코더 커밋에서) | [키][data/] 6E:196 |
| D8 | KR ETF 구성 | `stock-filings kis-etf-holdings --data-root data --env-file <kis-consensus 와 같은 env> --token-cache-dir <수집기 토큰 캐시> --dry-run` → 첫 실행 → JSON `sample` 을 T4(8f 몫)에 — 단위 확인 전엔 KR 모델이 안 읽음 | [키][data/] 6E:203 |
| D9 | K200 옵션 체인 | 새 휠 → `C:\stock\bin\data-job.cmd options_chain --mode backfill --dry-run`(TDD_* 가격 칸·'코스피 200' 이름) → `--dry-run` 없이 종료 0 까지 매일(≈4,130 세션 × 2 콜, 하루 3,000 예산 ≈ 3일, KRX 거절 = krx_key_refused.json + exit 7 사람이 지울 때까지) | [키(KRX)][data/] 6E:224. KIS 장중 전광판 수집기(3단계)는 10-19 10:05 탐침 결과로 판정(T3:73) — 이 런북 작성 때 결과 파일 아직 없음 |
| D10 | CVD session_deltas + 매물대 정정 | ① `C:/stock/venv-dev/Scripts/python.exe scripts/ops/build_session_deltas.py --market KR --lake-root C:/Users/ddolm/orca/stockbot-v3/data/lake/canonical --state-dir C:/Users/ddolm/orca/stockbot-v3/data/state --source creon_kr_5m --creon-db C:/Users/ddolm/orca/data/bars/kr.sqlite3 --from 2021-07-22 --to 2026-09-01` ② `--source lake_m1 --from 2026-08-20 --to <마지막 M1 날>` ③ `--market US --source lake_m1 --from 2026-09-04 --to <마지막>` · 실측 `--source trade_flow`(trade_flow 첫 적재일부터) · `build_session_profiles` 같은 범위 1회(US 2026-09-04~ · 크레온 2021-07-22~2026-09-01). **각각 `--dry-run` 먼저**(두 스크립트 다 있음, 확인함) | [data/] T3:60·66 |
| D11 | 10-K Item 1 따라잡기 | `stock-filings sec-10k --symbols-file <US 분석 대상 목록>`(범위 지정만) | [data/] 6E:198 |
| D12 | 13F·FTD | 네트워크 없는 측정 `stock-filings sec-13f --data-root <scratch> --zip data\observe\sec_13f\01mar2026-31may2026_form13f.zip --dry-run` → 예약(§8-5) 첫 실행 → 첫 company_analysis US 의 13F 구획이 2026-06-30 기준 LIVE | [data/] 6E:202 |
| D13 | 점수 Rust 첫 일괄 | `stock-analysis scores --markets KR,US --data-root <repo>\data --mode dry-run`(failed 수) → commit(≈1,700 문서 재계산) | [data/] 6E:160 |
| D14 | KR 지수 편입 | `data-job.cmd kr_index_membership --dry-run` → counts 201/150 · non_stock_flagged 0 → 예약(§8-5) | [data/] 6E:165, GL B29 |
| D15 | 네이버 K1 재실행 | `scripts/ops/k1_purge_files.py --mode dry-run` → `--mode commit`(#4–#6 일부·#11·#15 만료분) | [data/] 6E:221 — 정민님 승인됨(10-18) |
| D16 | 지난 자료 삭제 | `data/observe/sec_nport`(3.0 GB, company_analysis US 한 회차 뒤 읽는 곳 0 확인) · `data\observe\sec_13f`(1.6 GB)·`sec_ftd`(1.1 GB)(13F/FTD 첫 실행 뒤) · 옛 13F/FTD 캐시 2.7 GB | **[정민님] 데이터 삭제** · 6E:59·201·202 |

---

## 6. 재생 비교 P·L(S7) — FF §5-5, 6E:13-19

> 10-19 정민님 정정("테스트 할 수 있고 전략 개선할 수 있는 시스템은 두고"): 재생 비교는 이미 만든 시험 장치라 **그대로 돌린다**. 6-4 의 '열린 lot 4 사이드카 변환'·'§0-1 패키지 관문' 관찰은 FreshState 로 대상이 없어짐.
> **10-19 06:39 시험판 결과(리드)**: `-Arms new -PilotMinutes 30`(release 하네스 f5884b786, `-RehearsalTargetDir`) — prepare 6.8분 통과 뒤 하네스 exit 101: ① 하네스가 **설치본 배포의 패키지 판**(S04 1.5.1 등 8개)을 등록·활성화 — 이번 V6 13개 판이 아님 ② 10-12 백업 runtime·execution 쌍을 이주한 뒤 `execd opens: ipc persistence session id mismatch`. 이 도구는 10-14 설계(같은 판 위 옛 빌드 × 새 빌드)라 판 교체 + FreshState 설치에 맞지 않음 → **이번 설치에서는 건너뜀**(도구는 그대로 둠, 설치 뒤 고칠 일: 새 팔이 새 저장소의 패키지 집합을 등록 · 이주한 쌍의 IPC 세션 맞춤). 새 빌드 확인 = Windows 워크스페이스 시험 통과 + FreshState 첫 부팅 + §11 첫 1시간 점검 + Shadow·모의 실가동. 임시 사본 3.8 GB 정리함.

조건: 최종 게이트(§3·§4) 통과 · cargo 0 · 여유 ≥ 6 GB · 한 팔씩 · 첫 팔 30분 시험 · Shadow 정지 · §5-A 끝.
6-1. 태그 exe: `git worktree add --detach C:\t\replay-tag 96f3731d4` → `<B>` 의 `rust/stock-host/tests/shadow_replay.rs` 를 덮어쓰기(커밋 없음) → 그 트리 자기 target 으로 `cargo test --release -p stock-host --test shadow_replay --no-run`. (태그 ≠ 설치본 521799c55 — 비교 기준은 태그, 메모 replay-compare.)
6-2. P 판(시험 30분 → 전체):
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\research\run_replay_compare.ps1 -Run P `
     -From 2026-10-12T08:00:00+09:00 -Until 2026-10-13T20:10:00+09:00 `
     -OutRoot C:\Users\ddolm\orca\stockbot-v3\data\research\replay-compare -WorkRoot C:\stock\tmp\replay-compare `
     -TagTree C:\t\replay-tag -NewTree C:\t\33-int -TagExe <태그 shadow_replay exe> -NewExe <33-int 의 shadow_replay exe> -NewStockctl C:\t\33-int\rust\target\release\stockctl.exe `
     -Base C:\stock\backup\pre-deploy-20261012b -RehearsalTargetDir <dir> -Retire S04_SWING_BREAKOUT -Arms tag -PilotMinutes 30
   ```
   → 그다음 `-Arms`·`-PilotMinutes` 빼고(tag·new·new2). 종료 0 = 설명 안 된 차이 0 ∧ new = new2(arm 열 뺀 행 대조). 라벨 = `plan/impl/STAGE-BOUNDARIES.md` §7 첫 열(`-Boundaries` 기본 = 본 트리). 쓰는 곳 = `-OutRoot`·`-WorkRoot` 만 [data/: data/research/replay-compare].
6-3. L 판 [리드 위임 — L 사본 승인 6E:15]: `-Run L -From <KR일 07:30> -Until <같은 날 20:10> -LiveState C:\stock\state -LiveCopyApproved`(-Base 없음, 스택 정지). **날짜를 다시 정할 것**: 원장의 2026-10-14 는 '정지 다음 KR 일'이라는 뜻이었고, 10-14 lake KR 은 S1 + 호가만(REST M1·VI·연장 M1 없음 — Shadow 정지 중, 메모 replay-compare). 창은 lake 가 덮는 날로 — `replay_compare.py fingerprint` 결과를 보고. L 사본 = 그 팔 extract 직후 삭제.
6-4. 시험 구간에서 볼 것(6E:18): 남겨 둔 KR-PAPER-1 decision_run 행이 부팅을 막는지 · 정지 시점 IPC outbox 미확인 프레임 · L 판의 새 팔에서 열린 lot 4 의 사이드카 변환(prepare 가 `--at-ns` 감지) · §0-1 의 패키지 관문이 하네스 설정에서도 걸리는지(새 팔이 새 판을 등록하면).
6-5. 뒷정리: `git worktree remove C:\t\replay-tag`(자기 target 포함 — 크기 보고) · `C:\stock\tmp\replay-compare` 사본.

---

## 7. 상태 파일 이주 리허설 — 6E:167, 6E:60, 6E:166·223, LD:26

> **10-19 FreshState(삭제)로 §7 전체 생략**: 이주할 파일 없음(첫 부팅이 현재 세대로 만듦), 대상 lot 없음, 옛 상태로 되돌리기 없음(정민님 "구식을 왜 되돌릴라고") — 7-1~7-5 하지 않음. 남는 것은 7-6 의 `-WhatIf` 한 줄(`-FreshState -Step d` 포함 — 지울 목록·크기·거부 조건 읽기만). FreshState 뒤 `-Rollback` 은 거부됨(옛 바이너리는 새 세대를 못 읽음) → 문제는 앞으로 고쳐서 새로 설치. 아래는 기록용.

7-1. 사본 [C:\stock\tmp 쓰기, live 는 읽기만]: 러너 정지 상태에서 `C:\stock\venv-desk\Scripts\python.exe scripts\ops\deploy\state_db.py backup …`(SQLite backup API)로 **지금 상태 파일** 사본(runtime 2.1 GB · execution 2.4 GB — `pre-deploy-*` 는 전부 runtime 10 / execution 5 라 실제 경로를 못 시험, 6E:167). 여유 디스크 ≥ (사본 + 재구성 피크) 확인.
7-2. 이주: **빌드 트리의 스크립트로** `C:\stock\venv-desk\Scripts\python.exe C:\t\33-int\scripts\ops\deploy\migrate_rehearsal.py --backup <7-1 의 백업 폴더> --work-root C:\stock\tmp --log-dir C:\stock\logs --target-dir C:\t\33-int\rust\target`(스크립트가 자기 `<repo>\rust` 에서 `cargo test --release --locked --offline -p stock-domain --test migrate_rehearsal` 을 돌림 — 본 트리 판을 쓰면 옛 머리를 컴파일; 끝나면 사본 삭제). 기대: **runtime 21 → 28 · execution 8 → 9**(PIN 상수 RUNTIME 28 · EXECUTION 9 · HUMAN 4, 확인함 sqlite.rs:439·493·526). 대조: 재구성된 표(candidate_record·IPC 표·execution 표 재구성 2) 행 수 · `PRAGMA foreign_key_check` 빈 결과 · 트리거 `candidate_supersession_names_the_successor_package` 존재(26→27 단계가 DROP IF EXISTS — 2cb0a57b9) · 시간·디스크 피크 기록. **human.sqlite 3 → 4 는 이 도구 범위 밖**(DATABASES = runtime·execution) → 사본에 새 stock-human 으로 한 번 열어 확인하거나 범위 밖이라고 적음.
7-3. lot 메모리(사본에서, 이주된 runtime 이어야 함 — 다른 세대 거부, stockctl.rs:79-86):
   `stockctl lots migrate-memory --runtime <사본 runtime.sqlite> --check` → 4 lot 각 JSON(변환 거부 = 설치 중단 사유 — stage 가 InitialRisk 아니면 거부) → `--check` 없이 → `stockctl lots rollback-memory --runtime <사본> --check`(롤백 변환기, T1:61 ①) — 둘 다 ok.
7-4. 패키지 관문(사본에서): §0-1 의 `stockctl packages handover <사본> <전략@새 판>` 13개 → open_lots·open candidates·entry_state 기록 → 정민님 결정 자료.
7-5. 롤백 리허설 점검표(6E:166·223): 흡수 rung 수 = 0 · 작동 중 `PM_TP2_TAKE_PROFIT` 티켓 수 · `-Rollback` 은 모의 보유·걸린 주문이 있으면 거부(paper-holding.ps1) · 바이너리만 되돌리기는 a6b3860e·LIVE-12 이후 불가(DPS:161-172) — 되돌리기는 `-Rollback`(백업 복원) 또는 rollback-memory 뒤.
7-6. `deploy-20261006.ps1 -WhatIf`(§8-1 인자 그대로) — 읽기 검증만.

---

## 8. 설치 — 장 밖에(또는 작동 중 PM_TP2_TAKE_PROFIT 0 확인, 6E:223 ①·T1:61 ②)

8-0. **릴리스 커밋 `<R>` → 본 트리** [정민님: 병합·커밋] — §0-2. §4 골든 커밋을 6e-int 에 merge 한 뒤: 통합에서 `git merge s2a-stockbot`(본 트리 문서) → `<R>` → `count_lake2.py <R>`·`judge_props.py`·`registry_text_check.py` 다시(§1-2·1-3) → 본 트리 `git -C C:\Users\ddolm\orca\stockbot-v3 merge --ff-only <R>`(본 트리에서 `git add -A`·`commit -a` 금지 유지, 6E:29). 그 뒤 설치가 끝날 때까지 본 트리·통합에 커밋 금지(메모 install-head-freeze). `<B>`..`<R>` 차이가 골든·문서뿐인지 `git diff --stat <B> <R> -- rust/ ui/desk/src strategies/ scripts/` 로 확인(아니면 §2–§4 를 `<R>` 로 다시). DPS 는 `-Commit` 없으면 `-Repo` HEAD 가 **rust/·ui/desk/ 아래 깨끗해야** 돈다(DPS:187-188) → 8-1 전에 `git -C C:\Users\ddolm\orca\stockbot-v3 status --short -- rust ui/desk` 가 빈 출력.

8-1. **WhatIf** [정민님 승인 뒤]:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -Command "& 'C:\Users\ddolm\orca\stockbot-v3\scripts\ops\deploy\deploy-20261006.ps1' -WhatIf -Stamp 20261019a -WheelVenvs 'C:\stock\venv-desk','C:\stock\venv-dev' -PackageSet '<§0-4 의 13개>'"
   ```
8-2. **deploy.toml 손 편집** [정민님 선언 포함] — `C:\stock\etc\deploy.toml`
   - `[capabilities."STRUCTURE.SETUPS_M15"]` 선언(없으면 deploy init 경고 '장중 셋업 없음', 확인함 deploy.rs:3890-3900; 6E:114).
   - `[[live]]` 를 넣으면: 계좌 선언(시드·주문당 명목 상한·일 신규 위험 상한), US-LIVE-1 금액 칸 `scale = 4`(예 $15,000 = `{ raw = 150_000_000, scale = 4 }`), KR-LIVE-1 `scale = 0`(다르면 LIVE_MONEY_SCALE_MISMATCH, 6E:218) — `isolated_service_identity = true` 강제, `paper_identity_exemption` 줄 삭제 → 모의 execd 도 격리 계정(6E:85·69).
   - 모의 run-as(6E:69): `execd_sid = "<stock-paper SID>"`(190행 W32Time 자리표시 교체) · `execd_has_broker_credentials = true` · `isolated_service_identity = true` · `[[paper]] env_file = 'C:/stock/secrets/kis-paper/kis-paper.env'`.
8-3. **설치 단계**(a b c d e f g p j k l) [정민님]:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -Command "& '<ps1>' -StopDesk -FreshState -Stamp 20261019a -WheelVenvs 'C:\stock\venv-desk','C:\stock\venv-dev'"
   ```
   - **-FreshState(정민님 10-19)**: `-StopDesk` 필수(없으면 desk serve 때문에 d 거부) · 단독 수집기·브로커 뷰는 step c 가 끔, 그 밖에 state 를 쓰는 것은 먼저 멈춤 · 킬·일시정지가 걸려 있으면 d 가 거부(설치 전에 해제할지 유지할지 정민님) · d 뒤 `C:\stock\tmp\deploy-20261019a\fresh_state_receipt.json` 에서 status=DELETED · 지운 항목·크기 · 세대 runtime 21 / execution 8 확인 · human.sqlite 등 나머지는 `backup\pre-deploy-20261019a`(기존 d 백업 그대로) · g = 'warm skipped' · o 의 첫 부팅이 runtime 28 / execution 9 생성(이 Shadow 단계부터는 플래그 불필요 — 영수증으로 판별). d 가 중간에 끊기면 다시 돌릴 때 영수증 목록만 마저 지우고, DELETED 뒤에는 아무것도 지우지 않음.
   - step p 만 먼저 `-Step p -WhatIf`(전체 읽기 검증) → `-Step p`(6E:84). 격리 계정 작업 등록 = `-RegisterLiveTask`·`-RegisterPaperTask` **[관리자][정민님: 비밀번호를 schtasks 입력창에 직접]**(DPS:303-308).
   - 격리 계정 준비 [정민님][관리자](6E:69·82): `New-LocalUser stock-paper`(비관리자) SID · secpol 일괄 작업 로그온 · env 사본 + `icacls … /setowner *S-1-5-32-544` · `/inheritance:r /grant:r *S-1-5-18:F *S-1-5-32-544:F *<SID>:R` · 실거래 계정 = 비관리자 로컬 계정, 토스 env `icacls <env> /inheritance:r /grant:r *<live_sid>:R SYSTEM:F Administrators:F`, 토큰 캐시 쓰기·runtime 읽기·lake canonical 읽기(없으면 CA_LEDGER_UNREADABLE).
8-4. **손 복사 · 교체(그 작업이 돌지 않을 때만 — 실행 중 .cmd 교체 금지, 메모 cmd-file-swap)**
   - `stock-filings.exe` → `C:\stock\bin\`(§0-3 (나)를 고른 경우).
   - `desk-serve.cmd`(데스크 정지 상태에서만, 6E:66) · `minute-kr-daily.cmd`·`minute-us.cmd`(설치본 09-28 판이 kr_regular_session_values·build_session_profiles 단계를 빠뜨림 + session_deltas 두 줄 — PIN 판에 이미 있음, 확인함; 6E:169 ④·T3:60) · `minute-kr-recheck.cmd`(새) · `analysis-scores.cmd`(새) · `desk-collect.cmd` · **`owner-requests.cmd` 는 새 stock-surface exe 와 같은 단계에**(옛 exe + 새 cmd = 게이트 닫힘 읽기, 새 exe + 옛 cmd = exit 64, 6E:157).
   - `kr-morning-chain.cmd` 단계 4 뒤 `4b options_chain --mode daily` — **저장소 판에 넣음**(리드 10-19, 6E:224 ③ = 저장소 쪽) → `scripts\ops\bin\kr-morning-chain.cmd` 를 `C:\stock\bin\` 에 복사(아침 체인 08:15·08:40·09:20 이 돌지 않을 때). 첫 실행 전에 `data-job.cmd options_chain --mode backfill --dry-run`(t3.md:72).
   - `backfill_minute_bars.py` 와 stockcore 휠은 같은 단계(휠 없이 스크립트만 바뀌면 M1 작업 AttributeError, 6E:169 ①) — 본 트리 `<R>` + step f 휠이 한 번에 만족.
   - K1 일일 정리 경로 전환(6E:220): `C:\stock\tools\k1-purge\daily.ps1` 의 `$exe` → `C:\stock\bin\stock-analysis.exe`(PIN 의 stock-analysis 에 `purge-naver` 있음, 확인함 stock-analysis.rs:62) · `$repo` → `C:\Users\ddolm\orca\stockbot-v3`(§1-7 뒤 `scripts\ops\k1_purge_files.py` 가 생김). 그 전까지 `C:\t\k1-files` 지우지 말 것.
8-5. **예약 작업** [정민님 — 예약 작업 등록, ST:11]
   - **DPS 가 하는 것**: b 정지(watchdog·desk_sections·desk_collect) · i 등록/갱신(`STOCK Data desk_collect` 매 1분 IgnoreNew · `STOCK Data desk_sections` 15분 + `--env-file`) · i 에서 `STOCK Data surface_refresh` 삭제 · k watchdog · m 입력 작업(kr_status_hot·disclosures_kr·disclosures_us) · n stack-boot 러너 줄(DPS:18-122).
   - **새로 등록**(모두 `C:\stock\bin\stock-launch.exe C:\stock\bin\<래퍼> …`):
     `STOCK Ingest M1 KR recheck` KR 세션 09:35(minute-kr-recheck.cmd — 없으면 RECHECK_MISSED exit 4, 6E:169 ②) · `open_data us_filings` 화–토 19:10(SEC) · `open_data kr_filings` 매일 **19:55**(19:40 은 dart_ds005 와 DART 키 충돌, 6E:161 ③) · `statements US` 06:00 · `statements KR` 20:20(6E:195) · `runner_inputs sec_filings_us` 화–토 09:30 — **`disclosures_us` 를 Disabled 로 둘지 이것으로 대체할지 하나로**(6E:161 ⑤) · `kr_index_membership` 평일 18:30 · `open_data us_treasury` 화–토 07:20 · `open_data us_macro` 07:25(us_fred 철회, 6E:151) · credit_balance 평일 17:40(`stock-stream --credit-daily …`) · ownership KR 18:20 · ownership US 07:30 · business_reports KR 19:00 · business_reports US 08:30 · kis-consensus 18:10(두 TR ≈12분, `stock-analysis consensus --market KR --mode commit` 이어서) · finnhub 07:00(finnhub.py 하나 — 16:10 단독 작업은 등록 안 함, 6E:188) · us_official 매주 06:40 · us_13f 일 05:30 · us_ftd 일 06:30 · kis-etf-holdings 평일 18:40 · ir-notices 08:00·19:00 · mover_capture KR 19:10·US 08:10(8f 제안) · kr-sector-indexes 평일 18:30 뒤(+1회 `--history-sessions 300` — 이미 있는지 먼저 확인, 6E:112).
   - **바꿀 것**: `STOCK Ref analysis_scores` → `scripts/ops/bin/analysis-scores.cmd`(그 전엔 30분마다 실패, 6E:160 (2)) · owner_requests: Python 작업 끄기 + Rust 작업 켜기를 **같은 단계 i 에서**(6E:204) · `symbols us-daily --standing` 인자에 `--analysis-lake <data>\lake\analysis --kis-dictionary <data>\state\symbol_dictionary.json`(T4.12 ③, 저장소 밖 등록) · `STOCK Sem calendar`·`STOCK Data open_data us_av_est` 에 `--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json` · `STOCK Ingest M1 KR/US` 에 `--hot-demand C:\stock\state\hot_demand.v1.json`(선택) · report-worker 작업이 있으면 desk serve 와 같은 `--runtime-state`·`--shadow-config`(6E:100) · **`STOCK Data k1_naver_purge`(05:20) 는 작업 정의는 그대로, daily.ps1 안 경로만(8-4)**.
   - **Disabled 그대로(이미 10-18 리드가 끔)**: `open_data us_cboe` · `open_data us_shint` · `Ref short_volume US` · `kr_events massive_ca` · `us_identity lists` · `market_context US cnn` · `Ref open_gap capture`(LD:101·105-108, 6E:152-157). **`open_data us_regsho` 는 등록하지 않음**(6E:155 가 6E:200 을 뒤집음).
   - **해제(나중)**: `STOCK Data k1_naver_purge` = 설치 뒤 3주(Unregister + `C:\stock\tools\k1-purge` 정리, 6E:220).
   - **재시작**: standalone 작업 2개(새 .cmd 가 stock-standalone.exe 호출, 6E:184 ④).
8-6. 공시 요지 정지 표지(새 빌드 데스크가 읽음): `scripts\ops\llm_jobs.ps1 -Mark -Since 2026-10-05T02:10:04Z -Why '개발 기간 정지(정민님 2026-10-05)' -RepoRoot <데스크 --repo-root>`(6E:217) — 개발 끝날 때 `-Resume` 은 정민님 몫.
8-7. venv 의존성 [정민님 — 설치 승인 범위]: `uv pip install --python C:\stock\venv-desk\Scripts\python.exe pyarrow==25.0.1`(6E:163 ①) · venv-desk·venv-dev 에서 yfinance 제거(§1-5 의 lock 뒤, 6E:153).

---

## 9. 설치 때 정민님 몫 (한 표)

| # | 결정·손 | 근거 |
|---|---|---|
| 1 | ~~열린 Shadow lot 4 처리~~ → 해결: `-FreshState` 로 옛 Shadow 상태 삭제(정민님 10-19) — 남은 손 = 설치 전 킬·일시정지 상태 확인(걸려 있으면 d 가 거부) | §0-1 |
| 2 | 릴리스 커밋 병합·본 트리 반영 · 설치 실행 · 예약 작업 등록/변경 · 의존성(yfinance 제거·pyarrow) | AGENTS §2, ST:11, 6E:153·163 |
| 3 | Shadow 재가동(`-ShadowStart` = 정민님 Shadow 승인) · 모의 키 날 | DPS:125, AGENTS §2 |
| 4 | `[[live]]` 선언(시드·주문당 상한·일 신규 위험 상한, US scale 4) · 실거래·모의 격리 Windows 계정(비밀번호는 schtasks 창) · 모의 run-as 여부(안 지으면 모의 venue = PAPER_IDENTITY_MISMATCH 로 꺼짐 — 대회 영향) · ON(계좌별 LIVE_ENABLE) | ST:11, 6E:48·69·82·85·86·218 |
| 5 | 토스 ON 첫 실측: 백업 조건주문 걸린 종목에 1주 지정가 매수 → 409 여부 | 6E:219 |
| 6 | owner_requests 알림 env: .env 의 `DAILY_DIGEST_ENV_FILE` 설정 여부(리드는 .env 를 안 읽음) | 6E:204 |
| 7 | 데이터 삭제: data/observe/sec_nport·sec_13f·sec_ftd · 저장된 Cboe 행 ① · Yahoo 이관 US 일봉 ② · nasdaqtrader 지난 사본 ⑥ · Massive 장부 행 ⑦ | LD:104, 6E:201·202 |
| 8 | FINRA 무료 Public 자격 계정 ③ · Tiingo 플랜 ④ · (선택) 한은 금통위 일정 ⑧ | LD:104 |
| 9 | KR 보드에서 빠진 6종목(196490·005030·472230·473050·469900·005110) 닫힘 반영(승인 apply 경로, CCO 방식) | LD:70 |
| 10 | KRX 공매도 잔고 = 새 MDC 계정(자동 수집 약관 금지 — 사람 손 CSV 만) | 6E:42·197, LD:55 |
| 11 | features `set=us_nport` period 부분 파티션 은퇴(DAT-24) | 6E:33·42 |
| 12 | Windows 업데이트 일시 중지(1–2주) 권고 — 답 대기 | 6E:230 |
| 13 | 보고만: §14 경고 일손실 −3 %·낙폭 −10 % [U] · 돌파 위험 0.5 % → T-I 1.5 % × 등급(T1.9) · S04/S07/S10/S11 유형 표 전환 | 6E:115, LD:85, T1:29 |
| 14 | 킬 해제·`resume` 은 이 런북에 없음 — 필요하면 별도 승인 | stockctl.rs USAGE |

---

## 10. Shadow·모의 기동 [관리자][정민님]

관리자 PowerShell 에서(비승격 stockctl start 는 봉인 불일치로 3.7 s 거부 — 메모 shadow-start-admin-required).
10-1. step o 까지: `powershell -NoProfile -ExecutionPolicy Bypass -Command "& '<ps1>' -Step b,c,g,o -StopDesk -ShadowStart -Stamp 20261019a -WheelVenvs 'C:\stock\venv-desk','C:\stock\venv-dev' -PackageSet '<13개>'"` — o = 등록·activate + 러너 없는 첫 부팅(stockctl.first-boot.toml)이 **빈 상태에서 runtime 28·execution 9 를 새로 만듦**(FreshState 뒤 — 이주 아님, 열린 lot·후보 0 이라 supersede·관문 대상 없음). 첫 부팅 정지 걸림 함정(execd 브로커 증거 대기, 메모 first-boot-stop-hangs-execd) 주의 · execd `--shared-state` 가 runtime.sqlite 생기기 전에 떠도 되는지 여기서 확인.
10-2. ~~lot 메모리 변환~~ — FreshState 로 대상 lot 0, 하지 않음(`stockctl lots migrate-memory` 는 코드에 그대로 남음 — 다음에 보유를 이어받는 설치 때 씀).
10-3. 나머지: `-Step h,i,j,k,m,n,l -StopDesk -ShadowStart`(같은 -Stamp). h = SERVING 까지 · i = desk_sections·desk_collect 작업 · j = 데스크 · k = watchdog · m = 입력 작업 · n = 로그온 러너 줄.
10-4. 모의: `[[paper]]` + env 사본이 있으면 venue 열림, 없으면 DISABLED PAPER_ENV_MISSING(Shadow 는 돎). 모의 1종목 점검 도구 = 설치 커밋에서 빌드한 `kis-paper-one-name`(모의 호스트 고정·키 미출력).

## 11. 첫 1시간 점검

```
powershell -NoProfile -ExecutionPolicy Bypass -Command "& 'C:\Users\ddolm\orca\stockbot-v3\scripts\ops\shadow_first_hour.ps1' -Stamp 20261019a -ExpectActive 'S03S_SWING_PULLBACK_BUY@1.3.0','S04_SWING_BREAKOUT@1.7.0','S04_SWING_RETEST@1.2.0','S06_SWING_TREND_FOLLOW@1.3.0','S07_EVENT_GAP_FILL@1.2.0','S08_EVENT_CONTINUATION@1.2.0','S09_VALUE_PULLBACK_BUY@1.3.0','S10_WYCKOFF_SPRING@1.2.0','S11_INTRADAY_MOMENTUM@1.1.0','S12_STRUCTURE_PULLBACK@1.0.0','S13_EARLY_UPTREND@1.0.0','S14_ADVERSE_ABSORB@1.0.0','HUMAN_MANUAL@1.0.0' -ExpectRetired 'ACC_HIDDEN_GEM@1.0.0' -ExpectRuntimeGen 28 -ExpectExecGen 9"
```
(§0-1 에서 (나)를 고르면 ExpectActive 의 그 넷은 1.0.0 + NO_NEW 로 — 행 3 은 ACTIVE 만 보므로 리드가 판정.) 읽기 전용, 결과 사본 = `C:\stock\tmp\shadow-first-hour`. 행 4 = DISABLED PAPER_ENV_MISSING 은 '보호 안 된 보유' 목록이 비어야 통과(GL B27). exit 1 = 불합격 행.
설치 뒤 첫 날 확인(원장 모음 — 결과는 주인 트랙에): 데스크 SLOW 로그 `data/state/logs/desk/serve-<KST>.log`(6E:66) · 데스크 계정이 `state\paper-execd`·`state\live-execd` 읽기, 브로커 뷰·실거래 execd 계좌 지문 일치(6E:55·69) · `market_context US kis_obs` 뒤 lake us_idx_vix 행 · market_context US health 가 cboe 없이 HEALTHY(6E:152) · trade_flow·sector_index_snap lake 디렉터리 · investor_intraday 금액 단위 = 첫 응답 거래대금 대조(6E:151) · kr_est 20:10 매니페스트 '모름' 0(6E:105) · dart_list_receipts.v1 로 catalyst_today 채움(6E:120) · kr_earnings_calendar.v2 는 마스터 → 유니버스 뒤 참 · IR 공시 unread 원인 분포 · ClinicalTrials 403 이면 FAILED:HTTP_403 로 보이는지(6E:199) · data_completeness KR 첫 16:50 실행 시간 · sweep 첫 주기 KOSPI 0001·SPY@AMS 행(GL B32) · Shadow PM 매도의 `$.plan.purpose`(GL B33) · CVD 실측 98–102 % 띠(T3:61) · 매도 경로 1회 확인(SSR:227) · 측정 M1–M4(GL §9 — 차트 첫 요청·US 시총 상주·portfolio_risk·alert_feed 요청당 비용) · 설치·리허설 실측(desk_sections 정점, desk-collect RSS, standalone RSS, bars_rest_coverage 쓰기량, universe-stage `-NeedMB` 6,600 보정 — 6E:122·186·209) · 13F 구획 2026-06-30 LIVE · 테마 receipts OK(T3:39).
뒷정리(PRINCIPLES §4-1): `C:\t\replay-tag`·`C:\t\t4s-regen` worktree · 리허설 사본 · `%TEMP%\g4-valuation`·`sb43*-dry` · `mr-g4` 사본 · 빌드 트리 debug 증분 캐시 — 정리한 것과 확보 용량을 보고에.

---

## 12. 낡거나 충돌하는 항목 (build-checklist·원장 대비)

1. **패키지 판**: BC §1-6·§9-6·6E:119 의 S04 1.6.2 집합 → 낡음. 이번 = §0-4 의 13개(6E:222). '열린 후보·lot 이 있으면 옛 판 NO_NEW 로 넘김'(BC §9-6) → PKS 는 그렇게 하지 않고 **멈춘다**(§0-1). 6E:222·FL:76 의 'lot 4 영향 없음' = 지문만 맞음. FL:76·T1:61 의 '옛 판 RETIRED 토큰' → PKS 는 재판(re-version)으로 옛 판을 집합에서 뺄 뿐 RETIRED 토큰을 쓰지 않음(Get-PackageSetTokens, PKS:477-500) — 옛 판을 다시 register 하지 않는 한 결과는 같음.
2. **setup_priority**: BC §1-6·6E:213 의 `setup_priority.v2.json` → 그런 파일 없음. 정본 = `strategies/capital/setup_priority.v1.json` **141행 · pm_axes 12**(확인함; T1:28 의 '축 13' 은 세는 방식 차이로 보임 — 재키 도구 `priority_rekey.py check` 가 판정).
3. **세대 번호**: BC §9-2 의 21→26 / 26→27 → **runtime 21→28 · execution 8→9 · human 3→4**(PIN 상수). 사이드카 변환 순서 = step o 첫 부팅 → migrate-memory → h(6E:60), DPS 에 들어 있지 않음.
4. **lake 수**: BC 59/46 · 6E 72/58·74/60 → **76/60**(PIN).
5. **사유 코드**: BC §1-5 의 코드들은 레지스트리에 있음(exec·gate·ops — 확인함) **단 생성본에 없음 → R1 재생성**. `BINDING_LOST` 는 레지스트리에 `LIVE_CREDENTIAL_BINDING_LOST`(exec.toml:1706)로 있고, `CA_LEDGER_UNREADABLE`·`DESK_BUSY`·`US_REFERENCE_STALE`·`SYMBOL_MASTER_GATE_HOLD`·`RECHECK_MISSED` 는 레지스트리 toml 에 없음(Rust 소스에만) — 등록 대상인지는 stock-reasons coverage 시험이 판정(손으로 더하지 말 것; coverage 입력 inventory.csv 는 10-14 판이라 그 뒤 새 코드를 못 잡을 수 있음 — 리드 확인 거리). `LIVE_DISABLE` 은 사유 코드가 아니라 사람 명령 종류.
6. **desk_collect producer env**: BC/6E:184 의 '허용 이름 4개(NAVER 둘·FINNHUB·FRED)' → **3개**(PRODUCER_KEYS = NAVER_CLIENT_ID·NAVER_CLIENT_SECRET·FINNHUB_API_KEY, 확인함 — FRED 제거 18c3fe89f).
7. **컨센서스 US 16:10 단독 작업**(BC §9-4) → 등록 안 함, finnhub.py 07:00 하나(6E:188). `us_fred` → `us_macro`(6E:151, T3:29).
8. **dart-statements 예약**: 6E:207 '매일 19:30 `dart-statements --max-calls 5000` 새 작업' ↔ 6E:195 'statements.py KR 20:20 이 dart-statements --max-calls 8000 → statements' — 같은 일을 두 작업이 함. 하나만(권고 = statements.py 20:20, 뒤에 적힌 84 줄) — 리드 결정.
9. **kr_filings 시각**: 6E:193 19:40 ↔ 6E:161 ③ 19:55(19:40 = dart_ds005 와 키 충돌) → 19:55.
10. **us_regsho**: 6E:200 '매일 08:10 새 등록' ↔ 6E:155 '등록하지 않음'(FINRA 약관) → 등록 안 함.
11. **SEC 영수증 91일 백필**(BC §9-5·6E:104·178) → T4.3 의 `sec_filings_us --us-since-days 731` 1회 백필로 대체(6E:161 ⑤).
12. **Cboe·FINRA·Massive·CNN·open_gap 작업 해제** → 10-18 리드가 이미 끝냄(LD:101·105-108) — 설치 때 Disabled 확인만.
13. **T4.12 전환**은 G4 설치 단계가 아님 — 설치 뒤 백필 → 관문 CLEAN → 다음 빌드·설치(기한 2026-12-18).
14. **K1 도구 이식**: 6E:220 '통합 이식판 wk/k1-purge-int 이식 중' → c56195b84 로 병합됨(LD:84), PIN 의 stock-analysis 에 purge-naver 있음 → 경로만 바꿈.
15. **CVD 래퍼 줄**: 6E:225 '래퍼에 두 줄 넣기' → PIN 판 래퍼에 이미 있음 — 설치 = 복사만. K200 4b 줄은 **아직 없음**.
16. **골든 목록(GL)** 은 int21 에서 멈춤 — 그 뒤 맥 재생성 9커밋을 §4-3 에 더함. GL H5 'surface_command 골든 3 = Windows' 는 그대로 남은 유일한 Windows 재생성 묶음.
17. **Python 시험 이름**: BC §5 의 `test_analysis_requests_answer` · `test_produce_us_company_analysis` · `test_analyze_stock_script` · pytest `business_reports`·`ownership` 은 PIN 에 그 이름 파일 없음 → §3-3 의 이름. `us_core_screen_parity` 는 Rust 시험.
18. **observability.rs Snapshot 빌드 오류(BC §1-2)·맥 n15 빨강 4** → 이후 맥 회차에서 check 0·해당 시험 통과(GL §8 int13–int21; no_vague_blank 는 743662baa 등) — Windows 회차에서 무변수 통과만.
19. **재생 비교 L 날짜**: 6E:18 의 2026-10-14 창은 lake 결손(S1 + 호가만) 날 — 다시 고름(§6-3). P 의 `-Retire S04_SWING_BREAKOUT` 는 10-14 설계 인자 그대로 옮김(이번 집합에서 S04 는 재판이지 은퇴가 아님 — 하네스 의미를 첫 시험 구간에서 확인).
20. **DPS 기본값**: `-WheelVenvs` 에 저장소 `.venv`(AGENTS §5 와 충돌) · `-PackageSet`·`shadow_first_hour` 기대값 낡음 · `stock-filings` 미포함 — §0-3·§0-4.
21. **migrate_rehearsal.py** 는 runtime·execution 만 — human.sqlite 3→4 는 리허설 밖(§7-2).
22. **원장에 결과가 없는 1회성 작업**: KOSDAQ 지수 1,000세션·af 데이터 단계(10-14 18:35 예정) — 돌았는지 기록 없음 → §5-B D6 에서 lake 로 먼저 확인.
