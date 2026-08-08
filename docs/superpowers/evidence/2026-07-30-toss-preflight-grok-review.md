# Grok 독립검수 — Toss one-shot producer preflight

검수일: 2026-07-30  
모드: 읽기 전용, 실 env·network·runner 사용 금지

## 1차 판정

`PASS`

- CRITICAL: 0
- HIGH: 0
- MEDIUM: 3
- 정상 경로의 GET-only·redaction·last-good 보존과 process boundary는 충족

발견한 MEDIUM:

1. 금지 HTTP 관측이 정상 holdings 반환 뒤 확인되면 inner sync가 snapshot/event를 먼저 commit할 수 있음.
2. failure attempt receipt 쓰기 실패가 typed `TossIsolationViolation`을 디스크 오류로 교체함.
3. secret path 검사 뒤 별도 open으로 읽는 check-then-open TOCTOU가 남음.

LOW로 malformed env의 `EnvLoadError`가 redacted JSON이 아닌 traceback이 되는 경로도 확인했다.

## 근본 수정

- `TossPositionSync`의 precommit guard를 event receipt와 snapshot 쓰기 직전에 호출하고, producer가 관측한
  method/path allowlist를 여기서 재검증한다. isolation이면 기존 snapshot과 event ledger를 변경하지 않는다.
- 네트워크 전 redacted `STARTED`, commit 직전 예상 snapshot/event identity를 담은 `COMMITTING`, 이후
  terminal attempt receipt를 atomic-write한다.
- terminal failure receipt 쓰기가 실패해도 원래 typed failure를 유지하고 `STARTED` 증거를 남긴다.
- 정상 data commit 뒤 `SUCCEEDED` finalize가 실패하면 `TossAttemptFinalizeError`와 `COMMITTING` receipt를
  남겨 snapshot/event identity로 재조정할 수 있게 한다.
- env/salt는 `lstat → O_NOFOLLOW open → fstat inode/type/mode/uid → same-fd bounded read` 후 파싱한다.
- `parse_env_text`를 추가해 보안 검증 뒤 path를 다시 열지 않는다.
- malformed env `EnvLoadError`를 main의 secret-free JSON failure로 닫는다.
- symlink/nonregular/foreign-owner secret, output symlink, 성공응답 isolation, receipt write failure,
  malformed env와 commit-finalize failure 회귀를 추가했다.

## 수정 후 재검수

`PASS`

- CRITICAL: 0
- HIGH: 0
- MEDIUM: 0
- M1/M2/M3와 EnvLoadError 경로 모두 `CLOSED`
- 정상 token POST + accounts/holdings GET, redaction, receipt-before-snapshot crash recovery와 process boundary에
  새 회귀 없음
- 실 env·네트워크·자동매매 활성화 없이 오프라인 테스트만 실행

`CONTRACT_READY`는 secret/output local contract만 의미하며 실제 OAuth·등록 IP·holdings readiness를
입증하지 않는다. 실제 제한 probe는 대표님 별도 승인 전 실행하지 않는다.
