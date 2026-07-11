# S7 — 구조 청산·재기준선·shadow 재가동 검증 (계약 — 얇게)

> 근거 = 착수 조사(v3_trader 8shim·소비자 4+24 / shared 13디렉터리 실사용 지도 / 이월 10건 / launchd 실태:
> 활성 4[digest·cohort·boot·retention]·scan 3종 dormant+러너 _SCAN_SLOTS 흡수 실증). MASTER §5 S7 행 집행.

목표: 구 구조 잔존 0(도리 B) — ①v3_trader/ 삭제 ②**2중 영속 루트 해소**(shared/ 13종 → data/ 4계층·경로
SSOT=paths.py 1개) ③CLI·plist·provenance 거취 ④전체 재기준선. 장중 실관측(shadow 재가동)은 평일 게이트.

## W1 — v3_trader shim 청산 (coder·진행 중)
프로덕션 4 import 직결·테스트 24 repath·shim 8 삭제·죽은 dotted docstring 정정·Makefile/CLAUDE 정합.

## W2 — D5 영속 일원화 (경로 매핑 lead 확정)

| 구 shared/ | 신 data/ (paths.py 계층 정의 준거) |
|---|---|
| state (kill_switch·heartbeat·order state·scan_markers·token cache) | **data/state** |
| logs (trade_events·counterfactual·entry_decisions·alerts — append-only 원장성) | **data/ledger** |
| candidates | **data/observe/candidates** |
| reject_records · factor_snapshots · first5m_volume · dashboard_cache | **data/observe/**{동명} |
| watchlist_thesis · measurement_* 4종 · verdict_reports | **data/learning/**{동명} |

- paths.py = 전 경로 resolver(기본값 산재 금지·env 키는 `DATA_ROOT`+계층 override만).
- **legacy `SHARED_*` env 키 감지 = 부팅 fail-loud**(가드에 마이그레이션 메시지 — alias 호환층 금지:
  env pin이 구 경로를 계속 쓰면 물리 이동이 무효화되는 조용한 이원화. 실 env는 못 읽으므로[비밀 규율]
  fail-loud가 유일한 정직 경로. 봇 off·재기동=owner 수동이라 안전).
- 물리 이동 = 봇 미가동 확인(완료) 후 `git mv` 아닌 fs `mv`(데이터는 gitignore·.gitkeep 3개만 git).
- .gitignore 재작성·conftest fixture 경로·env example 3종 신 키 재작성.
- 소비자 재배선 ~20파일(order_loop·observe_loop·live_boot·runner·scan_runner·dashboard·surface_export·
  surface/discord/main·ops 기본값·run_retention/run_eod_*·conftest). **경로 기본값만·로직 무접촉.**

## W3 — 거취 판정 집행 (lead 판정 확정)
1. **launchd scan plist 3종 폐기**(repo) — 러너 _SCAN_SLOTS(premarket/orb0906/intraday1·2/measurement)
   byte-parity 흡수 실증. 유지 = boot·digest·verdict·cohort·retention(EOD 스크립트 미흡수)·discord.bot.
   설치본(~/Library/LaunchAgents)은 시스템 설정 = 무접촉(owner 안내만 — dormant라 무해).
2. **scan_runner CLI env 재귀속**: discord.env(무키화됨) → trade.env + TraderEnvGuard. + **러너 heartbeat
   신선 감지 시 CLI 거부**(fail-loud "러너 가동 중 — /scan refresh 사용") = cross-process 큐레이션 레이스
   (S6 잔여 2) 구조적 마감.
3. **provenance `_GENERATOR` 리네임**: "v3_discord.scanner"→"trade.infra.scan_runner"(사멸명 잔존 0).
   측정 join은 run_id/date/symbol 키(generator 비키) 확인 후 집행·구 아티팩트는 구 라벨 유지(역사 정직).
4. `.claude/rules/architecture.md` 재작성(구 2-프로세스 세계관 → 단일 러너+무키 표면) — lead 직접.

## 검증 게이트
전체 pytest 0 failed·ruff clean·import smoke·`grep v3_trader|shared/` 실행성 참조 0·재기준선 수치 박제.
safety-auditor 1기(경로 이동이 kill_switch·state 영속 인접) + 좁은 재검. 장중 실관측 = 평일 이월.

## 경계
실 env 파일 무접촉(fail-loud 가드가 안내)·data/ 실데이터 내용 무접촉(이동만)·발주 게이트·kill_switch
로직 무접촉·설치 launchd 무접촉.
