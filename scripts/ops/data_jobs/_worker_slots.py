"""Slot rules the data jobs still need from the retired analysis worker (owner requests).

Moved verbatim from ``scripts/ops/stock_analysis_worker.py`` when the worker was deleted (STR-25 S1,
2026-10-03): the owner-request settlement and its three producers (``owner_requests`` job). The US
scan slot table and artifact checks went with the ``us_scan`` job (STR-25 S4); the AAII / SPDR terms
producers went with their collectors (lead 2026-10-18, ``_RETIRED_OWNER_REQUEST_KINDS``), leaving the
short-balance producer; the US symbol-master hold producer (``SYMBOL_MASTER_GATE_HOLD``, lead 2026-10-18) mirrors
the Rust ``stock-surface owner-requests`` one.
:func:`_common.load_worker_slots` loads this file; nothing here starts a thread, opens a lock or
holds a trading credential.
"""
from __future__ import annotations

import json
import sys
import time
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

from stockbot.markets.kr.sources.krx_short_balance_inbox import (
    STATE_UNSUPPORTED,
    build_short_balance_provider,
)
from stockbot.shared.paths import (
    resolve_desk_ledger_dir,
    resolve_desk_state_dir,
    resolve_observe_dir,
)
from stockbot.shared.utils.env_loader import Settings, load_env
from stockbot.shared.utils.time_utils import utc_now
from stockbot.surface.owner_requests import (
    SEVERITY_ACTION,
    OwnerRequest,
    record_owner_requests,
)

_REPO = Path(__file__).resolve().parents[3]


def _settings() -> Settings:
    """데스크와 **같은** env 해석(.env 있으면 로드, 없으면 기본값). 대시보드 main() 과 동일 규약."""
    env_path = _REPO / ".env"
    if env_path.exists():
        return load_env(env_path)
    return Settings({}, source="<defaults>")


def worker_dirs() -> tuple[Path, Path, Path]:
    """(state, observe, ledger) — **데스크가 쓰는 것과 같은 env 키**로 해소(CR-9).

    데스크(``dashboard.app.main``)는 ``DASHBOARD_STATE_DIR``/``DASHBOARD_LOG_DIR`` 을 읽고 워커가
    기본 상수만 보면, 오버라이드 환경에서 데스크가 쓴 job 을 워커가 못 찾고(요청 영구 PENDING)
    워커가 쓴 목표를 데스크가 못 읽는다. 해석기를 ``trade.shared.paths`` 한 자리에 두고 양쪽이
    그것만 부른다(계약 테스트가 두 경로의 동일성을 잠근다).

    observe 만 ``DATA_OBSERVE_DIR`` 인 이유: 편입 근거로 읽는 CompanyAnalysis 의 **writer** 가
    ``scripts/ops/data_jobs/company_analysis.py``(``resolve_observe_dir`` → Rust 조립기)라 그 키를 따라가야 같은 파일을 본다.
    """
    settings = _settings()
    return (
        resolve_desk_state_dir(settings),
        resolve_observe_dir(settings),
        resolve_desk_ledger_dir(settings),
    )


# ── owner 요청 채널(봇이 못 하고 사람만 할 수 있는 일) ─────────────────────────────
# 생산자는 **이미 영속된 판정만 읽는다**(네트워크 0 · 재계산 0). 각 축은 자기 try 로 감싸고,
# 예외가 난 축은 evaluated 집합에서 빠져 열린 요청이 조용히 해소되지 않는다(미판정 ≠ 해소).
#: 매 틱 부르되 실제 판정은 이 간격으로만 다시 한다. 요청은 하루 단위로 바뀌는 사실이라 1.5초
#: 틱마다 원장 디렉토리·스탬프를 훑을 이유가 없고, 그렇다고 하루 1회로 묶으면 CSV 를 넣은 owner 가
#: "사라졌나"를 몇 시간 뒤에나 확인하게 된다.
_OWNER_REQUEST_MIN_INTERVAL_S = 60.0
_owner_request_last_run: float = 0.0
# 텔레그램 전송 콜러블. **``main()`` 이 부팅 때 1회 조립**하고 슬롯은 소비만 한다 —
# None 이면 알림 채널 없이 원장·데스크 카드로만 전달된다(요청이 사라지지는 않는다).
_owner_request_notifier: Callable[[str], object] | None = None
_OWNER_REQUEST_MDC_SHORT_BALANCE = "KRX_MDC_SHORT_BALANCE_RECOLLECT"
#: 생산자 없이 매 회차 "판정됨 · 발화 없음"으로 세는 퇴역 kind — 열린 옛 요청이 다음 회차에 해소된다
#: (생산자만 빼면 미판정 축이라 데스크에 영영 열려 있다). 리드 2026-10-18: 약관이 우리 자동 이용을
#: 명시적으로 허락하지 않는 상용 원천은 뺀다(docs/research/2026-10-18-source-terms-addendum.md C9 AAII ·
#: C10 SPDR) — 수집기 · 수집 게이트 · 약관 확인 요청이 함께 빠졌다. 저장된 자료는 그대로 둔다(owner 결정).
_RETIRED_OWNER_REQUEST_KINDS = ("AAII_SENTIMENT_TERMS", "SPDR_SECTOR_HOLDINGS_TERMS")
_OWNER_REQUEST_SYMBOL_MASTER_GATE_HOLD = "SYMBOL_MASTER_GATE_HOLD"
#: 미장 종목 마스터 상시 실행(``stock-migrate symbols us-daily --standing``)의 보류 표지 — ``archive_us_identity --out``
#: (``<state>/us_identity/archive``) 아래 ``nasdaqtrader.hold.json``(``nasdaqtrader_hold.v1``).
_HOLD_MARKER = ("us_identity", "archive", "nasdaqtrader.hold.json")
_HOLD_SCHEMA = "nasdaqtrader_hold.v1"
_HOLD_SOURCE = "stock-migrate symbols us-daily --standing"


def _owner_request_short_balance(now: datetime) -> OwnerRequest | None:
    """공매도 순보유잔고(KRX MDC) 재수집 요청. 원장이 LIVE 면 ``None``(= 해소).

    소스가 로그인 세션 화면이라 봇이 직접 받지 못한다 — 판정은 provider 의 신선도 계약
    (``KrxShortBalanceProvider.freshness``, LIVE ≤ 3 거래일) 하나만 쓰고 여기서 임계를 다시 세지
    않는다. 원장 파일은 열지 않는다(디렉토리 목록만).
    """
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    trading_date = now.astimezone(ZoneInfo("Asia/Seoul")).date().strftime("%Y%m%d")
    fresh = build_short_balance_provider(state_dir).freshness(trading_date)
    if fresh.is_live:
        return None
    missing = fresh.state == STATE_UNSUPPORTED
    return OwnerRequest(
        kind=_OWNER_REQUEST_MDC_SHORT_BALANCE,
        title="공매도 순보유잔고 CSV 재수집(KRX MDC 로그인 세션)",
        reason=(
            "공매도 순보유잔고 원장이 비어 있습니다 — 이 축은 수집 전까지 무신호입니다."
            if missing else
            f"마지막 공표일 {fresh.last_published_for}"
            + (f"({fresh.session_gap} 거래일 전)" if fresh.session_gap is not None else "")
            + " — 신선도 계약(3 거래일)을 넘겨 판단 소비가 멈췄습니다."
        ),
        how_to=(
            "크롬에서 KRX 정보데이터시스템 로그인 세션을 연 채 [33001] 개별종목 공매도 순보유잔고 "
            "화면을 연다(공표는 T+2 지연이 정상이다).",
            "KOSPI·KOSDAQ 을 각각 CSV 로 내려받는다(무세션 조회는 HTTP 400 LOGOUT 이라 로그인이 필수다).",
            "받은 파일을 data/inbox/krx_mdc/short_balance/<KOSPI|KOSDAQ>_<공표일 YYYYMMDD>.csv "
            "이름으로 둔다(날짜 = 파일 안의 조회일자).",
            "다음 워커 틱이 자동으로 임포트한다 — 별도 명령은 없고, 이 요청이 사라지는 것이 완료 신호다.",
            "여러 날짜를 한 번에 되받을 때는 lead 가 같은 MDC 페이지에서 window.__ingest([날짜…]) 로 "
            "루프백 수신기에 밀어 넣는다(2026-09-06 482파일 실적).",
        ),
        severity=SEVERITY_ACTION,
        source="stockbot.markets.kr.sources.krx_short_balance_inbox",
        evidence={
            "state": fresh.state,
            "last_published_for": fresh.last_published_for,
            "session_gap": fresh.session_gap,
            "checked_for_trading_date": trading_date,
            "freshness_reason": fresh.reason,
        },
    )


def _owner_request_symbol_master_hold(_now: datetime) -> OwnerRequest | None:
    """미장 종목 마스터 하루가 관문에서 보류됨(리드 2026-10-18) — 보류 표지가 있는 동안 발화, 없어지면 ``None``(= 해소).

    표지는 상시 실행이 그날 ``GATE_HOLD`` 보고서보다 먼저 쓰고, 그날이 반영되면 지운다. 표지가 있는 동안
    ``archive_us_identity`` 는 그날 거래소 목록 사본을 지키고 새 날은 판정 없이 건너뛴다(``DIRECTORY_COPY_HELD``) —
    owner 가 공시 근거 CSV 로 일회 반영해야 풀린다. 날짜마다 한 행(``kind:<날짜>``). 읽히지 않는 표지도 발화한다
    (``kind:unreadable`` — 보관은 그쪽에서도 사본을 지킨다). Rust ``owner_requests::symbol_master_hold`` 와 같은 문장.
    """
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    path = Path(state_dir).joinpath(*_HOLD_MARKER)
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return None
    except OSError as exc:
        return _unreadable_hold(path, type(exc).__name__)
    try:
        doc = json.loads(raw)
    except ValueError:
        doc = None
    if not isinstance(doc, dict) or doc.get("schema") != _HOLD_SCHEMA:
        doc = {}
    day = doc.get("date_et") if isinstance(doc.get("date_et"), str) else ""
    try:
        datetime.strptime(day, "%Y-%m-%d")
    except ValueError:
        return _unreadable_hold(path, "not nasdaqtrader_hold.v1 with a date_et")

    def text(key: str) -> str:
        value = doc.get(key)
        return value if isinstance(value, str) else ""

    failed, report, resolve = text("failed_gates"), text("report"), text("resolve")
    return OwnerRequest(
        kind=_OWNER_REQUEST_SYMBOL_MASTER_GATE_HOLD,
        key=day,
        title=f"미장 종목 마스터 {day} 일일 갱신 보류 — 근거 확인 후 일회 반영(다음 보관 21:40 KST 전)",
        reason=(
            f"{day} 이(가) 관문에서 보류됐습니다({failed}). 그날 거래소 목록 사본은 보관이 지키고 있고, 풀릴 때까지 "
            "새 날은 판정 없이 건너뜁니다(DIRECTORY_COPY_HELD) — 보관 한 번마다 하루씩 늘어납니다."
        ),
        how_to=(
            f"{day} 보류를 확인한다: 데스크 시스템 > 데이터 > 종목 마스터 일일 갱신, 보고서 {report} 의 보류 관문·변경 목록.",
            "보류된 닫힘·개명마다 공시 근거(SEC Form 25 / 15-12 · 8-K)를 CSV 한 줄씩 적는다: "
            "kind,ticker,new_ticker,venue,date,accession(첫 줄 = 머리글).",
            f"오늘 날짜의 APPROVED-BY-OWNER 승인 파일을 두고 일회 반영을 실행한다: {resolve}",
            "기한: 다음 보관(예약 21:40 KST) 전 — 지나도 사본은 지켜지지만 그날도 판정 없이 건너뛴다.",
            "반영되면 보류 표지가 지워지고 보관이 다시 사본을 바꾼다 — 이 요청이 사라지는 것이 완료 신호다.",
        ),
        severity=SEVERITY_ACTION,
        source=_HOLD_SOURCE,
        evidence={
            "held_day": day, "failed_gates": failed, "report": report,
            "written_at_utc": text("written_at_utc"), "marker": str(path),
        },
    )


def _unreadable_hold(path: Path, why: str) -> OwnerRequest:
    return OwnerRequest(
        kind=_OWNER_REQUEST_SYMBOL_MASTER_GATE_HOLD,
        key="unreadable",
        title="미장 종목 마스터 보류 표지를 읽지 못함 — 보관이 사본을 계속 지키는 중",
        reason=(
            f"{path}: {why} — 보관은 안전하게 사본을 지키고 새 날은 판정 없이 건너뜁니다. "
            "다음 상시 실행(21:55 KST)이 보류 없이 끝나면 표지를 지웁니다."
        ),
        how_to=(
            "표지 파일을 확인한다(nasdaqtrader_hold.v1 — schema · date_et).",
            "보류된 날이 없다면 다음 상시 실행(21:55 KST)이 지운다 — 그 뒤에도 남으면 lead 에게 알린다.",
        ),
        severity=SEVERITY_ACTION,
        source=_HOLD_SOURCE,
        evidence={"marker": str(path), "error": why},
    )


#: (kind, 생산자) — 새 축은 여기 한 줄만 추가하면 원장·API·화면까지 그대로 흐른다.
_OWNER_REQUEST_PRODUCERS = (
    (_OWNER_REQUEST_MDC_SHORT_BALANCE, _owner_request_short_balance),
    (_OWNER_REQUEST_SYMBOL_MASTER_GATE_HOLD, _owner_request_symbol_master_hold),
)


def build_owner_request_notifier(env_file: str | None = None) -> Callable[[str], object] | None:
    """새 ACTION/URGENT owner 요청 → 텔레그램 1회 전송 콜러블. 자격증명이 없으면 ``None``.

    W12-A 는 원장에 ``notify`` seam 만 뚫어 두고 전송 구현을 붙이지 않았다 — 그래서 "사람만 할 수
    있는 일"이 생겨도 owner 가 데스크를 열어 봐야만 알았다(휴대폰으로 오는 길이 없었다).

    자격증명 경로는 **다이제스트 슬롯이 쓰는 그 파일 하나**(``DAILY_DIGEST_ENV_FILE``,
    :func:`_daily_digest_env_file`)다 — 워커에 텔레그램 자격증명 출처를 두 벌 두면 한쪽만 켜진
    상태가 생겨 owner 가 "무엇이 켜져 있나"를 파일 두 개로 추론해야 한다. 값은 읽기만 하고 어떤
    env 파일도 쓰지 않는다.

    **조립은 ``main()`` 만 한다**(``_owner_request_notifier`` 전역). 슬롯이 스스로 자격증명을
    만들면 이 함수를 부르는 모든 호출(테스트 포함)이 실제 전송 능력을 갖게 된다 — 부팅하지 않은
    프로세스는 알림 능력이 없어야 한다.

    부재·placeholder·판독 실패는 **정직한 미가동**이다: 사유만 남기고 ``None`` 을 돌려주며 요청
    자체는 원장·데스크 카드로 계속 전달된다(알림 부재가 요청을 숨기지 않는다). 사유 문장에는
    토큰도 경로도 싣지 않는다.
    """
    env_file = _daily_digest_env_file() if env_file is None else env_file
    if not env_file:
        print(
            "owner request notify: 텔레그램 채널 미설정 — 요청은 원장·데스크 카드로만 전달합니다",
            file=sys.stderr,
        )
        return None
    try:
        # import 는 여기서 — 자격증명이 없는 환경에서 표면 모듈을 끌어오지 않는다(다이제스트 관례).
        from stockbot.surface.telegram.notifier import TelegramNotifier

        notifier = TelegramNotifier.from_settings(load_env(env_file), timeout=4.0)
    except Exception as exc:  # env 판독 실패·표면 import 실패 — 워커는 계속 돈다
        print(
            f"owner request notify unavailable ({type(exc).__name__}) — "
            "요청은 원장·데스크 카드로만 전달합니다",
            file=sys.stderr,
        )
        return None
    if not notifier.enabled:
        print(
            "owner request notify: 텔레그램 자격증명 부재/placeholder — "
            "요청은 원장·데스크 카드로만 전달합니다",
            file=sys.stderr,
        )
        return None

    def _send(text: str) -> None:
        if not notifier.send(text):
            # 실패를 **예외로** 올린다 — record_owner_requests 는 예외일 때만 notified 각인을
            # 건너뛰므로(다음 회차 재시도), 조용히 False 를 삼키면 "보냈다"고 거짓 각인된다.
            raise RuntimeError("telegram send failed")

    return _send


def _refresh_owner_requests(now: datetime | None = None, *, force: bool = False) -> bool:
    """owner 요청 원장 정산 — 틱당 1회 호출, 실제 판정은 최소 간격마다(네트워크 0 · 주문 0).

    정산했으면 True. 축 하나가 실패해도 나머지는 정산되고, 실패한 축의 열린 요청은 그대로 둔다
    (판정 실패를 "해결됨"으로 바꾸지 않는다).
    """
    global _owner_request_last_run
    if (
        not force
        and _owner_request_last_run
        and (time.monotonic() - _owner_request_last_run) < _OWNER_REQUEST_MIN_INTERVAL_S
    ):
        return False
    _owner_request_last_run = time.monotonic()
    moment = now or utc_now()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    active: list[OwnerRequest] = []
    evaluated: list[str] = list(_RETIRED_OWNER_REQUEST_KINDS)   # 퇴역 kind = 판정됨 · 발화 없음
    for kind, produce in _OWNER_REQUEST_PRODUCERS:
        try:
            request = produce(moment)
        except Exception as exc:  # 축 하나의 실패가 채널 전체를 막지 않는다
            print(f"owner request producer {kind} failed: {exc!r}", file=sys.stderr)
            continue
        evaluated.append(kind)
        if request is not None:
            active.append(request)
    try:
        summary = record_owner_requests(
            active, evaluated_kinds=evaluated, observe_dir=observe_dir,
            now=moment.isoformat(),
            # W12-A 잔여: 신규 ACTION/URGENT 1건 = 텔레그램 1회(재발화 재전송 0 — 각인은 원장이 소유).
            notify=_owner_request_notifier,
        )
    except Exception as exc:  # 원장 쓰기 실패도 워커를 죽이지 않는다
        print(f"owner request ledger write failed: {exc!r}", file=sys.stderr)
        return False
    for request_id in summary["opened"] + summary["reopened"]:
        print(f"owner request open: {request_id}")
    for request_id in summary["resolved"]:
        print(f"owner request resolved: {request_id}")
    for request_id in summary["notified"]:
        print(f"owner request notified: {request_id}")
    return True


def _daily_digest_env_file() -> str:
    """텔레그램 발송 env 경로.

    launchd 잡이 넘기던 트레이더 env(``env/`` 아래 trade env)를 기본값으로 쓴다 — owner 승인
    2026-09-05("텔레그램 재개 승인"). ``DAILY_DIGEST_ENV_FILE`` 를 **빈 문자열**로 두면 명시 OFF
    (stdout 만), 다른 경로를 주면 그 파일. 요약 본문은 켜짐 여부와 무관하게 워커 로그에 그대로
    나온다(숨김 없음).
    """
    raw = _settings().get("DAILY_DIGEST_ENV_FILE", None)
    if raw is None:
        default = _REPO / "env" / "trade.env"
        return str(default) if default.is_file() else ""
    return str(raw).strip()
