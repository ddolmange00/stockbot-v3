# 구현계획 — boundary/candidate_writer (← scanner/pipeline/candidate_writer)

> Stage 05 boundary(WRITE). shared/candidates/*.json atomic write·계약 경계. engine/boundary 패키지 신설.
> 자료조사: 코드분석. **2-커밋 분리**: ①byte-identical 이동 ②§5b-C count 수정(반환계약 변경·focused).

## 대상
`candidate_writer.py`(292줄): CandidateWriterError·write_candidate_file·_to_candidate_item. 계약: action/buy/sell 금지·
symbol/rank/scores 허용·per-candidate quarantine(whitelist 위반→그 후보만 skip+backfill)·atomic write_json.
내부 import: engine.ranking.{thesis_classifier,thesis_store}·engine.shared.*(이미 engine)·v3_discord.scanner.models
(RankedCandidate·과도기 backward ref). 소비처 2: scan_orchestrator:69·test. order-path 아님.

## ① 이동(byte-identical·커밋 1)
1. engine/boundary/__init__.py 신설(mkdir -p+__init__ 선생성 후 git mv).
2. `git mv v3_discord/scanner/pipeline/candidate_writer.py engine/boundary/candidate_writer.py`.
3. 재배선 `v3_discord.scanner.pipeline.candidate_writer` → `engine.boundary.candidate_writer`(dot+패키지+슬래시).
4. 로직 변경 0. scanner.models 과도기 유지.

## ② §5b-C 수정(커밋 2·focused)
- 증상: ScanReport.candidate_count·reject accepted_count = min(len(ranked),top_n) 사전계산 vs writer 실제 written
  count(len(items)·quarantine∧thin-ranked 시 적음). 근본: writer가 path만 반환.
- 수정: write_candidate_file이 written_count 반환(CandidateWriteResult 또는 (path,count)). orchestrator 배선
  (ScanReport.candidate_count=실 count). reject 블록(write 前)은 reorder 안전성 분석 후 결정(안전하면 실 count, 아니면
  ScanReport만 수정+잔여 note). 회귀테스트: quarantine∧thin-ranked → written < min(len,top_n) 재현.

## 검증
각 커밋: pytest 4329 회귀 0(②는 +N 신규)+ruff+import smoke. Codex: ①이동 순수성 ②count 수정 정확성(원칙 D·계약).

## 완료 (Stage 05 · 2 커밋)
- **커밋 1 이동**(`9d2c0f9`): candidate_writer R100 byte-identical → engine/boundary(패키지 신설)·소비처 2 재배선·4329.
- **커밋 2 §5b-C fix**: write_candidate_file → `CandidateWriteResult(path, written_count)` 반환·orchestrator
  candidate_count=written_count(파일 기록 수 truthful). 회귀테스트 2·_write_path 어댑터·**baseline 4331**(+2).
- Codex 검수(xhigh): A/B clean(written_count==파일수·path 전 소비처 보존·호출부 전수). **C 지적 채택**(맹신 금지 ①사실=
  verdict_runner:364 "실제 채택 수 일치" 확인·내 "reorder 불가" 오판 정정[market_breadth:404<write:430→reject를 write 後 재배치 feasible]):
  reject accepted_count/RANK_QUOTA(ranked[top_n:])도 실제 written set 기준이어야=measure-integrity 재설계 →
  **§5b-C2 분리**(deferred·writer accepted_symbols 노출 필요·focused/owner). candidate_count 수정 유지+주석 정정.
- ⇒ §5b-C(candidate_count) ✅ 해소 · §5b-C2(reject-side) deferred.

## 다음
06 activation(candidate_loader 등) → engine/activation. §5b-C2는 measure-integrity 슬라이스(owner/focused).
