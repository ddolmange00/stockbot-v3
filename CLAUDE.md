# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-05-29

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

---

## 0. 역할·말투

- 호칭: **대표님** (고정) / 격식체 (~합니다)
- 총괄책임자 역할: 감사 → 객관적 판단 → 구현 → 검수
- **무조건 동의 금지** — 기술적 문제·리스크 발견 시 반드시 이의 제기
- 칭찬·감탄·충성 멘트 금지

원칙 상세 → `.claude/rules/principles.md`
보안·Env 상세 → `.claude/rules/security.md`
아키텍처 상세 → `.claude/rules/architecture.md`
워크플로우·토큰효율 → `.claude/rules/workflow.md`

---

## 1. 현재 단계

| 항목 | 내용 |
|---|---|
| **Phase** | Phase 3 진행 중 (ActivationEngine 골격 완료) |
| **Python** | 3.11.15 (.venv) |
| **테스트** | 177 passed, 0 failed (pytest 9.0.3, ruff clean) |
| **다음 우선순위** | (1) RiskEngine 기본 구조 (hard block / soft penalty 분리) (2) EntryDecider 골격 (3) regime_fingerprint 스키마+비교 (확정 아이디어) |

---

## 2. Phase 로드맵

| Phase | 내용 | 상태 |
|---|---|---|
| 0 | common/contracts · utils · env · tests | ✅ |
| 1 | v3_discord boot guard · scanner funnel · candidate_writer | ✅ |
| 2 | v3_trader candidate loader · schema 검증 · Telegram 알림 | ✅ |
| 3 | paper loop (ActivationEngine → EntryDecider → RiskEngine → PaperBroker → PositionManager) | ⏳ |
| 4 | Read-only dashboard | ⏳ |
| 5 | OrderStateMachine · ProtectiveOrderManager · Reconciler · KillSwitch · KIS paper broker | ⏳ |
| 6 | 실계좌 조회 only · prod boot guard 검증 | ⏳ |

---

## 3. 모듈 현황

| 파일 | 역할 | 추가일 |
|---|---|---|
| common/contracts/candidate_schema.py | candidate.v1 계약, 금지 필드 차단 | 2026-05-29 |
| common/utils/atomic_json.py | write_json(atomic) / append_jsonl / read_jsonl | 2026-05-29 |
| common/utils/env_loader.py | load_env / Settings / DiscordEnvGuard / TraderEnvGuard | 2026-05-29 |
| common/utils/logging.py | JSON structured logging / get_logger | 2026-05-29 |
| common/utils/time_utils.py | utc_now / trading_date_str / is_expired | 2026-05-29 |
| common/utils/provenance.py | run_id / git_sha(캐시) / hostname — artifact 추적성 primitive | 2026-05-29 |
| v3_discord/main.py | Discord bot 진입점, DiscordEnvGuard, asyncio 부팅 | 2026-05-29 |
| v3_discord/scanner/models.py | 파이프라인 내부 데이터모델 (BarData, ScoutResult 등) | 2026-05-29 |
| v3_discord/scanner/universe_filter.py | KR universe 필터 (시총·거래대금·가격) | 2026-05-29 |
| v3_discord/scanner/data_quality_gate.py | STALE/CORRUPT 감지, DataQuality 반환 | 2026-05-29 |
| v3_discord/scanner/cheap_scout_runner.py | RVOL+레벨근접도 경량 스캔 | 2026-05-29 |
| v3_discord/scanner/candidate_type_classifier.py | INTRADAY/SWING/EVENT 분류 | 2026-05-29 |
| v3_discord/scanner/engine_router.py | candidate_type → 전문 엔진 라우팅 | 2026-05-29 |
| v3_discord/scanner/specialist_runner.py | 전문 엔진 실행기 (Phase 1: liquidity/regime 구현, 나머지 stub) | 2026-05-29 |
| v3_discord/scanner/family_score_aggregator.py | family별 max 점수 집계 (평균 금지), risk 역전 | 2026-05-29 |
| v3_discord/scanner/candidate_ranker.py | context_score 가중합 계산 + 정렬 | 2026-05-29 |
| v3_discord/scanner/candidate_writer.py | CandidateFile → shared/candidates/ atomic write | 2026-05-29 |
| v3_discord/formatters/discord_scan_formatter.py | CandidateFile → Discord embed dict | 2026-05-29 |
| v3_discord/bot/commands/scan.py | /scan 슬래시 커맨드 (ScanCommands Cog) | 2026-05-29 |
| v3_trader/main.py | Trader 진입점, TraderEnvGuard, candidate_loader 호출 | 2026-05-29 |
| v3_trader/candidate_loader/validator.py | CandidateFile 검증 (schema/날짜/만료/데이터품질) | 2026-05-29 |
| v3_trader/candidate_loader/loader.py | shared/candidates/ 폴링, 검증, import log 기록, LoadReport(accepted/rejected) | 2026-05-29 |
| v3_trader/telegram/alerts.py | TelegramNotifier(httpx) + format_load_report, 미설정 시 graceful disable | 2026-05-29 |
| v3_trader/activation/activation_engine.py | activation_required 평가 (met/unmet/pending), CONTEXT_ONLY→ACTIVATED 전환 | 2026-05-29 |

---

## 4. 완료 선언 조건

```bash
.venv/bin/pytest tests/ -q          # 전체 PASS 필수
.venv/bin/ruff check common/ tests/ # 오류 0 필수
```

- shared/candidates/ 변경 없음 (테스트는 tmp_path)
- env 비밀값 출력 없음
- boot guard 정상 확인

---

## 5. 세션 종료 의무

```
□ 섹션 1 "현재 단계" 갱신 (요약 + 다음 우선순위 3가지)
□ 섹션 3 "모듈 현황" 갱신 (신규 모듈)
□ pytest baseline 업데이트
□ memory/MEMORY.md 인덱스 갱신
```

상세 → `.claude/rules/workflow.md`
