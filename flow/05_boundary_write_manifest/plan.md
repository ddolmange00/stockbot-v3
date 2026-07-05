# Stage 05_boundary_write_manifest — engine/boundary

> 발굴↔실행 경계(WRITE). RankedCandidate[] → `shared/candidates/*.json`(atomic·import 0).
> 관통 계약·불변식 = `flow/system_flow_map.md`(SSOT §2 stage 05 = ✅ atomic·provenance·quarantine · ◻ manifest/PIT).
> 이 문서 = stage 세부·구현현황. research/ 없음(자료조사 = 코드분석).

## ① 역할·입출력 계약

- **입력**: RankedCandidate[](04) → **출력**: `shared/candidates/*.json`. order-path 아님.
- **후보 파일 계약**(security.md): 매수신호 아님(감시 후보 계약서). 금지 필드 = action/buy/sell/order_side/
  trade_eligible/entry_signal/buy_signal(`_FORBIDDEN_FIELDS`). 허용 = symbol/rank/scores/key_levels/
  allowed_playbooks/activation_required/risk_flags. 저장 = atomic write_json.
- **per-candidate quarantine**: whitelist 위반 시 그 후보만 skip + 다음 후보 backfill.

## ② 현구현 파일 매핑 (구 `v3_discord/scanner/pipeline/candidate_writer` → 현행)

| 항목 | 위치 |
|---|---|
| writer | `engine/boundary/candidate_writer.py`(292줄): CandidateWriterError·write_candidate_file·_to_candidate_item·`CandidateWriteResult`(:40) |
| _FORBIDDEN_FIELDS | `engine/shared/contracts/candidate_schema.py:158` |
| 소비처 | `engine/discovery/orchestration/scan_orchestrator.py`(write_result 배선 :502,:521) · test |
| 내부 import | engine.ranking.{thesis_classifier,thesis_store}·engine.shared.*·v3_discord.scanner.models(RankedCandidate·과도기) |

## ③ 구현 현황 (Stage 05 · 2 커밋)

- **커밋 1 이동**(`9d2c0f9`): candidate_writer R100 byte-identical → engine/boundary(패키지 신설)·소비처 2 재배선. pytest 4329.
- **커밋 2 §5b-C fix**: write_candidate_file → `CandidateWriteResult(path, written_count)` 반환·orchestrator
  `candidate_count=written_count`(파일 기록 수 truthful, `:521`). 회귀테스트 2(quarantine ∧ thin-ranked →
  written < min(len,top_n) 재현)·_write_path 어댑터. **baseline 4331**(+2).
- 검수: 당시 Codex xhigh(이후 ⛔중단) A/B clean(written_count==파일수·path 전 소비처 보존). C 지적 채택 →
  §5b-C2 분리(아래 ⑤). ⇒ §5b-C(candidate_count) ✅ 해소.

## ④ 잔여 작업·owner 결정 대기

- **§5b-C2 reject-side count**(deferred·measure-integrity·focused/owner): reject 블록의 accepted_count/RANK_QUOTA
  (`ranked[top_n:]`)도 실제 written set 기준이어야 함. 필요 = writer가 accepted_symbols 노출 + reject를 write **후**로
  재배치(market_breadth:404 < write:430 → feasible). 반환계약 변경이라 focused 슬라이스로 분리.
- **manifest/PIT cutoff_ts 헤더**(◻ 목표형): asof_session·cutoff_ts·code_sha 없이 time orchestration "닫힘"
  선언 금지(§5 불변식 6). 현재 후보 파일 provenance는 있으나 manifest/PIT 헤더는 잔여.

## ⑤ 감사 findings 귀속 (2026-07-05)

- **F11 라이브 reject 판정 EOD-only 오염 basis**(S2·11 plan 원등록·05 인접) 및 **reject accepted_count pre-write
  추정**(S3): `scan_orchestrator.py:381 accepted_count = min(len(ranked), top_n)`는 **write 전 사전계산** —
  quarantine ∧ backfill 시 실제 written set과 어긋나 hit_rate/RANK_QUOTA 왜곡. **근본 = writer가 accepted_symbols
  미노출**(코드 주석 `:376-381`에 §5b-C2로 등록됨). candidate_count(파일 기록 수)는 해소됨·reject-side는 deferred.

## ⑥ 불변식·latent coupling

- **불변식**: atomic write(`engine/shared/utils/atomic_json.py`)·`_FORBIDDEN_FIELDS` 강제(매수신호 유출 차단)·
  provenance 각인(run_id 추적)·per-candidate quarantine(전체 스캔 사망 금지).
- **latent coupling**: candidate_count(파일 기록 수)와 reject accepted_count(사전추정)의 **basis 이원화** —
  writer accepted_symbols 노출로 단일 소스화 전까지 hit_rate 측정치가 quarantine 조건에서 왜곡(측정정합 잠복).
