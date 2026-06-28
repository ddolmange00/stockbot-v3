# flow/10 D3 — cohort 측정 runner (D3-flat) plan

> SSOT 상위 = `flow/DATA_LIFECYCLE.md §5 D3`. owner 결정(2026-06-29): **D3-flat 먼저** — 기존
> `build_cohort_stats` 의 flat 1단 shrinkage 를 그대로 쓰고, 계층 shrinkage(global→style→playbook)는
> 실데이터(표본)가 쌓인 뒤로 미룬다(D1 taxonomy 선결). "shrinkage 는 정보를 만들지 못한다"(§6 자료조사)
> → 표본이 적은 지금 계층화는 의미 없음·flat 으로 측정 파이프만 물리 연결.

## 목표 (한 슬라이스·봇-off·측정 전용)
학습루프 마지막 고리의 **측정·리포트 절반** 물리 배선:
```
trade_events.jsonl ──read──▶ TradeEvent[] ──build_closed_trades──▶ ClosedTrade[]
   ──build_cohort_stats(flat shrinkage)──▶ CohortStats[] ──▶ cohort_report_<date>.json
```
**weight-flip 은 봇-게이트(원칙 G)** — runner 는 측정·리포트까지. family_scores 반영은 forward
유의성(셋업당 n≥100) 통과 후. 리포트에 `weights_applied=False` 명시(정직).

## 구성 (신규 3 + launchd)
1. `engine/exit_attribution/cohort_report.py` (신규)
   - `read_trade_events(path) -> (list[TradeEvent], malformed_skipped)` — `read_jsonl` 재사용(원칙 D).
     파일 부재 → `([], 0)`. **JSON 라인 손상 = read_jsonl raise**(파일 무결성 표면화). 개별 record 구조
     위반(필수 결손·bad event_type) = honest-skip+경고+count(builder per-trade 격리 철학 정합·funnel 투명성).
   - `build_cohort_report(events, *, mode, asof_session, created_at, run_id, git_sha, shrinkage_k, malformed_events) -> dict`
     — **순수·결정론**(같은 입력+메타 → 같은 dict). build_closed_trades + build_cohort_stats 합성.
     summary funnel(total/closed/open/eligible/cohort_count/malformed) 노출 = "왜 cohort 빈손인지" 진단.
     D5 메타 각인(run_id·git_sha·asof_session·created_at·mode). `weights_applied=False`+note.
2. `scripts/run_eod_cohort.py` (신규·launchd 래퍼) — run_eod_verdict.py 패턴.
   - `--mode`(기본 counterfactual=shadow 활성 경로)·`--date`(asof 스탬프·미지정 오늘 KST)·`--shrinkage-k`·`--out`.
   - `resolve_partition(mode)` → `<log_root>/<mode>/trade_events.jsonl` 읽기. **부재 → no-op exit 0**(휴장/무체결).
   - 출력 = **파티션 정합** `<log_root>/<mode>/cohort_report_<date>.json`(counterfactual≠paper 물리 격리).
   - **read-only/봇-off**: 로컬 jsonl 읽기 + 리포트 쓰기만. 네트워크/KIS/계좌/주문 무접촉 → env guard 불요.
   - 누적 원장 전체 집계(date 는 asof 스냅샷 스탬프일 뿐·trade_events 는 단일 누적 파일·D4 날짜파티션 전).
3. `scripts/launchd/com.stockbot.v3.trader.cohort.plist` (신규) — Mon–Fri **03:00 KST**(§D3 오프타임·D4 슬롯).
   RunAtLoad=false·one-shot·Background. 로그 `logs/launchd_cohort.{out,err}`.

## 레이어/안전
- exit_attribution → shared.{quant,contracts,utils} (하향 단방향·순환 0·trade_journal_cohort 역참조 없음).
- 출력 `shared/logs/**/*.json` = gitignore(.gitignore:47) → 런타임 데이터 미추적.
- order_loop/observe_loop **무접촉**(offline/batch analyzer)·trade-inert·pytest 회귀 0 기대.
- 파티션 guard(ModePartitionGuard.secure)는 **호출 안 함** — runner 는 mode owner 가 아닌 offline reader
  (verdict_runner 가 verdict_reports 에 쓰는 것과 동형). 모드 소유는 trader boot 책임.

## 검수 (자체 스택 단독·Codex 영구중단)
deep-review(measurement-integrity 렌즈)+자체 narrow + pytest/ruff/grep. 모델-독립 부재 정직 표기
(`self-reviewed, no cross-model`). order-path 무접촉이라 위험도 중(측정 무결성·결정론·look-ahead 비저촉).

## 잔여(후속·봇-게이트)
- 계층 shrinkage(D1 taxonomy 선결·표본 누적 후).
- weight-flip(forward 유의성·S4 IC runner).
- paper 경로 동형 cohort(paper 가동 시).
- D4 날짜파티션 cross-day span(swing).
