# S7 결과 — 구조 청산·D5 영속 일원화·재기준선 (캠페인 최종 스테이지)

> 검수 = safety-auditor **MERGE-OK**(불변식 6/6 PASS·S0/S1 0) + lead ground-truth 대조.
> verdict = `self-reviewed, no cross-model` — 전 변경이 경로 소스 치환·shim 삭제·가드 신설로
> order-path **로직 diff 0**(발주 게이트·kill_switch·risk 무접촉을 auditor가 hunk 단위 확인).
> Grok 예약 조건(로직 변경·라이브 점화) 미해당. 장중 실관측 = 평일 게이트(아래 잔여 1).

## 산출 (W1·W2·W3 + lead)

1. **W1 — v3_trader/ 완전 소멸**: shim 8파일 삭제·프로덕션 4 import 직결(trade.shared.kis)·테스트
   24파일 repath·죽은 dotted docstring 정정(실측 경로 교정 5건 포함). 구 네임스페이스(engine/
   v3_discord/out_*/v3_trader) **실행성 참조 0**.
2. **W2 — 2중 영속 루트 해소(D5 완결)**: 구 shared/ 13(+improvement 14번째 발견분) →
   `data/{state,ledger,learning,observe}` 물리 이동(193파일·전후 일치·병합 충돌 0). 경로 SSOT =
   trade/shared/paths.py(리졸버 13 신설·개별 아티팩트 env 키 신설 금지). **legacy SHARED_* env =
   부팅 fail-loud**(`reject_legacy_shared_dirs` — 러너·runtime main·scan CLI·discord 표면 4점.
   alias 호환층 금지: env pin이 구 경로를 유지하는 조용한 이원화 차단). .gitignore·env example·
   conftest 재작성.
3. **W3 — 거취 집행**: ①DiscordEnvGuard **폐기**(KIS 실사용 8스크립트=trade.env+TraderEnvGuard·
   로컬/KRX 전용 6=무가드 명시 — 파일별 KIS 사용 근거 분류표로 판정) ②scan CLI에 러너 heartbeat
   신선 감지 차단(+--force·손상 타임스탬프=보수 차단[MISSING≠UNREADABLE 동형]) — **cross-process
   큐레이션 레이스(S6 잔여 2) 구조 마감** ③launchd scan plist 3종 폐기(러너 _SCAN_SLOTS 5슬롯이
   byte-parity 흡수 실증·EOD 4종[digest/verdict/cohort/retention]은 미흡수라 유지) ④provenance
   `_GENERATOR`="trade.infra.scan_runner"(generator는 조인/필터 키 아님 확인 후 집행) ⑤dead 키
   (CANDIDATE_*)·고아 env example(scanner.prod) 제거.
4. **lead — 스캔 quote 자격증명 수렴(W3 적발 S2의 근본수정)**: `build_quote_client`가
   **KIS_QUOTE_\* split 우선**(from_trader_quote_settings — 트레이드 tick과 동일 소스·계좌 필드
   구조적 부재) → 폴백 from_quote_settings(계좌 있는 env는 fail-loud). 러너 in-process 스캔이
   trade.env(CANO)에서 KIS soft 신호 omit·INTRADAY fail-loud 하던 **선재 잠복 결함**(S4 이월)을
   재가동 전 제거. 회귀 테스트 2 + trade.env.example 안내 등재.
5. **lead — 문서 세계관 현행화**: `.claude/rules/architecture.md` 재작성(단일 러너+무키 표면+
   data/ 4계층+포지션 관리 원칙 owner 2026-07-07 정정 반영)·security.md 정합.
6. **safety-auditor closeout 3건 집행**: restart_bot scan env DISCORD→TRADE ·
   aibrain protected_paths/훅 fallback = data/state·data/observe/candidates(kill_switch 편집 보호
   복구) · PROFILE.yaml checks 현행화(거버넌스 pre-flight ✅ 재확인).

## 검증 (실행·인용)

- `.venv/bin/pytest tests/` → **9875 passed / 2 skipped(선재 pyarrow) / 0 failed · exit 0**
- `.venv/bin/ruff check trade/ surface/ dashboard/ tests/ scripts/` → All checks passed!
- `grep DiscordEnvGuard` → 0 · 실행성 `v3_trader|SHARED_|"shared/"` → 0 · shared/ 디렉터리 소멸
- `validate_state.py` → ✅ 불변식 OK · import smoke(runner·scan_runner·surface·dashboard) OK
- safety-auditor: kill/arm/heartbeat/order-state **시맨틱 byte-동형**·발주 게이트 diff 0·
  quote-split 안전방향(주문 능력 신규 개방 경로 없음)·경로 분기 잔존 0

## 잔여 → 귀속

1. **장중 실관측(shadow 재가동 검증)** — 주말이라 불가. 닫힘 = **평일 재가동 절차**(restart_bot
   start → _SCAN_SLOTS 실동작·표면 export·heartbeat 관측. 기존 점화 게이트 4항[TR_ID probe 등]과
   병행). 재가동 시 fail-loud 예상 지점 2개는 의도된 안내: ①실 env에 SHARED_* 잔존 시 가드
   메시지 ②discord.env에 KIS 키 잔존 시 SurfaceEnvGuard.
2. **validate_state 경로 현행화(PATH_IMPACT + evidence whitelist `shared/verdict_reports`)** —
   기존 **owner 승인 게이트**(S1 이월)에 합류. evidence 미인정은 fail-loud로 표면화.
3. **KIS_QUOTE_* 실키 설정** — 스캔 KIS 신호(fundamentals/credit/status/intraday)는 실 trade.env에
   KIS_QUOTE_* 4키 설정 후 활성(미설정 = soft omit·intraday fail-loud). 닫힘 = **재가동 절차**
   (env example 안내 등재 완료·owner 1회 설정).
4. **설치 launchd 정리**(~/Library의 dormant 구 plist) — 시스템 설정 = 세션 무접촉. 닫힘 =
   **owner 재가동 시** repo scripts/launchd 기준 재설치(scan 3종은 설치 불요).
5. **DiscordEnvGuard 명칭 소멸에 따른 문서 잔재**(비실행 서술 ~37건) — 역사 서술로 보존 판정.
   닫힘 = 없음(의도적 보존 — 도리 B는 실행성 잔존 0이 기준).
