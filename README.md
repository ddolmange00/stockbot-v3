# STOCKBOT V3

국장(KOSPI/KOSDAQ)과 미장을 한 자본으로 굴리는 개인용 자동 스윙 매매 봇. 매일 자동으로 스캔해 후보를 뽑고,
시나리오를 세우고, 자리에 오면 진입하고, 포지션을 관리하고, 결과를 측정해 매주 회고한다.

## 문서 지도 (루트 6개 · 항상 현재 사실만)

| 파일 | 내용 | 갱신 규칙 |
|---|---|---|
| `README.md` | 무엇인가 · 실행 · 상태 · 명령어 | 사실이 바뀌면 즉시 |
| `ARCHITECTURE.md` | 파이프라인 한 페이지 · 프로세스 · 경계 · 데이터 계층 | 구조가 바뀌면 |
| `STRATEGY.md` | 매매 전략 정본(스캔·시나리오·진입·사다리·사이징·관리·데이터·측정·일과·회고) | 전략 연구 5단 절차로만 |
| `DEVELOPMENT.md` | 작업 규칙 · 검증 명령 · 문서 규칙 | 규칙이 바뀌면 |
| `PLAN.md` | 열린 작업만. 닫히면 줄을 지우고 `CHANGELOG.md` 로 옮긴다 | 매 작업 |
| `CHANGELOG.md` | 날짜순 완료 기록 한 줄씩 | 매 커밋 |

패키지마다 `README.md` 1개(현재 구현 사실만). 역사 기록은 git 이력이 담당하며 문서에 남기지 않는다.
에이전트 지침 = `AGENTS.md`(공통) · `CLAUDE.md`(Claude 전용) · `.claude/rules/`.

## 상태

- 모드: **Shadow**(반사실 체결, 실주문 0). 실주문 경로는 `ENABLE_TRADING` + `CONFIRM_LIVE_TRADING` 이중 게이트로 잠겨 있다.
- 브로커: 시세·주문 계약은 KIS(paper). 토스증권은 계좌·보유 **조회 전용**(주문 능력 0).
- 진행 커서: `aibrain/state/STATUS.md`(단일 SSOT) → `CLAUDE.md` §2 에 자동 미러.

## 실행

Windows 저장소 Python = `.venv/Scripts/python.exe`(3.12). macOS/Linux 는 `.venv/bin/python`.

```bash
# 봇(단일 trade 러너: 스캔 + 시나리오 + 진입 + 관리 + 측정 + 표면 export)
.venv/Scripts/python.exe scripts/restart_bot.py start          # start | stop [name] | restart | status | sweep
# 데스크(대시보드 :9101 + 분석 워커, 러너는 포함하지 않음 — 데스크 화면의 ON 토글이 러너를 켠다)
.venv/Scripts/python.exe scripts/ops/stock_desk.py --ensure
# 토스 보유 조회 폴러(GET 전용)
.venv/Scripts/python.exe scripts/ops/toss_position_poller.py
```

env 는 `env/trade.env`(러너) · `env/discord.env`(표면) · `env/toss-readonly.env`(토스 조회) 를 명시 경로로만 읽는다.
값은 어떤 문서·로그에도 적지 않는다.

## 주요 명령어

```bash
.venv/Scripts/python.exe -m pytest tests/ -q                      # 전체 테스트(짧은 basetemp 필요, DEVELOPMENT.md)
.venv/Scripts/python.exe -m ruff check stockbot/ tests/ scripts/
python scripts/aibrain/validate_state.py                          # aibrain 상태 무결성
python scripts/aibrain/sync_claude_cursor.py --check              # STATUS ↔ CLAUDE.md 커서 일치
.venv/Scripts/python.exe scripts/run_daily_digest.py               # EOD 다이제스트
.venv/Scripts/python.exe scripts/replay_candidates.py              # 후보 리플레이
```

## 코드 지도

단일 패키지 `stockbot/` — 폴더 순서 = 매매 흐름 순서:
`shared`(기저 계약·유틸·KIS 읽기 스택) → `market_data`(봉·품질·피처) · `structure`(레벨) · `markets/{kr,us}`(시장별 소스·검색식·비용·달력·세션)
→ `strategies`(엔진·매트릭스·랭킹) → `scenario`(계획·큐) → `entry` · `position` · `risk` → `execution`(주문·OSM·shadow 체결) · `portfolio`(원장·자본)
→ `learning`(측정·회고) · `analysis`(종목분석·데스크 생산자) · `surface/{dashboard,discord,telegram}`(무키 표면) → `app`(러너·루프·스케줄러).
`integrations/toss`(조회 전용 격리 어댑터) · `scripts/`(운영·프로브·EOD 배치) · `tests/` · `data/{state,ledger,learning,observe,inbox}`(경로 SSOT = `stockbot/shared/paths.py`).
상세는 `ARCHITECTURE.md`.
