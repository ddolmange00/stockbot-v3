# Grok 독립검수 — Toss MANUAL_EXTERNAL 최신 슬라이스

검수일: 2026-07-30  
모드: 읽기 전용, web/memory/subagent 비활성, env·data·`.claude/worktrees` 열람 금지

## 범위

- 격리 producer: `scripts/sync_toss_positions.py`
- credential-free projection: `scripts/refresh_stock_desk.py`
- Toss GET-only client와 snapshot sync
- external broker snapshot·annotation·PositionReview
- Surface external lane과 Desk MANUAL_EXTERNAL 상세
- 관련 process-boundary·producer·projection·TUI 테스트

## 독립 판정

`PASS` — CRITICAL 0, HIGH 0.

확인된 경계:

- accounts/holdings GET-only와 endpoint allowlist
- runner·execute·risk·manage·surface에 Toss credential/client capability 미유입
- 원계좌번호 HMAC pseudonym과 오류·receipt redaction
- 실패 sync에서 last-good snapshot 보존과 stale gate
- MANUAL_EXTERNAL/ADVISORY_ONLY 고정, 원 시나리오·진입/손절/목표 미합성

## 지적과 lead 재검증

| 등급 | 지적 | lead 재현 | 근본 수정 |
|---|---|---|---|
| LOW | annotation history 손상이 정상 `UNATTRIBUTED`처럼 보임 | 실패 테스트로 재현 | lane `annotation_status=BROKEN`, row `ANNOTATION_STORE_BROKEN`, `REVIEW/BLOCKED` 투영 |
| LOW | unauthorized HTTP 관측의 `RuntimeError`가 CLI 정형 catch 밖 | 실패 테스트로 재현 | typed `TossIsolationViolation`, 실패 receipt 유지, secret 없는 JSON 종료 |

검수 중 별도로 의심한 argparse 중복 실행은 출력 구간 중첩 착시였고 단일 parse 회귀 테스트가 통과했다.
존재하지 않는 결함이므로 코드 변경하지 않았다.

## 검증

- 관련 8개 테스트 파일 전체 통과
- 변경 파일 Ruff 통과
- `git diff --check` 통과

실 OAuth·holdings 호출, env 변경, 스케줄 설치, 봇 기동은 수행하지 않았다.
