# V2 폴더 삭제 실행 런북 — 잔여 게이트 통과 순서 (Monday 실행)

> SSOT: 미이식 인벤토리 = `07_completeness_audit.md`(전수 감사, CORE 알고리즘 0 미이식). 이 문서 =
> **V2 폴더를 실제로 삭제 가능한 상태로 만드는 정확한 실행 순서**(전부 월요일 장 개장 + attended +
> owner 승인 게이트). 애프터아워 자율로는 불가능하므로 알고리즘 이식 세션이 여기까지 준비해 둔다.
> 각 단계는 **검증 게이트**를 통과해야 다음으로 진행. ⛔ 금지: rm -rf · git reset --hard · git clean -fd.

## 전제 (이미 완료, audit-verified)
- 모든 PURE V2 알고리즘 V3 이식 완료(신호 13종·측정 인프라·리스크 수학·자가발전 루프). `07_*` 참조.
- 데이터경로 전수 probe(KIS 재무/DART/호가/BOK ECOS/미시구조). 가용분 이식, 비가용분 게이트.
- 2455 passed · ruff clean · 거버넌스(validate/manifest/sync) green.

## 단계 0 — 장중 데이터 게이트 (월요일 장 개장 09:00 KST 이후)
frgnmem(FHKST644400C0)·VI(FHPST01390000)는 애프터아워 rt_cd=0이나 output empty. 장중 probe 필요:
```
.venv/bin/python -m scripts.probe_kis_microstructure   # 장중 재실행 → frgnmem/VI output 필드 실측
```
- **검증 게이트**: rt_cd=0 + output rows 비어있지 않음 → 필드명 확정(원칙 A).
- 가용 시: factor/credit/broker 동형으로 순수 신호+provider+enrichment 이식(family={}, Codex /codex-quant).
  불가용 시: VKOSPI 선례처럼 게이트 확정·문서화(이식 안 함, V2 삭제 차단 아님=보조신호).

## 단계 1 — attended 셰이크아웃 (T5, 월요일 10:00 KST, 사람 입회 필수)
SSOT=`docs/shakeout_runbook.md`. 현재 order-path(Phase5: OSM·ProtectiveOrderManager·Reconciler·
KillSwitch·KIS paper broker)를 **AS-IS로** 라이브 검증(변경 전 검증=order-path를 먼저 안정 확인).
```
# env MAX_POSITIONS=2 + ENABLE_TRADING=true → /codex-safety → observe 재확인 →
# order_loop --enable-live-indicators --max-ticks 20 → 사후 ENABLE_TRADING=false 롤백
```
- **검증 게이트**: auth OK·reconcile clean·주문경로 정상·비밀 미노출·kill switch 동작. /codex-safety GO.
- ⚠️ 이 단계가 order-path를 검증한 **후에야** 단계 2(order-path 변경) 가능(shakeout-first 규율).

## 단계 2 — order-path 리스크 룰 라이브 배선 (post-shakeout, /codex-safety 필수)
이식된 순수 리스크 수학(chandelier·drawdown_throttle, `common/quant/{chandelier,risk_metrics}.py`)을
v3_trader 청산/사이징 경로에 배선. **먼저 backtest ExitRule 비교(이미 가능)로 chandelier vs fixed-R
edge 측정 → 우월 확인 후** 라이브 stop_manager에 opt-in 배선(default 보존, 점진 활성).
- reentry_guard·portfolio_correlation도 이 단계에서 라이브 consumer 배선(현재 SKIP=dangling 회피).
- **검증 게이트**: /codex-safety + /codex-redteam GO. 기존 동작 회귀 0. 클램프 재보호 불변식 유지.

## 단계 3 — 자가발전 루프 운영 활성 (owner 승인 — guard가 scripts/launchd/ 차단)
improvement_loop·verdict·replay를 launchd 야간 스케줄로 활성(owner가 plist 승인):
```
# scripts/launchd/ 에 plist 추가는 guard_protected_paths APPROVAL 필요(owner 명시 승인)
.venv/bin/python -m v3_discord.scanner.reject_tracker.improvement_loop --env-file env/discord.env --last-n-days 20
```
- **검증 게이트**: 첫 라이브 run이 held-out 모드로 promotion record 생성(small-T=insufficient 정직).
  누적될수록 promotion 후보 출현 → owner가 trial-contract freeze 후 calibration 결정(measure-then-weight).

## 단계 4 — BOK 매크로 regime 통합 (post-shakeout, 선택)
BOK ECOS(키 정상)로 매크로 regime을 trader activation regime(kospi_trend_ok 옆)에 배선.
per-candidate 태그 금지(측정무용). 단계 1·2 후 activation 변경이 안전한 시점에.

## 단계 5 — 동시 트랙(web/ 섀도우 대시보드) 완료 확인
다른 세션이 dashboard/shadow_reader·scan_reader 진행 중. 그 트랙 커밋 완료 + 테스트 green 확인.

## 단계 6 — V2 폴더 삭제 최종 검증 (모든 게이트 통과 후)
```
# 1) 재확인: 07_completeness_audit.md 의 미이식 0 + 단계0-5 게이트 전부 PASS
# 2) V2를 read-only 보존(삭제 전): git tag 또는 별도 백업 브랜치로 V2 스냅샷 보존(폐기 금지)
# 3) .venv/bin/pytest tests/ -q (전체 PASS) + ruff clean + 거버넌스 green 재확인
# 4) owner 최종 승인 하에 V2 폴더 제거(rm 금지 — owner가 직접/백업 후)
```
- **최종 게이트**: 위 1-3 PASS + owner 승인. V3가 V2의 모든 CORE 알고리즘 + 운영 능력 보유 확인 후에만.

---
**요약**: 알고리즘 이식은 완료. V2 실삭제까지 남은 것은 **월요일 장중 데이터(0) → attended 셰이크아웃(1)
→ order-path 배선(2) → 자가발전 활성(3) → BOK(4) → 동시트랙(5) → 최종검증(6)**, 전부 사람·시각·승인
게이트. 이 순서를 지키면 V2 폴더를 안전하게 삭제 가능한 상태에 도달한다.
