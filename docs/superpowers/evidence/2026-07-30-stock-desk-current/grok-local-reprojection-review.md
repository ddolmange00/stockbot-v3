# Grok 독립검수 — bot-off annotation local re-projection

검수일: 2026-07-30  
모드: 읽기 전용, web/memory/subagent 비활성, env·data·`.claude/worktrees` 열람 금지

## 1차 판정

`FAIL`

- CRITICAL: stale snapshot에 동결된 `loop_running=true`를 현재 writer 증거로 믿어 bot-off에서 영구 defer
- HIGH: M 입력 시작 시점 DeskState를 refresh 시점에도 사용해 runner 시작과 TOCTOU 가능
- MEDIUM: 비표준 `--snapshot other.json`은 다른 canonical 파일을 쓴 뒤 실패
- MEDIUM: Desk package direct import 검사만으로 launcher transitive projection 능력을 충분히 설명하지 못함

## 근본 수정

- stale Surface JSON을 writer 판정에서 제거
- 모든 `export_surface_snapshot`을 동일 cross-process `flock`으로 직렬화
- local refresh는 lock을 nonblocking으로 획득하고, lock 안에서 현재 heartbeat liveness를 재검증
- runner export는 같은 lock을 blocking으로 사용
- 비표준 writable snapshot 이름은 write 전에 거부
- local projection은 network enrichment와 MarketBrief archive를 모두 비활성화
- `surface/desk/**`는 callback만 소비하고 subprocess·signal·launchd·Toss/order capability를 갖지 않음

## 수정 후 재검수

`PASS`

- stale `loop_running` 미사용: PASS
- lock 획득 후 현재 heartbeat 검사: PASS
- local nonblocking defer: PASS
- runner blocking same-lock: PASS
- 비표준 snapshot 선거부: PASS
- network/MarketBrief side effect 0: PASS
- CRITICAL/HIGH 잔여: 0건

실계좌·env·bot·launchd 변경은 수행하지 않았다.
