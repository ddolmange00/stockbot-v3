"""Slot rules the data jobs still need from the retired analysis worker (owner requests, US scan slots).

Moved verbatim from ``scripts/ops/stock_analysis_worker.py`` when the worker was deleted (STR-25 S1,
2026-10-03): the owner-request settlement and its three producers (``owner_requests`` job) and the
US scan slot table plus artifact checks (``us_scan`` job). :func:`_common.load_worker_slots` loads
this file; nothing here starts a thread, opens a lock or holds a trading credential.
"""
from __future__ import annotations

import hashlib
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
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import (
    ET,
    US_REGULAR_CLOSE,
    US_REGULAR_OPEN,
    UsSessionPhase,
)
from stockbot.markets.us.us_market_clock import (
    latest_completed_session as latest_completed_us_session,
)
from stockbot.markets.us.us_market_clock import us_phase
from stockbot.shared.contracts.candidate_schema import CandidateSchemaError, parse_candidate_file
from stockbot.shared.paths import (
    resolve_desk_ledger_dir,
    resolve_desk_state_dir,
    resolve_observe_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.env_loader import Settings, load_env
from stockbot.shared.utils.time_utils import is_expired, market_trading_date, utc_now
from stockbot.strategies.us_candidate_writer import read_observed_trading_date
from stockbot.surface.owner_requests import (
    SEVERITY_ACTION,
    SEVERITY_INFO,
    OwnerRequest,
    record_owner_requests,
)

_REPO = Path(__file__).resolve().parents[3]

# 라이브 분석(quote+DART)에 필요한 자격증명 파일. **없어도 워커는 뜬다** — 분석 드레인만 건너뛰고
# keyless 드레인(편입/제거·워치리스트)은 계속 돈다(CR-3: creds 부재가 편입 경로를 죽이면 안 된다).
_ANALYZE_ENV = _REPO / "env" / "trade.env"   # analyze_stock 의 --env-file 기본값과 같은 파일


def _settings() -> Settings:
    """데스크와 **같은** env 해석(.env 있으면 로드, 없으면 기본값). 대시보드 main() 과 동일 규약."""
    env_path = _REPO / ".env"
    if env_path.exists():
        return load_env(env_path)
    return Settings({}, source="<defaults>")


def _surface_settings() -> Settings:
    """시장판 producer 설정. 분석용 명시 env를 재사용하되 파일이 없으면 keyless 축만 동작한다."""
    if _ANALYZE_ENV.exists():
        return load_env(_ANALYZE_ENV)
    return _settings()


def worker_dirs() -> tuple[Path, Path, Path]:
    """(state, observe, ledger) — **데스크가 쓰는 것과 같은 env 키**로 해소(CR-9).

    데스크(``dashboard.app.main``)는 ``DASHBOARD_STATE_DIR``/``DASHBOARD_LOG_DIR`` 을 읽고 워커가
    기본 상수만 보면, 오버라이드 환경에서 데스크가 쓴 job 을 워커가 못 찾고(요청 영구 PENDING)
    워커가 쓴 목표를 데스크가 못 읽는다. 해석기를 ``trade.shared.paths`` 한 자리에 두고 양쪽이
    그것만 부른다(계약 테스트가 두 경로의 동일성을 잠근다).

    observe 만 ``DATA_OBSERVE_DIR`` 인 이유: 편입 근거로 읽는 CompanyAnalysis 의 **writer** 가
    ``scripts/analyze_stock.py``(``resolve_observe_dir``)라 그 키를 따라가야 같은 파일을 본다.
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
_OWNER_REQUEST_AAII_TERMS = "AAII_SENTIMENT_TERMS"
_OWNER_REQUEST_SPDR_TERMS = "SPDR_SECTOR_HOLDINGS_TERMS"
#: 게이트 env 키는 문서·요청 문구와 코드가 같은 이름을 말해야 한다(어긋나면 owner 가 없는 키를 켠다).
_AAII_ENABLED_KEY = "AAII_SENTIMENT_ENABLED"
_SPDR_ENABLED_KEY = "SPDR_SECTOR_HOLDINGS_ENABLED"
#: 게이트가 사는 파일(값은 읽지 않는다 — 절차 문구에 자리만 알려 준다).
_TRADER_ENV_LABEL = "env/trade.env"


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


def _owner_request_aaii_terms(now: datetime) -> OwnerRequest | None:
    """AAII 심리 설문 약관 확인·봇 벽 요청. 수집이 실제로 성공하고 있으면 ``None``.

    판정 소스 = ①수집 게이트(env) ②워커 슬롯이 남긴 마지막 회차 스탬프. 발행처 약관 원문을 우리가
    확인하지 못한 사실(``LICENSE_STATUS``)은 코드 상수라 그것만으로는 "지금 owner 가 할 일"이
    되지 않는다 — 게이트가 닫혀 있거나, 켜고도 마지막 회차가 실패했을 때만 요청이다.
    """
    from stockbot.markets.us.sources.aaii_sentiment import LICENSE_STATUS

    settings = _surface_settings()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    enabled = settings.get_bool(_AAII_ENABLED_KEY, False)
    stamp = read_json_or_none(observe_dir / "aaii_sentiment_refresh.json") or {}
    status = str(stamp.get("status") or "") or None
    if enabled and status in (None, "OK"):
        # 아직 한 회차도 안 돌았거나(스탬프 없음) 마지막 회차가 정상 — 사람이 할 일이 없다.
        return None
    reason = (
        f"발행처 약관을 확인하지 못해(fail-closed · {LICENSE_STATUS}) 수집이 꺼져 있습니다 — "
        "개인투자자 심리 설문 축이 비어 있습니다."
        if not enabled else
        f"수집이 켜져 있는데 마지막 회차가 {status} 입니다 — "
        f"{stamp.get('blank_reason') or '봇 벽(Imperva 403)으로 보이는 실패'}."
    )
    return OwnerRequest(
        kind=_OWNER_REQUEST_AAII_TERMS,
        title="AAII 심리 설문 — 이용약관 확인(봇 벽)",
        reason=reason,
        how_to=(
            "사람 브라우저로 www.aaii.com 이용약관을 연다(봇 조회는 Imperva 인터스티셜 403 이라 "
            "우리 코드가 원문을 읽지 못한다).",
            f"개인 열람·비재배포가 허용되면 {_TRADER_ENV_LABEL} 의 {_AAII_ENABLED_KEY} 를 true 로 두고, "
            "아니면 false 로 두어 이 축을 비운 채 둔다.",
            "켜 두었는데도 계속 실패하면 그것이 곧 봇 벽이다 — 이 축에는 수동 임포터가 없으므로"
            "(현재 사실) 끄고 비워 두는 것이 정직한 상태다.",
        ),
        severity=SEVERITY_ACTION,
        source="stockbot.markets.us.sources.aaii_sentiment",
        evidence={
            "enabled": enabled,
            "license_status": LICENSE_STATUS,
            "last_status": status,
            "last_refresh_date": stamp.get("refresh_date"),
            "last_blank_reason": stamp.get("blank_reason"),
        },
    )


def _owner_request_spdr_terms(now: datetime) -> OwnerRequest | None:
    """SPDR 섹터 ETF 보유종목 — 발행처 약관 미확인 안내. 수집 게이트가 열려 있으면 ``None``.

    INFO 인 이유: 이 축은 섹터 소속 SSOT 가 아니라 관측·불일치 계량 전용(가중 0)이라 비어 있어도
    매매 판단이 바뀌지 않는다 — 헤더 배지를 켜서 owner 를 부를 일이 아니다.
    """
    from stockbot.markets.us.sources.spdr_sector_holdings import LICENSE_STATUS

    settings = _surface_settings()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    if settings.get_bool(_SPDR_ENABLED_KEY, False):
        return None
    stamp = read_json_or_none(observe_dir / "us_sector_etf_holdings_refresh.json") or {}
    return OwnerRequest(
        kind=_OWNER_REQUEST_SPDR_TERMS,
        title="SPDR 섹터 ETF 보유종목 — 발행처 약관 확인",
        reason=(
            f"발행처 이용약관 원문을 확인하지 못해(fail-closed · {LICENSE_STATUS}) 관측이 꺼져 "
            "있습니다 — 섹터 소속 2차 대조가 비어 있습니다(매매 판단에는 쓰지 않는 축입니다)."
        ),
        how_to=(
            "사람 브라우저로 ssga.com 의 이용약관을 확인한다(법무 문서 경로가 robots 금지라 "
            "자동 조회 대상이 아니다).",
            f"개인 열람·비재배포가 허용되면 {_TRADER_ENV_LABEL} 의 {_SPDR_ENABLED_KEY} 를 true 로 둔다.",
            "켜지 않아도 매매 판단은 그대로다 — 이 축은 관측·불일치 계량 전용(가중 0)이고 섹터 소속 "
            "정본은 계속 NASDAQ 스크리너다.",
        ),
        severity=SEVERITY_INFO,
        source="stockbot.markets.us.sources.spdr_sector_holdings",
        evidence={
            "enabled": False,
            "license_status": LICENSE_STATUS,
            "last_status": stamp.get("status"),
            "last_refresh_date": stamp.get("refresh_date"),
        },
    )


#: (kind, 생산자) — 새 축은 여기 한 줄만 추가하면 원장·API·화면까지 그대로 흐른다.
_OWNER_REQUEST_PRODUCERS = (
    (_OWNER_REQUEST_MDC_SHORT_BALANCE, _owner_request_short_balance),
    (_OWNER_REQUEST_AAII_TERMS, _owner_request_aaii_terms),
    (_OWNER_REQUEST_SPDR_TERMS, _owner_request_spdr_terms),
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
    evaluated: list[str] = []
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


# U-D DAY 레인 관측 창 — REGULAR 국면 INTRADAY 스캔 슬롯(ET 벽시계 (hour, minute)).
# **UNMEASURED_PRIOR**: 10:00 은 옛 단일 슬롯(첫 30분 완결)을 그대로 승계했고 11:30/14:00 은 장중
# 재발화 관측점을 만들기 위한 사전값이지 측정 결과가 아니다. 재교정 근거는 슬롯마다 영속되는
# ``<US ledger>/observe/us_intraday_evidence-<date>.jsonl``(stockbot/strategies/us_intraday.py) 이며,
# 표본이 쌓이기 전에는 슬롯도 임계도 바꾸지 않는다.
_US_INTRADAY_SLOT_PRIOR: tuple[tuple[int, int], ...] = ((10, 0), (11, 30), (14, 0))
# 슬롯 하한 09:45 = 관측 커널의 최소 완료봉 15개(stockbot/strategies/us_intraday.py:24 · 09:30 시가봉
# 필수)를 만족할 수 있는 가장 이른 시각. 그 전 슬롯은 구조적으로 evidence 0 이라 허용하지 않는다.
_US_INTRADAY_SLOT_FLOOR = (US_REGULAR_OPEN.hour, US_REGULAR_OPEN.minute + 15)


def _parse_us_intraday_slots(raw: str | None) -> tuple[tuple[int, int], ...]:
    """``"10:00,11:30,14:00"`` → 정렬·중복제거된 ET 슬롯 튜플. 빈 값/None → prior.

    형식·범위 위반은 ``ValueError``(fail-loud) — 허용 범위는 [09:45, 16:00) ET 다(하한 = 완료봉
    15개 커널 최소, 상한 = 정규장 종료. 조기폐장일은 그 자리에서 국면이 AFTER 라 자동 배제된다).
    """
    if raw is None or str(raw).strip() == "":
        return _US_INTRADAY_SLOT_PRIOR
    slots: set[tuple[int, int]] = set()
    for token in str(raw).split(","):
        text = token.strip()
        if not text:
            continue
        parts = text.split(":")
        if len(parts) != 2 or not all(part.isdigit() for part in parts):
            raise ValueError(f"slot must be HH:MM, got {text!r}")
        hour, minute = int(parts[0]), int(parts[1])
        if not (0 <= hour <= 23 and 0 <= minute <= 59):
            raise ValueError(f"slot out of clock range: {text!r}")
        if not (
            _US_INTRADAY_SLOT_FLOOR
            <= (hour, minute)
            < (US_REGULAR_CLOSE.hour, US_REGULAR_CLOSE.minute)
        ):
            raise ValueError(
                f"slot {text!r} outside [09:45, 16:00) ET intraday observation window"
            )
        slots.add((hour, minute))
    if not slots:
        raise ValueError("US_SCAN_INTRADAY_SLOTS has no usable slot")
    return tuple(sorted(slots))


_US_INTRADAY_SLOT_WARNED: set[str] = set()


def _us_intraday_slots(settings: Settings) -> tuple[tuple[int, int], ...]:
    """env ``US_SCAN_INTRADAY_SLOTS`` 해석. 잘못된 값은 **stderr 로 크게 알리고** prior 로 관측을 잇는다.

    이 knob 하나의 오타로 PREMARKET/CLOSE 레인까지 함께 멈추는 것이 관측 공백보다 나쁘다 —
    조용한 폴백이 아니라 사유를 사람이 읽을 수 있게 찍고(값이 바뀔 때마다 다시 찍는다 — 5분 주기
    스팸만 억제), 실제로 사용한 슬롯은 evidence 행의 ``slot`` 에 그대로 남는다.
    """
    raw = settings.get("US_SCAN_INTRADAY_SLOTS")
    try:
        return _parse_us_intraday_slots(raw)
    except ValueError as exc:
        if str(raw) not in _US_INTRADAY_SLOT_WARNED:
            _US_INTRADAY_SLOT_WARNED.add(str(raw))
            print(
                f"US_SCAN_INTRADAY_SLOTS invalid ({exc}) — using prior "
                f"{_US_INTRADAY_SLOT_PRIOR}",
                file=sys.stderr,
            )
        return _US_INTRADAY_SLOT_PRIOR


def _latest_passed_us_intraday_slot(
    et_now: datetime, slots: tuple[tuple[int, int], ...],
) -> str | None:
    """이미 지난 슬롯 중 **가장 늦은 것**의 키(``"HHMM"``). 첫 슬롯 전이면 None.

    ``:`` 는 Windows 파일명에 못 들어가므로 마커 파일명에 그대로 쓸 수 있는 ``HHMM`` 으로 낸다.
    """
    passed = [slot for slot in slots if (et_now.hour, et_now.minute) >= slot]
    if not passed:
        return None
    hour, minute = max(passed)
    return f"{hour:02d}{minute:02d}"


def _us_auto_scan_slot(now=None, *, calendar=None, slots=None) -> tuple[str, str, str | None] | None:
    """현재 ET 국면에 필요한 자동 스캔 슬롯(mode, YYYY-MM-DD, slot_key).

    ``slot_key`` 는 INTRADAY 만 값을 갖는다(``"HHMM"`` — 그날 **이미 지난 가장 늦은 슬롯**).
    PREMARKET/CLOSE 는 국면 자체가 하루 1회라 ``None`` 이다.

    U-D: REGULAR 은 옛 "10:00 ET 이후 하루 1회"에서 **하루 N회**(prior 10:00/11:30/14:00 ET ·
    env ``US_SCAN_INTRADAY_SLOTS``)로 넓혔다. 갭 지속(S01)·모멘텀(S04)은 장중에 성립/소멸하는
    셋업인데 관측점이 개장 31분 스냅샷 1장뿐이라 재발화 경로가 구조적으로 0이었다.
    **슬롯 시각은 UNMEASURED_PRIOR** — 표본(``us_intraday_evidence-<date>.jsonl``)이 쌓이기 전에는
    최적 시각을 모른다(임계값과 마찬가지로 측정 전 재교정 금지).

    지난 슬롯을 소급해 몰아 돌리지 않고 **가장 늦은 것 하나만** 고른다: 분봉은 항상 "지금까지"라
    11:30 에 10:00 슬롯을 뒤늦게 돌려도 10:00 의 단면이 아니라 11:30 의 단면이 나온다(같은 관측을
    두 번 적는 것 = 표본 위조). 러너의 paginated minute fetch 가 09:30 opening bar 까지 회수하므로
    늦게 기동해도 시가를 추정하지 않는다.
    """
    moment = now or utc_now()
    cal = calendar or UsTradingCalendar()
    trading_date = market_trading_date("US", moment)
    yyyymmdd = trading_date.replace("-", "")
    phase = us_phase(moment, cal)
    if cal.is_open_day(yyyymmdd) is not True:
        return None
    if phase is UsSessionPhase.PRE:
        return ("PREMARKET", trading_date, None)
    if phase is UsSessionPhase.REGULAR:
        slot_key = _latest_passed_us_intraday_slot(
            moment.astimezone(ET), slots if slots is not None else _US_INTRADAY_SLOT_PRIOR,
        )
        if slot_key is not None:
            return ("INTRADAY", trading_date, slot_key)
    if phase is UsSessionPhase.AFTER:
        return ("CLOSE", trading_date, None)
    if phase is UsSessionPhase.CLOSED:
        latest = latest_completed_us_session(moment, cal)
        if latest is not None and latest.isoformat() == trading_date:
            return ("CLOSE", trading_date, None)  # 20:00 ET 이후 같은 거래일 catch-up
    return None


def _artifact_digest(path: Path) -> str | None:
    """산출 파일 바이트 다이제스트(부재/판독불가 → None). 슬롯이 새 단면을 얻었는지 판정용."""
    try:
        return hashlib.sha256(path.read_bytes()).hexdigest()
    except OSError:
        return None


def _valid_us_candidate(
    path: Path,
    *,
    mode: str,
    trading_date: str,
    now=None,
) -> bool:
    """이 슬롯(모드 × **관측일**)의 산출이 이미 디스크에 있고 아직 유효한가.

    대조 축은 payload ``trading_date`` 가 아니라 **관측일**이다: CLOSE 파일의 ``trading_date`` 는
    다음 세션(us_candidate_writer.``us_target_session_date``)이라 관측일과 다르고, 그것과 비교하면
    오늘 만든 CLOSE 산출이 매 사이클 "무효"로 읽혀 스캔이 무한 재실행된다.
    """
    try:
        raw = read_json_or_none(path)
        parsed = parse_candidate_file(raw)
    except (OSError, ValueError, TypeError, CandidateSchemaError):
        return False
    return (
        parsed.market == "US"
        and parsed.scan_mode == mode
        and read_observed_trading_date(raw) == trading_date
        and not is_expired(parsed.expires_at, now or utc_now())
    )
