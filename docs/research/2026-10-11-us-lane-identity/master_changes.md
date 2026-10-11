# 심볼 마스터 보강(안 C) — 정민님 승인 묶음 초안 (5a → 97 검토)

근거는 `lane_verdicts.csv`(러너 레인 105, 1차 출처 판정)다. 항목별 id·날짜·비율·근거 URL 은 `master_changes.csv`(49행)에 있다. 마스터 쓰기는 아직 아무것도 하지 않았다.

**마스터의 성질**: `symbol_master` 는 append-only 사건 원장이다(`stock_symbol::event`).
- 고칠 때는 `MAPPING_CORRECTED` + `supersedes` 로 새 사건을 더한다. 기존 행은 고치지 않는다.
- 쓰기 도구는 `stock-migrate symbols …` 이고, 기본은 dry-run, 적용은 `--apply --approval-file <정민님 승인 파일>` 이다.
- US 팩트체크 정정을 넣는 하위 명령은 아직 없다(`bootstrap`·`us-history`·`us-daily` 뿐). 이 묶음에는 **새 하위 명령 `symbols correct`**(팩트체크 CSV → 사건, dry-run 기본)가 필요하다.
- 승계 연결은 **마스터에 그런 사건 종류가 없어** 사건 종류 추가가 필요하다(코드·골든).

| 묶음 | 대상 | 바뀌는 것 | 안 바뀌는 것 | 되돌리기 |
|---|---|---|---|---|
| **1. 창 경계 정정** | 10 종목 11 창: HAWK·HTZ·LILAK·LION(2)·NE·SERV·SES·TLN·UA·WTW | 월 단위로 늦게 열린 창의 시작을 공시 날짜로 앞당긴다(`MAPPING_CORRECTED`, supersedes = 월 단위 창). 그 사이 날짜의 티커→id 판독이 바뀐다 — 예: HAWK 2026-05-07..05-29 봉·사건이 HawkEye 로 판독되고, 팩트체크·기업행동 행의 SESSION 판독이 맞게 된다 | 봉(lake)·기업행동 원장·판정 행·다른 id 의 창. 러너의 레인→id 대응(레인 마지막 봉 시점)은 그대로라 오늘 러너 판단은 불변이다 | 원래 창을 다시 세우는 다음 revision 사건을 더한다. 또는 GC 전이면 마스터 세대 CURRENT 를 직전 세대로 되돌린다 |
| **2. 결함** | MNR 창 없음 · NBIS 1개월 stub id · META·NMM 의 잘못된 ISSUER 행 · BSP·BTBT 한 증권 두 id · FCFS·FWDI `MAPPING_CORRECTED` 겹침 | MNR: 2023-10-25 LISTED 창을 추가한다(지금 742 봉이 어느 창에도 없음). NBIS·BSP·BTBT: 중복 id 의 창을 정정으로 닫고 한 id 로 판독되게 한다. META·NMM: 잘못된 회사 CIK 를 떼어 공시가 엉뚱한 id 에 붙지 않게 한다. FCFS·FWDI: 겹침 원인을 먼저 확인한 뒤 틀린 쪽을 닫는다 | 영구 id 자체는 지우지 않는다(닫힌 id 는 이력에 남는다). 봉·원장·판정. 러너의 오늘 판단 | 1과 같다. 단 **id 병합은 사실상 되돌리기 어렵다** — 병합 뒤 그 id 로 쓰인 사건이 생기면 분리가 필요하다. 그래서 병합은 FIGI·CIK 가 같은 NBIS·BSP·BTBT 만 하고, FCFS·FWDI 는 확인 뒤로 미룬다 |
| **3. 승계 연결** | 24 종목 25 연결: ASH·BLK·BSP·BTBT·CLDX·CR·CXW·DD·FCFS(2)·FTI·FWDI·HR·KNX·LILAK·LION·MTCH·NMM·PFSI·QGEN·SIRI·SPB·STE·TPL·WES. 이 중 '한 증권에 id 둘' 5: BSP·BTBT·CLDX·CXW·FCFS 2016 | 새 사건 종류(가칭 `SUCCEEDED_BY`): 옛 id → 새 id · 효력 세션 · 비율(CLDX·NMM 1:15, LION 0.989632, SIRI 약 1:10, DD 1.2820, FTI·HR·TPL 1:1, 나머지 미추출) · continuity = `PRICE`. 리더가 이 연결로 옛 id 레인을 이어 붙일 수 있게 된다(지금은 재편일에서 끊김 — 예: BLK 2024-10-01, SIRI 2024-09-10) | 연결을 읽는 리더가 생기기 전까지 러너·차트 판독 불변. 비율 미추출 연결은 비율을 확인할 때까지 continuity 를 `LINEAGE_ONLY` 로 둔다 | 연결을 무효로 하는 다음 revision |
| **4. 수익률 잇지 말 것** | 파산 재발행 HTZ 2021-07-01·NE 2021-06-09·VAL 2021-05-03·TLN·WOLF 2025-09-29 · 분사 AA 2016-11-01·CR 2023-04-04 | 3번 연결을 continuity = `LINEAGE_ONLY` 로만 기록한다(계보 기록용, 가격 잇지 않음). 회사 분석의 '같은 회사' 표시에만 쓴다 | 가격 계열 — WOLF 옛 주식 봉과 AA 분사 전 봉은 안 B 판정(`IDENTITY_CHANGE`)이 자른다. 나머지는 레인에 옛 주식 봉이 없다 | 3번과 같음 |

참고:
- **승인 뒤 순서**:
  1. 새 하위 명령과 승계 사건 종류를 만든다(코드, 빌드 슬롯).
  2. `master_changes.csv` → dry-run 보고(바뀌는 창·판독 차이 목록).
  3. 정민님 승인 파일로 `--apply` 한다.
  4. 팩트체크 판독(`resolve_checked`)과 기업행동 대응을 다시 대조한다.
- **이 묶음에 넣지 않은 것**:
  - 러너 870 레인의 이른 이력(부트스트랩 창만 있는 instrument)은 별도 수집 과제다.
  - 재사용 레인의 앞 보유자 창 끝 정정(Barnes 2025-01-02 → 실제 01-24 등 월 단위 근사)은 판정 원장 날짜로 다음 묶음에서 다룬다.
