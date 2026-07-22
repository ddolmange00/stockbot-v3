"""D5 경로 SSOT — data/ 4계층 crash-only 루트 아래 전 영속 경로(파일/디렉토리).

신 영속 경로(파일/디렉토리)를 추가할 때는 **여기서만** 정의한다. research §1-4가 확인한 통점 =
"data/learning/watchlist_thesis" 같은 리터럴이 6개 진입점에 산재해 재발했다는 것. 이 모듈이 그 SSOT다.
S7-W2(D5)에서 구 ``shared/`` 13디렉토리를 data/ 4계층으로 일원화하며 개별 아티팩트 리터럴을 전부
여기의 리졸버로 흡수했다(구 ``SHARED_*`` env 키는 부팅 fail-loud — env_loader.reject_legacy_shared_dirs).

env 오버라이드 관례: 이 모듈은 **기본 상대경로 상수 + 조립 함수**만 제공하고, env 오버라이드는
호출자(러너)가 ``settings.get(LAYER_KEY, DEFAULT_CONST)`` 로 **계층 루트만** 적용한다(``DATA_STATE_DIR``·
``DATA_LEDGER_DIR``·``DATA_LEARNING_DIR``·``DATA_OBSERVE_DIR``). 개별 아티팩트 env 키는 신설하지 않는다
(산재 재발 방지) — 서브디렉토리 이름은 이 모듈의 리졸버가 소유한다. observe/strategy 모듈이 ``os.environ``
을 직접 읽지 않게 하기 위함(파일-기반 env_loader 규율).
"""
from __future__ import annotations

from pathlib import Path
from typing import Protocol

__all__ = [
    "CANDIDATES_DIRNAME",
    "CONTROL_REQUESTS_DIRNAME",
    "DASHBOARD_CACHE_DIRNAME",
    "DATA_LEARNING_DIR",
    "DATA_LEDGER_DIR",
    "DATA_OBSERVE_DIR",
    "DATA_ROOT",
    "DATA_STATE_DIR",
    "ENTRY_DENY_LOG_FILENAME",
    "ENTRY_PAUSE_FILENAME",
    "EOD_REVIEW_DIRNAME",
    "FACTOR_SNAPSHOTS_DIRNAME",
    "FIRST5M_VOLUME_DIRNAME",
    "IMPROVEMENT_DIRNAME",
    "INTAKE_SUMMARY_FILENAME",
    "KIS_SECTOR_MASTER_FILENAME",
    "KIS_SECTOR_NAMES_FILENAME",
    "MARKET_CONTEXT_FALLBACK_FILENAME",
    "MARKS_FILENAME",
    "MEASUREMENT_CANDIDATES_DIRNAME",
    "MEASUREMENT_FACTOR_SNAPSHOTS_DIRNAME",
    "MEASUREMENT_REJECT_RECORDS_DIRNAME",
    "MEASUREMENT_WATCHLIST_THESIS_DIRNAME",
    "REJECT_RECORDS_DIRNAME",
    "SCAN_MARKERS_DIRNAME",
    "SCAN_REQUESTS_DIRNAME",
    "SCENARIO_QUEUE_FILENAME",
    "SECTOR_RS_SNAPSHOT_FILENAME_TMPL",
    "SURFACE_SNAPSHOT_FILENAME",
    "VERDICT_REPORTS_DIRNAME",
    "WATCHLIST_REQUESTS_DIRNAME",
    "WATCHLIST_STATE_FILENAME",
    "WATCHLIST_THESIS_DIRNAME",
    "WATCH_MARKS_FILENAME",
    "candidates_dir",
    "control_requests_dir",
    "dashboard_cache_dir",
    "entry_deny_log_path",
    "entry_pause_path",
    "eod_review_dir",
    "factor_snapshots_dir",
    "first5m_volume_dir",
    "improvement_dir",
    "index_history_cache_path",
    "intake_summary_path",
    "kis_sector_master_cache_path",
    "kis_sector_names_cache_path",
    "krx_supply_short_cache_dir",
    "market_context_fallback_path",
    "market_ohlcv_cache_dir",
    "marks_path",
    "measurement_candidates_dir",
    "measurement_factor_snapshots_dir",
    "measurement_reject_records_dir",
    "measurement_watchlist_thesis_dir",
    "reject_records_dir",
    "resolve_state_dir",
    "scan_markers_dir",
    "scan_requests_dir",
    "scenario_queue_path",
    "sector_rs_snapshot_path",
    "surface_snapshot_path",
    "verdict_reports_dir",
    "watch_marks_path",
    "watchlist_path",
    "watchlist_requests_dir",
    "watchlist_thesis_dir",
]

# data/ 4계층 crash-only 루트 (MASTER §4 D5). 상대경로 기본값 — 절대화는 호출자 cwd/설정 소관.
DATA_ROOT = "data"
DATA_STATE_DIR = "data/state"        # 시나리오 큐·워치리스트·북 (재기동 복구용 내부 영속)
DATA_LEDGER_DIR = "data/ledger"      # 체결·포지션·realized 원장
DATA_LEARNING_DIR = "data/learning"  # thesis·측정·forward 학습 저널
DATA_OBSERVE_DIR = "data/observe"    # 스캔 산출·reject·factor 관측

WATCHLIST_STATE_FILENAME = "watchlist.json"
# 진입 전 시나리오 큐(crash-only 내부 영속). candidate 파일경계(shared/candidates/*.json)를 대체하는
# in-process 큐의 백킹 스토어 — S4 시나리오 큐(trade/entry/scenario_queue.py)가 SSOT. 프로세스 경계가
# 아니라 러너 재기동 복구용 내부 상태이므로 data/state/ 아래.
SCENARIO_QUEUE_FILENAME = "scenario_queue.json"
# 라이브 시세 마크맵(symbol→{price,at}). observe 루프가 매 패스 영속(fail-soft), surface_export 가 읽어
# 시나리오/워치리스트 행에 current_price 조인 → 대시보드 표시. 봇 off 시 stale/부재 = 정직한 blank(원칙 A·D).
MARKS_FILENAME = "marks.json"

# S6-A(D4) 운영표면 export 스냅샷. 러너가 durable 소스(워치리스트·시나리오 큐·포지션/성과·후보)에서
# 주기적으로 1개 JSON 을 export 하고, 운영표면(대시보드/discord/telegram)이 이 파일만 직독한다 — 코어
# 미기동(봇 off)에도 렌더. observe 산출 계층(data/observe/)에 두어 스캔 관측물과 동거(crypto
# crypto_dashboard_state 패턴 = 코어가 주기 스냅샷 1개 export → 웹앱은 그 파일만 read).
SURFACE_SNAPSHOT_FILENAME = "surface_snapshot.json"

# 섹터 RS 스냅샷(대시보드 섹터 우세 보드). 스캐너가 매 스캔 이미 계산하고 버리던 per-sector RS 맵
# (trade/shared/quant/sector_rs.py)을 producer-측에서 영속 — 표면은 읽기만(재계산 0). surface_snapshot 동거.
# 파일명은 market 네임스페이스(검수 L1 — KR/US 스캔이 같은 observe 루트를 쓸 때 last-writer-wins 차단).
SECTOR_RS_SNAPSHOT_FILENAME_TMPL = "sector_rs_snapshot_{market}.json"

# W6-S4 후보→시나리오 전환 요약(scenario_intake_summary.v1). scenario_intake 가 매 스캔 산출하던 전환
# 퍼널(후보 수·시나리오 적재 수·skip 사유 분포·entry2 소스 분포)을 로그로만 emit 하던 것을 durable 로도
# 영속 — surface_export 가 읽어 대시보드 전환 퍼널에 투영(관측 전용·trade-inert). surface_snapshot 동거.
INTAKE_SUMMARY_FILENAME = "scenario_intake_summary.json"
WATCH_MARKS_FILENAME = "watch_marks.json"

# W5-L2 armed-but-denied 진입 원장(entry_deny.jsonl). EntryAction.BLOCK/REJECT(진입 게이트가 would_trigger
# 후보를 거절)를 mode 파티션 log_dir(order=data/ledger/<mode>·shadow=counterfactual — risk_score.jsonl·
# reconcile 형제)에 append_dated_jsonl 로 일단위 영속한다. 파일명만 SSOT(base_dir 는 이미 해소된 파티션을
# 호출자가 전달 — risk_score/reconcile 형제 관례). trade/learn/deny_ledger 가 소비.
ENTRY_DENY_LOG_FILENAME = "entry_deny.jsonl"

# S6-B2 표면→코어 요청 마커 디렉토리(파일 경계). keyless 운영표면(discord)은 KIS 키가 없어 스캔/워치
# 큐레이션을 직접 실행할 수 없다 → 요청을 이 디렉토리에 JSON 마커로 write 하고, 트레이드 러너가
# fail-soft 로 drain 해 집행한다("러너/스캔 실행은 trade 소관"). data/state/ 아래(러너 소유 내부 상태).
WATCHLIST_REQUESTS_DIRNAME = "watchlist_requests"
SCAN_REQUESTS_DIRNAME = "scan_requests"
# 조작 레이어 B(2026-07-19): 대시보드 조작 요청 마커(집행형 — manual_exit 등). kill/pause 는 마커가
# 아니라 운영자 상태 파일 직접 write(kill_switch.json·entry_pause.json — 즉시성·러너 재시작 무관).
CONTROL_REQUESTS_DIRNAME = "control_requests"
# 운영자 진입 일시정지 상태 파일(계약·fail-safe 리더 = trade/risk/kill_switch.py read_pause_active).
ENTRY_PAUSE_FILENAME = "entry_pause.json"

# S6-B2 on-demand 스캔 완료 마커 디렉토리(러너 in-process 스케줄러가 slot-per-day .done 를 찍어
# 재기동 시 같은 슬롯을 재실행하지 않음). data/state/ 아래(러너 소유 내부 상태).
SCAN_MARKERS_DIRNAME = "scan_markers"

# ── data/observe/ 서브디렉토리 (스캔 산출·관측물) ──────────────────────────────
CANDIDATES_DIRNAME = "candidates"                # candidate.v1 파일(스캔 상위 후보·표면 export 소스)
REJECT_RECORDS_DIRNAME = "reject_records"        # 거래 코호트 reject jsonl(forward-IC substrate)
FACTOR_SNAPSHOTS_DIRNAME = "factor_snapshots"    # 거래 코호트 per-factor 스냅샷 jsonl
FIRST5M_VOLUME_DIRNAME = "first5m_volume"        # 첫5분 거래량 원장(RVOL warm-up)
DASHBOARD_CACHE_DIRNAME = "dashboard_cache"      # 대시보드 런타임 캐시(ticker 한글명 등)
MARKET_OHLCV_CACHE_DIRNAME = "market_ohlcv_history"  # per-date 전시장 OHLCV 캐시(RS/factor 백엔드)
KRX_SUPPLY_SHORT_CACHE_DIRNAME = "krx_supply_short"  # per-date·per-symbol KRX 일별 수급 캐시
KIS_SECTOR_MASTER_FILENAME = "kis_sector_master.json"  # SH-8.15 종목→업종코드(KIS 마스터·일 캐시)
KIS_SECTOR_NAMES_FILENAME = "kis_sector_names.json"    # SH-8.15 업종코드→한글명(KIS TR 스윕·일 캐시)

# ── data/learning/ 서브디렉토리 (thesis·측정·forward 학습) ─────────────────────
WATCHLIST_THESIS_DIRNAME = "watchlist_thesis"                        # durable 워치리스트 thesis 층(스캐너-private)
MEASUREMENT_CANDIDATES_DIRNAME = "measurement_candidates"           # 측정 코호트 candidate(거래 코호트와 분리)
MEASUREMENT_REJECT_RECORDS_DIRNAME = "measurement_reject_records"   # 측정 코호트 reject jsonl
MEASUREMENT_FACTOR_SNAPSHOTS_DIRNAME = "measurement_factor_snapshots"  # 측정 코호트 factor 스냅샷
MEASUREMENT_WATCHLIST_THESIS_DIRNAME = "measurement_watchlist_thesis"  # 측정 코호트 thesis 층
VERDICT_REPORTS_DIRNAME = "verdict_reports"                        # EOD forward-measurement 리포트(over-filter/tag-lift)
IMPROVEMENT_DIRNAME = "improvement"                                # improvement_loop promotion 기록(DSR/PBO 캘리브 증거)
EOD_REVIEW_DIRNAME = "eod_review"                                  # SH-8.3 장마감 로컬 LLM 매매 회고 브리핑(dated)


class _SettingsGet(Protocol):
    """duck-type: ``settings.get(key, default)`` — Settings 구체 타입에 layer 의존하지 않기 위한 최소 계약."""

    def get(self, key: str, default: str | None = ...) -> str | None: ...


def resolve_state_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_STATE_DIR`` 오버라이드를 계층 루트 :data:`DATA_STATE_DIR` 로 해석(SSOT 헬퍼).

    ``settings.get("DATA_STATE_DIR", DATA_STATE_DIR)`` 이 **빈문자열**(env 에 ``DATA_STATE_DIR=`` 설정)을
    돌려주면 일부 호출부는 ``or DATA_STATE_DIR`` 폴백으로 기본 복원, 일부는 그대로 ``Path("")``(=cwd) 로
    해석해 split-brain(서로 다른 state 루트)이 났다. 이 헬퍼가 그 해석을 한 곳에 모은다 — 빈문자/None →
    기본 :data:`DATA_STATE_DIR`. 반환은 :class:`Path`(경로 조립 함수들이 ``str | Path`` 를 받으므로 호환).
    """
    return Path(settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR)


def resolve_observe_dir(settings: _SettingsGet) -> Path:
    """env ``DATA_OBSERVE_DIR`` 오버라이드를 계층 루트 :data:`DATA_OBSERVE_DIR` 로 해석(SSOT 헬퍼).

    :func:`resolve_state_dir` 와 동일 계약 — 빈문자/None → 기본 상수(cwd-상대 ``Path("")`` split-brain
    차단). O-1(2026-07-19): 표면 스냅샷의 writer(surface_export)·shadow reader(observe main)·live
    reader(order main) 세 소비처가 각자 env 를 재해석하다 live 만 모듈 상수를 읽는 파리티 드리프트가
    났다 — env 해석은 이 함수가 유일 지점이며 소비처는 리터럴 재해석하지 않는다.
    """
    return Path(settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR) or DATA_OBSERVE_DIR)


def _under(root: str | Path | None, default_const: str, subdir: str) -> Path:
    """계층 루트(env 오버라이드된 값 또는 기본 상수) 아래 고정 서브디렉토리 경로를 조립.

    ``root`` 미지정 시 ``default_const`` 를 기본 계층 루트로 쓴다. 서브디렉토리 이름은 이 모듈이
    소유하므로(SSOT) 호출자가 리터럴을 들고 다니지 않는다.
    """
    base = Path(root) if root is not None else Path(default_const)
    return base / subdir


def scan_markers_dir(state_dir: str | Path | None = None) -> Path:
    """스캔 완료 마커 디렉토리(러너 스케줄러 slot-per-day .done). state_dir 미지정 시 기본."""
    return _under(state_dir, DATA_STATE_DIR, SCAN_MARKERS_DIRNAME)


def candidates_dir(observe_dir: str | Path | None = None) -> Path:
    """스캔 candidate.v1 산출 디렉토리(``data/observe/candidates``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, CANDIDATES_DIRNAME)


def reject_records_dir(observe_dir: str | Path | None = None) -> Path:
    """거래 코호트 reject jsonl 디렉토리(``data/observe/reject_records``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, REJECT_RECORDS_DIRNAME)


def entry_deny_log_path(base_dir: str | Path) -> Path:
    """W5-L2 armed-but-denied 진입 원장 base 경로(``<base_dir>/entry_deny.jsonl``).

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order 러너=data/ledger/<mode>·shadow=counterfactual) —
    risk_score.jsonl·reconcile 형제 위치라 파티션 firewall 을 그대로 승계한다(계층 루트를 이 함수가 다시
    풀지 않음). ``append_dated_jsonl`` 이 이 base 를 일자 파티션(entry_deny-<date>.jsonl)으로 라우팅한다."""
    return Path(base_dir) / ENTRY_DENY_LOG_FILENAME


def factor_snapshots_dir(observe_dir: str | Path | None = None) -> Path:
    """거래 코호트 factor 스냅샷 디렉토리(``data/observe/factor_snapshots``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, FACTOR_SNAPSHOTS_DIRNAME)


def first5m_volume_dir(observe_dir: str | Path | None = None) -> Path:
    """첫5분 거래량 원장 디렉토리(``data/observe/first5m_volume``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, FIRST5M_VOLUME_DIRNAME)


def dashboard_cache_dir(observe_dir: str | Path | None = None) -> Path:
    """대시보드 런타임 캐시 디렉토리(``data/observe/dashboard_cache``). observe_dir 미지정 시 기본."""
    return _under(observe_dir, DATA_OBSERVE_DIR, DASHBOARD_CACHE_DIRNAME)


def watchlist_thesis_dir(learning_dir: str | Path | None = None) -> Path:
    """durable 워치리스트 thesis 디렉토리(``data/learning/watchlist_thesis``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, WATCHLIST_THESIS_DIRNAME)


def measurement_candidates_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 candidate 디렉토리(``data/learning/measurement_candidates``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_CANDIDATES_DIRNAME)


def measurement_reject_records_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 reject 디렉토리(``data/learning/measurement_reject_records``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_REJECT_RECORDS_DIRNAME)


def measurement_factor_snapshots_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 factor 스냅샷 디렉토리(``data/learning/measurement_factor_snapshots``). 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_FACTOR_SNAPSHOTS_DIRNAME)


def measurement_watchlist_thesis_dir(learning_dir: str | Path | None = None) -> Path:
    """측정 코호트 thesis 디렉토리(``data/learning/measurement_watchlist_thesis``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, MEASUREMENT_WATCHLIST_THESIS_DIRNAME)


def verdict_reports_dir(learning_dir: str | Path | None = None) -> Path:
    """EOD forward-measurement 리포트 디렉토리(``data/learning/verdict_reports``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, VERDICT_REPORTS_DIRNAME)


def improvement_dir(learning_dir: str | Path | None = None) -> Path:
    """improvement_loop promotion 기록 디렉토리(``data/learning/improvement``). learning_dir 미지정 시 기본."""
    return _under(learning_dir, DATA_LEARNING_DIR, IMPROVEMENT_DIRNAME)


def eod_review_dir(learning_dir: str | Path | None = None) -> Path:
    """SH-8.3 장마감 로컬 LLM 매매 회고 브리핑 디렉토리(``data/learning/eod_review``).

    ``verdict_reports_dir``/``improvement_dir`` 동형 규약(dated EOD 아티팩트 계열). learning_dir
    미지정 시 기본.
    """
    return _under(learning_dir, DATA_LEARNING_DIR, EOD_REVIEW_DIRNAME)


def scenario_queue_path(state_dir: str | Path | None = None) -> Path:
    """시나리오 큐 영속 파일 경로.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본. 러너는 env 오버라이드된 state dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉·:func:`watchlist_path` 동형).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / SCENARIO_QUEUE_FILENAME


def index_history_cache_path(market: str = "KOSPI", state_dir: str | Path | None = None) -> Path:
    """regime 백필 지수 history 캐시 경로(I4·재기동 복구용 time-series·market 별 파일).

    KRX OpenAPI 지수 264봉 warmup 을 1회화(디스크 캐시·증분). ``state_dir`` 미지정 시 기본.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / f"{market.lower()}_index_history.json"


# SH-8.9: 스캔-비의존 시장 레짐 폴백. market_context(코스피/코스닥 trend/vol/composite)의 유일
# producer(build_market_context)는 스캔 경로 안에서만 호출돼, 스캔이 안 돈 동안(재기동 직후·장전·
# 야간) 대시보드 "오늘의 판"이 계산 가능한데도 빈칸이었다(index_history_cache_path 캐시에 264봉
# 이상 이미 있어도 아무도 계산을 안 시킴). 이 파일 = 그 캐시만으로 계산한 MarketContext 산출물
# (후보 파일과 독립 — 후보 파일에 market_context 가 있으면 그쪽이 항상 우선).
MARKET_CONTEXT_FALLBACK_FILENAME = "market_context_fallback.json"


def market_context_fallback_path(state_dir: str | Path | None = None) -> Path:
    """SH-8.9 시장 레짐 폴백 영속 경로. ``state_dir`` 미지정 시 기본(:func:`index_history_cache_path`
    동형 규약 — 같은 캐시 계열이라 같은 루트에 둔다)."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKET_CONTEXT_FALLBACK_FILENAME


def market_ohlcv_cache_dir(state_dir: str | Path | None = None) -> Path:
    """per-date 전시장 OHLCV 스냅샷 캐시 디렉터리(RS/factor per-symbol history 백엔드).

    날짜별 파일(``{market}_{YYYYMMDD}.json`` = {ticker: [o,h,l,c,v]}) — 완료 거래일당 1 벌크
    fetch 를 1회화(증분·재기동 복구). index_history_cache_path 동형(지수→전시장 확장). warmup 은
    별도 CLI(bulk backfill), 런타임 스캔은 신규 날짜만 증분. ``state_dir`` 미지정 시 기본.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKET_OHLCV_CACHE_DIRNAME


def krx_supply_short_cache_dir(state_dir: str | Path | None = None) -> Path:
    """KRX 수급·공매도 일 캐시 공통 루트(하위 provider별 per-date 파일)."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KRX_SUPPLY_SHORT_CACHE_DIRNAME


def kis_sector_master_cache_path(state_dir: str | Path | None = None) -> Path:
    """SH-8.15 종목→업종코드 마스터 캐시 경로(KIS ``*_code.mst`` 파싱 결과·일 단위 갱신).

    마스터 원본은 로그인·API 콜 없는 정적 zip 다운로드라 rate-limit 과 무관하다. 캐시는 매 스캔
    재다운로드를 막고, 다운로드 실패 시 **마지막 성공본을 그 취득 시각(``fetched_at_utc``) 그대로**
    쓰기 위한 것이다(값과 as-of 는 항상 함께 — 신선도를 날조하지 않는다).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KIS_SECTOR_MASTER_FILENAME


def kis_sector_names_cache_path(state_dir: str | Path | None = None) -> Path:
    """SH-8.15 업종코드→한글명 캐시 경로(KIS ``FHPUP02140000`` 스윕 결과·일 단위 갱신).

    스윕은 인증 콜(앱키 rate-limit 을 가동 중 러너와 공유)이라 매 스캔 반복하지 않는다 — 업종
    분류 체계는 거의 안 바뀌므로 하루 1회면 충분하고, 실패 시 마지막 성공본으로 강등한다.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / KIS_SECTOR_NAMES_FILENAME


def watchlist_path(state_dir: str | Path | None = None) -> Path:
    """워치리스트 큐레이션 영속 파일 경로.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본. 러너는 env 오버라이드된 state dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_STATE_FILENAME


def watchlist_requests_dir(state_dir: str | Path | None = None) -> Path:
    """수동 워치리스트 등록/제거 요청 마커 디렉토리(표면 write → 러너 consume). state_dir 미지정 시 기본."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_REQUESTS_DIRNAME


def marks_path(state_dir: str | Path | None = None) -> Path:
    """라이브 시세 마크맵(symbol→{price,at}) 영속 경로. observe 루프 write → surface_export read.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본(watchlist_path 동형·테스트 tmp 격리).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / MARKS_FILENAME


def scan_requests_dir(state_dir: str | Path | None = None) -> Path:
    """on-demand 라이브 스캔 요청 마커 디렉토리(표면 write → 러너 consume). state_dir 미지정 시 기본."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / SCAN_REQUESTS_DIRNAME


def control_requests_dir(state_dir: str | Path | None = None) -> Path:
    """조작 요청 마커 디렉토리(대시보드 write → 러너 consume — 집행형 요청: manual_exit 등).

    조작 레이어 B(2026-07-19). kill/pause 는 여기가 아니라 상태 파일 직접 write(즉시성) —
    이 디렉토리는 코어 검증·집행이 필요한 요청형만 담는다(scan_requests_dir 동형 규약).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / CONTROL_REQUESTS_DIRNAME


def entry_pause_path(state_dir: str | Path | None = None) -> Path:
    """운영자 진입 일시정지 상태 파일 경로(kill_switch.json 형제 — 공유 state root).

    대시보드가 write({"active": bool, "reason", "at"}), 러너 진입 게이트가 fail-safe read
    (trade/risk/kill_switch.py read_pause_active — 손상 = paused 보수). EXIT/관리 무접촉.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / ENTRY_PAUSE_FILENAME


def surface_snapshot_path(observe_dir: str | Path | None = None) -> Path:
    """운영표면 export 스냅샷 파일 경로(S6-A/D4).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본. 러너는 env 오버라이드된 observe dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉·:func:`watchlist_path` 동형).
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / SURFACE_SNAPSHOT_FILENAME


def intake_summary_path(observe_dir: str | Path | None = None) -> Path:
    """후보→시나리오 전환 요약 durable 파일 경로(W6-S4·:func:`surface_snapshot_path` 동형 규약).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본. 러너는 env 오버라이드된 observe dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉).
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / INTAKE_SUMMARY_FILENAME


def watch_marks_path(observe_dir: str | Path | None = None) -> Path:
    """워치리스트 EOD 종가 마크 파일 경로(감시 품질 슬라이스 — :func:`intake_summary_path` 동형 규약).

    스캔 큐레이션 훅이 universe bulk 에서 조인해 write(추가 API 콜 0) → surface_export 가
    워치리스트 행 current_price 폴백으로 read. ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR`.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / WATCH_MARKS_FILENAME


def sector_rs_snapshot_path(
    observe_dir: str | Path | None = None, *, market: str = "KR"
) -> Path:
    """섹터 RS 스냅샷 파일 경로(sector_rs.v1 — :func:`surface_snapshot_path` 동형 규약).

    market 별 파일 분리(검수 L1 사전 해소): US 스캔이 sector RS 를 갖게 돼도(U4+) KR 보드를
    덮어쓰지 않는다 — producer/consumer 가 같은 market 인자로 대칭 해석.
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / SECTOR_RS_SNAPSHOT_FILENAME_TMPL.format(market=market)
