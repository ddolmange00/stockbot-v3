---
type: handoff
from: 중앙 관제(control) 세션 — SB-4 무결점 검수 1차 (2026-09-02)
to: STOCKBOT V3 작업 세션
---

# SB-4 검수 진행을 위한 요청 + 정정 대상 4건

중앙 관제가 shadow 배선 전 무결점 검수(SB-4) 1차를 마쳤습니다. 전략 단일정본·kill switch 배선은
건전합니다. 요청·정정 사항:

1. **검수 대상 고정**: 미커밋 135엔트리(+11,511줄, 미추적 프로덕션 코드 6개 포함). 편한 시점에
   커밋해 주시면 그 커밋을 SB-4 기준으로 고정합니다.
2. **README 문구 3건 정정** (flow_V2/infra/README.md:89 계열): ①"order client import 없음"(참)과
   "order-path import 없음"(거짓 — observe_loop.py:107-116이 trade.execute 5모듈 import, 전부
   판정·시뮬용)을 분리 ②shadow는 KIS read-only 키 보유 명시 ③runner.py:988 지연 import로 정적
   도달성 존재 명시.
3. **improvement_loop.py:904 도움말의 죽은 경로** `shared/improvement/` → `data/learning/improvement`
   정정(S7-W2에서 폐지된 루트를 안내 중).
4. **kill 파일 경로 split-brain 봉쇄**: DATA_STATE_DIR(러너)·DASHBOARD_STATE_DIR(대시보드) 둘 다
   미설정+cwd 상대라 cwd 다르면 서로 다른 kill 파일을 봅니다. env/trade.env에 절대경로 명시 또는
   KILL_SWITCH_PATH 고정 권고(order_loop.py:7499가 경고를 이미 준비해 둔 자리).

참고 실측: data/state/entry_pause.json 이 active=true(2026-08-09 운영자 OFF)로 남아 있습니다 —
shadow 재점화 시 이걸 판정하지 않으면 "배선했는데 진입 0"으로 오판됩니다. 작업원장은
C:/Users/ddolm/orca/control/tasks/stockbot-v3.jsonl (중앙 소유).

---
# [추가 2026-09-02] 2차 적대검수 결과 — 배선 전 필수 4건

검수 기준 스냅샷: HEAD=df623bc0 · worktree-fp=153f87323421b431. lead 실코드 대조 완료.
전체 findings: MAJOR 4 · MINOR 5 · NIT 2. 측정 산출 0 판정 = "돌려도 죽는 결함"이 아니라
"이 호스트에서 안 돌림"(스케줄러가 macOS launchd 절대경로 /Users/ljm/... — Windows 발화 불가).

**배선 전 반드시:**
1. [MAJOR] historical_replay.py:304-379 — replay 산출이 라이브와 같은 파일명으로
   data/observe/candidates 에 덮어쓸 수 있음(가드 부재 — 형제 scan_orchestration.py:568 엔 있음).
   동일 leak guard 이식. 오타 1회로 replay 후보가 shadow 시나리오 큐에 유입되는 경로.
2. [MAJOR] manage_resim_replay.py:248-254 — 코호트 0건이 mean_net_r=0.0 등 실수 지표로 위장돼
   COMPLETED 영수증 + 대시보드 노출("측정 불가"→"무효 엣지 0R" 둔갑). 현 데이터로 100% 재현
   (forward 20일 미경과). n==0 이면 통계 None + status NO_EVIDENCE 로.
3. [MAJOR] historical_replay.py 독스트링 "LIVE scanner funnel" — 실제는 provider 25종 미주입
   축소 펀넬. 수급·공시·펀더 태그 정의상 0건이라 DSR/PBO 승격 증거가 라이브 전략 증거가 아님.
   라벨 정직화 + improvement 승격 기록에 "축소 펀넬" 스탬프.
4. [MAJOR] /api/shadow 소비자 0 (dashboard/app.py:1157) — shadow 측정 표면 영구 미렌더.
   desk.html 실렌더 또는 라우트 제거 + atlas.html:270 배선도 정정.

배선 후 무방(티켓): reader unreadable↔offline 축약 · created_at_utc 에 KST 오프셋 ·
shared/improvement 죽은 경로 3곳 · broker qty 0 날조(KIS 실응답 확정 후) · _pfFetch r.ok 미검사.
참고: /api/control/* 무인증은 127.0.0.1 바인딩이라 원격 도달 불가 — 로컬 권한 문제로만 기록.
