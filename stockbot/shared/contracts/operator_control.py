"""운영자 컨트롤 파일(kill_switch.json)의 **활성 판정 계약** — 순수·무키·무주문능력.

코어(:mod:`stockbot.risk.kill_switch`)와 표면(``/api/control`` → 데스크 배지)이 "지금 kill 이
걸려 있나"를 **같은 한 함수**로 판정한다. 표면은 무주문능력 floor 때문에 ``stockbot.risk`` 를
import 할 수 없어(``tests/unit/test_process_boundary.py``) 예전에는 판정을 복제했고, 그 복제본이
자동 해제 스탬프(``auto_release_at``)를 몰라 **이미 풀린 kill 을 영구히 ACTIVE 로 표시**했다
(safety-audit S2-1: 운영자가 빨간 버튼이 눌려 있다고 믿는 동안 봇이 신규 진입).

fail-safe 방향은 코어와 동일하다 — 손상·비정형 상태는 '동결'(True)로 읽는다. 파일 부재만 비활성.
"""
from __future__ import annotations

from datetime import datetime

from stockbot.shared.utils.time_utils import parse_iso_or_none

#: 자동 해제 예정 **시각** 키 — ISO-8601 aware. 부재 = 무기한(수동 해제 전용).
#: 값 생산자 = ``stockbot.risk.kill_switch.release_at_market_open`` (다음 거래일 개장 시각).
AUTO_RELEASE_KEY = "auto_release_at"


def auto_release_reached(stamp: object, now: datetime | None) -> bool:
    """``auto_release_at`` 스탬프가 ``now`` 에 도달했나(= 자동 해제).

    스탬프 부재 = 수동/무기한 트립 → False. 스탬프가 ISO-8601 로 읽히지 않거나 ``now`` 가 aware
    datetime 이 아니면 **False(ACTIVE 유지)** — 파싱 실패를 해제로 해석하면 오타 한 글자가
    킬스위치를 푼다. 로그는 호출부 소관(표면은 조용히 보수 판정, 코어는 CRITICAL 사유를 남긴다).
    """
    if stamp is None:
        return False
    release_at = parse_iso_or_none(stamp)
    if release_at is None or not isinstance(now, datetime) or now.tzinfo is None:
        return False
    return now >= release_at


def kill_active_from_state(raw: object, *, file_exists: bool, now: datetime | None) -> bool:
    """kill 상태 payload → 표시/판정용 활성 여부(순수, 코어 ``KillSwitch._load`` 와 동방향).

    * 파일 부재 = False(정상적으로 안 눌린 상태).
    * dict + bool ``active`` = 그 값. ``active`` 가 True 여도 ``auto_release_at`` 이 지났으면 False.
    * 그 밖(손상·비정형·non-bool ``active``) = 파일이 있으면 True — 손상된 스위치는 동결이다.
    """
    if not file_exists:
        return False
    if not isinstance(raw, dict) or not isinstance(raw.get("active"), bool):
        return True
    if not raw["active"]:
        return False
    return not auto_release_reached(raw.get(AUTO_RELEASE_KEY), now)
