---
description: Track2 측정 루프 실행(verdict_runner over-filter + tag_verdict per-tag lift) — net-of-cost·표본하한 해석가드. 인자=선택적 날짜/파일
---

measure-then-weight 의 측정 절반을 돈다. **CLI SSOT 는 코드** — 실행 전 `--help` 로 현재 시그니처를 확인하라(추정금지 자기적용. 아래는 2026-06-08 확정값).

## 대상
$ARGUMENTS (비어 있으면 오늘 KST 거래일)

## A. over-filter verdict (거른 종목의 사후 효용)
```
.venv/bin/python -m trade.learn.measurement.reject_tracker.verdict_runner \
    --reject-file shared/reject_records/KR_<date>.jsonl \
    --infer-git-sha --out shared/verdict_reports/KR_eod_<date>.json
```
- 휴장/주말이면 reject 파일 부재 → run_eod_verdict.py 래퍼가 no-op. 수동은 위 직접 호출.
- `--reject-file` required. 옵션(`--help` 확인): `--selection-policy`·`--market`·`--git-sha`/`--infer-git-sha`·`--out`·`--log-json`.

## B. per-tag forward lift (소프트 태그별 edge)
```
.venv/bin/python -m trade.learn.measurement.reject_tracker.tag_verdict \
    --candidates-file shared/candidates/KR_*_<date>.json \
    --env-file env/discord.env [--git-sha <sha>] --out shared/verdict_reports/KR_tag_<date>.json
```
- `--candidates-file`(nargs+, required) · `--env-file`(required, KRX 인증) · `--market`(기본 KR) · `--git-sha` · `--out` · `--log-json` (L338-349 확정).

## 해석 가드 (맹신 금지 — 측정 정직성)
- **KRX 인증 필수**: by_ticker forward 는 KRX 로그인게이트 → `--env-file` 없으면 전부 UNKNOWN(과거 "keyless naver" 가정이 실측서 뒤집힘). env 의 KRX_ID/KRX_PW 확인.
- **시간게이트**: premarket 코호트만 EOD(`created_at_utc < 09:00 KST`). 장중/on-demand 혼입은 look-ahead.
- **net-of-cost**: lift/missed 판정은 `engine/shared/quant` cost_model(KR 왕복비용) 적용값으로 읽어라(gross 5.2% → net 4.89% 류 강등이 정상). T1 multiple_testing per-tag p/q-value·significant.
- **표본하한**: n 극소 → lift 는 **방향만**(CLOSE_STRONG 양/CLOSE_WEAK 음 류). significant 단정은 며칠 누적 후(원칙 G). calibration 전 가중 부여 금지.
- 산출물 `shared/verdict_reports/`(gitignore). 가중 승격(family_scores 부여)은 **주인님 승인**(measure-then-weight·APPROVAL) — 이 커맨드는 측정 표면화까지만.

## 보고
significant 태그 / over-filter MISSED율 vs universe baseline / accepted hit율 을 심각도·방향과 함께. "리포트=측정, 승격≠측정" 명시.
